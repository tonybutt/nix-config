//! Garmin daily step count, fetched by the `garmin-steps` helper.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

/// Today's steps and the daily step goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Steps {
    pub steps: u32,
    pub goal: u32,
    pub activities: Vec<Activity>,
}

/// One recent activity (run, walk, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Activity {
    pub kind: String,
    pub secs: u32,
    pub meters: u32,
}

const MAX_ACTIVITIES: usize = 3;
const MAX_KIND: usize = 32;

fn parse_activity(v: &serde_json::Value) -> Option<Activity> {
    let kind = v.get("kind")?.as_str()?;
    if kind.is_empty()
        || kind.len() > MAX_KIND
        || !kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return None;
    }
    Some(Activity {
        kind: kind.to_string(),
        secs: u32::try_from(v.get("secs")?.as_u64()?).ok()?,
        meters: u32::try_from(v.get("meters")?.as_u64()?).ok()?,
    })
}

/// Parse the helper's JSON line `{"steps": N, "goal": M}`.
#[must_use]
pub fn parse_helper(line: &str) -> Option<Steps> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let steps = u32::try_from(v.get("steps")?.as_u64()?).ok()?;
    let goal = u32::try_from(v.get("goal")?.as_u64()?).ok()?;
    let activities = v
        .get("activities")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(parse_activity)
                .take(MAX_ACTIVITIES)
                .collect()
        })
        .unwrap_or_default();
    (goal > 0).then_some(Steps {
        steps,
        goal,
        activities,
    })
}

type Slot = Option<(Steps, Instant)>;

/// Shared, cheaply cloneable latest step count.
#[derive(Debug, Clone, Default)]
pub struct StepsHandle {
    fixed: Option<Steps>,
    slot: Arc<Mutex<Slot>>,
    hold: Duration,
}

impl StepsHandle {
    /// A handle that always reports `steps`.
    #[must_use]
    pub fn fixed(steps: Option<Steps>) -> StepsHandle {
        StepsHandle {
            fixed: steps,
            ..StepsHandle::default()
        }
    }

    /// The latest count, `None` when unknown or stale.
    #[must_use]
    pub fn get(&self) -> Option<Steps> {
        if self.fixed.is_some() {
            return self.fixed.clone();
        }
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_ref() {
            Some((s, at)) if at.elapsed() < self.hold => Some(s.clone()),
            _ => None,
        }
    }
}

/// ETXTBSY: the helper file is still open for writing in a forked child.
fn is_text_busy(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(26)
}

/// Run `program` once; `None` on failure, non-zero exit, timeout or bad output.
fn run_helper(program: &str, timeout: Duration) -> Option<Steps> {
    let mut tries = 0;
    let mut child = loop {
        match Command::new(program)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
        {
            Ok(c) => break c,
            Err(e) if is_text_busy(&e) && tries < 5 => {
                tries += 1;
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                tracing::warn!("steps helper failed to start: {e}");
                return None;
            }
        }
    };
    let end = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::warn!("steps helper timed out");
                return None;
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                tracing::warn!("steps helper wait failed: {e}");
                return None;
            }
        }
    };
    if !status.success() {
        tracing::warn!("steps helper exited with {:?}", status.code());
        return None;
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let line = out.lines().rev().find(|l| !l.trim().is_empty())?;
    parse_helper(line)
}

fn spawn_with(program: String, every: Duration, timeout: Duration, hold: Duration) -> StepsHandle {
    let handle = StepsHandle {
        fixed: None,
        slot: Arc::new(Mutex::new(None)),
        hold,
    };
    let slot = Arc::clone(&handle.slot);
    let spawned = thread::Builder::new().name("steps".into()).spawn(move || {
        // Stop once every handle is dropped.
        while Arc::strong_count(&slot) > 1 {
            if let Some(s) = run_helper(&program, timeout) {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((s, Instant::now()));
            }
            thread::sleep(every);
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("steps thread failed to start: {e}");
    }
    handle
}

/// Start the poller thread running `program` periodically.
#[must_use]
pub fn spawn(program: String) -> StepsHandle {
    spawn_with(
        program,
        Duration::from_mins(5),
        Duration::from_mins(1),
        Duration::from_mins(30),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn script(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p.to_str().unwrap().to_string()
    }

    fn wait_for(h: &StepsHandle, want: bool, secs: u64) {
        let end = Instant::now() + Duration::from_secs(secs);
        while h.get().is_some() != want && Instant::now() < end {
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn text_busy_detected() {
        assert!(is_text_busy(&std::io::Error::from_raw_os_error(26)));
        assert!(!is_text_busy(&std::io::Error::from_raw_os_error(2)));
    }

    #[test]
    fn parses_line() {
        assert_eq!(
            parse_helper(r#"{"steps": 8214, "goal": 10000}"#),
            Some(Steps {
                steps: 8214,
                goal: 10000,
                activities: vec![]
            })
        );
        assert_eq!(
            parse_helper("{\"steps\":0,\"goal\":7500}\n"),
            Some(Steps {
                steps: 0,
                goal: 7500,
                activities: vec![]
            })
        );
    }

    #[test]
    fn parse_rejects_bad() {
        for s in [
            "nope",
            "{}",
            r#"{"steps": 1, "goal": 0}"#,
            r#"{"steps": -1, "goal": 10}"#,
            r#"{"steps": 1.5, "goal": 10}"#,
        ] {
            assert_eq!(parse_helper(s), None, "{s}");
        }
    }

    #[test]
    fn fixed_handle() {
        assert_eq!(StepsHandle::fixed(None).get(), None);
        let s = Some(Steps {
            steps: 3,
            goal: 4,
            activities: vec![],
        });
        assert_eq!(StepsHandle::fixed(s.clone()).get(), s);
    }

    #[test]
    fn spawn_reads_helper() {
        let dir = tempfile::tempdir().unwrap();
        let p = script(dir.path(), "h", r#"echo '{"steps":5,"goal":10}'"#);
        let h = spawn_with(
            p,
            Duration::from_secs(60),
            Duration::from_secs(5),
            Duration::from_secs(60),
        );
        wait_for(&h, true, 5);
        assert_eq!(
            h.get(),
            Some(Steps {
                steps: 5,
                goal: 10,
                activities: vec![]
            })
        );
    }

    #[test]
    fn spawn_keeps_last_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let flag = dir.path().join("ran");
        let body = format!(
            "if [ -e {f} ]; then exit 1; fi\ntouch {f}\necho '{{\"steps\":5,\"goal\":10}}'",
            f = flag.display()
        );
        let p = script(dir.path(), "h", &body);
        let h = spawn_with(
            p,
            Duration::from_millis(100),
            Duration::from_secs(5),
            Duration::from_secs(60),
        );
        wait_for(&h, true, 5);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(
            h.get(),
            Some(Steps {
                steps: 5,
                goal: 10,
                activities: vec![]
            })
        );
    }

    #[test]
    fn spawn_kills_slow_helper() {
        let dir = tempfile::tempdir().unwrap();
        let p = script(dir.path(), "h", "exec sleep 30");
        let t = Instant::now();
        assert_eq!(run_helper(&p, Duration::from_millis(200)), None);
        assert!(t.elapsed() < Duration::from_secs(5));
        let h = spawn_with(
            p,
            Duration::from_secs(60),
            Duration::from_millis(200),
            Duration::from_secs(60),
        );
        thread::sleep(Duration::from_millis(500));
        assert_eq!(h.get(), None);
    }

    #[test]
    fn stale_after_hold() {
        let dir = tempfile::tempdir().unwrap();
        let p = script(dir.path(), "h", r#"echo '{"steps":5,"goal":10}'"#);
        let h = spawn_with(
            p,
            Duration::from_secs(60),
            Duration::from_secs(5),
            Duration::from_millis(100),
        );
        thread::sleep(Duration::from_millis(300));
        assert_eq!(h.get(), None);
    }

    #[test]
    fn parses_activities() {
        assert_eq!(
            parse_helper(
                r#"{"steps":1,"goal":2,"activities":[{"kind":"running","secs":742,"meters":1621}]}"#
            ),
            Some(Steps {
                steps: 1,
                goal: 2,
                activities: vec![Activity {
                    kind: "running".into(),
                    secs: 742,
                    meters: 1621
                }]
            })
        );
    }

    #[test]
    fn parse_activities_missing() {
        assert_eq!(
            parse_helper(r#"{"steps":1,"goal":2}"#),
            Some(Steps {
                steps: 1,
                goal: 2,
                activities: vec![]
            })
        );
    }

    #[test]
    fn parse_activities_bad_kind() {
        let long = "a".repeat(33);
        let line = format!(
            r#"{{"steps":1,"goal":2,"activities":[{{"kind":"Run<x>","secs":1,"meters":1}},{{"kind":"{long}","secs":1,"meters":1}},{{"kind":"","secs":1,"meters":1}},{{"kind":"walking","secs":5,"meters":6}}]}}"#
        );
        let s = parse_helper(&line).unwrap();
        assert_eq!(
            s.activities,
            vec![Activity {
                kind: "walking".into(),
                secs: 5,
                meters: 6
            }]
        );
    }

    #[test]
    fn parse_activities_cap() {
        let items: Vec<String> = (0..5)
            .map(|i| format!(r#"{{"kind":"run","secs":{i},"meters":0}}"#))
            .collect();
        let line = format!(
            r#"{{"steps":1,"goal":2,"activities":[{}]}}"#,
            items.join(",")
        );
        let s = parse_helper(&line).unwrap();
        let secs: Vec<u32> = s.activities.iter().map(|a| a.secs).collect();
        assert_eq!(secs, vec![0, 1, 2]);
    }

    #[test]
    fn parse_activities_malformed_entries_dropped() {
        let s = parse_helper(
            r#"{"steps":1,"goal":2,"activities":[5,{"kind":"run"},{"kind":"run","secs":-1,"meters":1},{"kind":"run","secs":1,"meters":1}]}"#,
        )
        .unwrap();
        assert_eq!(s.activities.len(), 1);
        assert_eq!(
            parse_helper(r#"{"steps":1,"goal":2,"activities":"x"}"#),
            Some(Steps {
                steps: 1,
                goal: 2,
                activities: vec![]
            })
        );
    }
}
