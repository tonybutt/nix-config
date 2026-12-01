//! Capture system audio with `pw-record` and keep a running BPM estimate.

use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::pcm::{self, Ring};
use crate::tempo;

const RATE: u32 = 8000;
/// 8 s of audio.
const RING_CAP: usize = 64_000;
/// Estimate once at least 4 s are buffered.
const MIN_BUFFERED: usize = 32_000;
/// Re-estimate per 1 s of new audio.
const STEP: usize = 8_000;
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// An estimate older than this is reported as unknown.
const STALE_AFTER: Duration = Duration::from_secs(3);

/// Shared, cheaply cloneable view of the latest BPM estimate.
#[derive(Debug, Clone, Default)]
pub struct TempoHandle(Arc<Mutex<Slot>>);

/// A value plus when it was stored; `None` means it never expires.
type Slot = (Option<f32>, Option<Instant>);

impl TempoHandle {
    /// A handle that always reports `bpm` (for tests and wiring).
    #[must_use]
    pub fn fixed(bpm: Option<f32>) -> TempoHandle {
        TempoHandle(Arc::new(Mutex::new((bpm, None))))
    }

    /// The latest estimate, `None` when unknown.
    #[must_use]
    pub fn get(&self) -> Option<f32> {
        let (bpm, at) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match at {
            Some(t) if t.elapsed() > STALE_AFTER => None,
            _ => bpm,
        }
    }

    fn set(&self, bpm: Option<f32>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (bpm, Some(Instant::now()));
    }
}

/// Start the capture thread running `program` (normally `pw-record`).
#[must_use]
pub fn spawn(program: &str) -> TempoHandle {
    let handle = TempoHandle::fixed(None);
    let shared = handle.clone();
    let program = program.to_owned();
    let started = thread::Builder::new()
        .name("tempo-listener".into())
        .spawn(move || {
            loop {
                if let Err(e) = capture(&program, &shared) {
                    tracing::warn!(program = %program, error = %e, "tempo capture ended");
                }
                shared.set(None);
                thread::sleep(RETRY_DELAY);
            }
        });
    if let Err(e) = started {
        tracing::warn!(error = %e, "could not start tempo listener thread");
    }
    handle
}

/// Run one `program` child until it exits, updating `shared` as audio arrives.
fn capture(program: &str, shared: &TempoHandle) -> io::Result<()> {
    let mut child = Command::new(program)
        .args([
            "--raw",
            "--rate",
            "8000",
            "--channels",
            "1",
            "--format",
            "f32",
        ])
        .args(["-P", "{ stream.capture.sink = true }", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = match child.stdout.take() {
        Some(out) => read_loop(out, shared),
        None => Err(io::Error::other("child has no stdout")),
    };
    // Best effort: the child may already have exited.
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Feed child output into the ring and publish estimates.
fn read_loop(mut out: impl Read, shared: &TempoHandle) -> io::Result<()> {
    let mut ring = Ring::new(RING_CAP);
    let mut carry = Vec::new();
    let mut buf = [0u8; 4096];
    let mut samples = Vec::new();
    let mut since = 0usize;
    loop {
        let n = out.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        samples.clear();
        pcm::decode(&mut carry, &buf[..n], &mut samples);
        ring.push(&samples);
        since += samples.len();
        if ring.len() >= MIN_BUFFERED && since >= STEP {
            since = 0;
            // The ring is thread-local: the shared lock is only taken to store.
            shared.set(tempo::estimate(&ring.samples(), RATE));
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helpers"
)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn fixed_handle() {
        assert_eq!(TempoHandle::fixed(Some(120.0)).get(), Some(120.0));
        assert_eq!(TempoHandle::fixed(None).get(), None);
    }

    fn click_bytes(bpm: f32, secs: f32) -> Vec<u8> {
        let n = (8000.0 * secs) as usize;
        let period = (8000.0 * 60.0 / bpm) as usize;
        (0..n)
            .flat_map(|i| {
                let k = i % period;
                let v = if k < 200 {
                    (1.0 - k as f32 / 200.0) * if k.is_multiple_of(2) { 0.8 } else { -0.8 }
                } else {
                    0.0
                };
                v.to_le_bytes()
            })
            .collect()
    }

    fn fake(dir: &std::path::Path, secs: f32, sleep: u32) -> String {
        let pcm = dir.join("pcm");
        fs::write(&pcm, click_bytes(120.0, secs)).unwrap();
        let script = dir.join("pw-record");
        fs::write(
            &script,
            format!("#!/bin/sh\ncat {}\nexec sleep {sleep}\n", pcm.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script.display().to_string()
    }

    fn wait_for(h: &TempoHandle, ok: impl Fn(Option<f32>) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if ok(h.get()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn detects_from_child() {
        let dir = tempfile::tempdir().unwrap();
        let h = spawn(&fake(dir.path(), 8.0, 10));
        assert!(wait_for(&h, |b| b.is_some_and(|b| (b - 120.0).abs() <= 2.0)));
    }

    #[test]
    fn child_exit_clears() {
        let dir = tempfile::tempdir().unwrap();
        let h = spawn(&fake(dir.path(), 8.0, 2));
        assert!(wait_for(&h, |b| b.is_some()));
        assert!(wait_for(&h, |b| b.is_none()));
    }

    #[test]
    fn stale_estimate_expires() {
        let dir = tempfile::tempdir().unwrap();
        let h = spawn(&fake(dir.path(), 8.0, 10));
        assert!(wait_for(&h, |b| b.is_some()));
        let end = Instant::now() + Duration::from_secs(5);
        while h.get().is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(h.get(), None);
    }

    #[test]
    fn missing_program_none() {
        let h = spawn("/nonexistent/pw-record");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(h.get(), None);
    }
}
