//! Reduce `pw-dump` and MPRIS output to the overlay state.

use std::error::Error;
use std::io::{self, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::steps::Steps;
use crate::stock::Quote;
use crate::track::{Track, parse_metadata};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Coarse loudness bucket shown by the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Nothing audible: not playing, muted or zero volume.
    Off,
    /// Volume 1 to 40.
    Low,
    /// Volume 41 to 70.
    Mid,
    /// Volume 71 to 100.
    High,
}

/// What the overlay page displays.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MusicState {
    /// Whether Spotify is currently playing.
    pub playing: bool,
    /// Whether the Spotify stream or the default sink is muted.
    pub muted: bool,
    /// Perceived volume, 0 to 100.
    pub volume: u8,
    /// Bucket derived from the other fields.
    pub level: Level,
    /// The current track, when Spotify has one.
    pub track: Option<Track>,
    /// Version of the Jam link, filled in by the server.
    pub jam: Option<String>,
    /// Estimated tempo in beats per minute, when known; filled in by the server.
    pub bpm: Option<u16>,
    /// Whether the dancing cat should show; filled in by the server.
    pub catjam: bool,
    /// Heart rate in beats per minute, when known; filled in by the server.
    pub heart_rate: Option<u16>,
    /// Latest stock quotes in config order; filled in by the server.
    pub stocks: Vec<Quote>,
    /// Today's step count, when known; filled in by the server.
    pub steps: Option<Steps>,
}

impl MusicState {
    /// State reported when Spotify is absent or unreadable.
    pub const NO_MUSIC: MusicState = MusicState {
        playing: false,
        muted: false,
        volume: 0,
        level: Level::Off,
        track: None,
        jam: None,
        bpm: None,
        catjam: false,
        heart_rate: None,
        stocks: Vec::new(),
        steps: None,
    };
}

/// Program names used to read the system state.
#[derive(Debug, Clone, Copy)]
pub struct Commands<'a> {
    /// Program that prints the `PipeWire` graph as JSON.
    pub pw_dump: &'a str,
    /// Program that queries the user D-Bus.
    pub busctl: &'a str,
}

impl Commands<'static> {
    /// The real programs, resolved through `PATH`.
    pub const SYSTEM: Commands<'static> = Commands {
        pw_dump: "pw-dump",
        busctl: "busctl",
    };
}

#[derive(Debug, Error)]
enum ReadError {
    #[error("spawning {program}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("reading output of {program}")]
    Read {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("waiting for {program}")]
    Wait {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("{program} did not finish within {seconds} s")]
    Timeout { program: String, seconds: u64 },
    #[error("{program} exited with {status}")]
    Status { program: String, status: ExitStatus },
    #[error("parsing output of {program} as JSON")]
    ParseDump {
        program: String,
        #[source]
        source: serde_json::Error,
    },
}

fn node_props(obj: &Value) -> Option<&Value> {
    obj.pointer("/info/props")
}

fn node_name(obj: &Value) -> Option<&str> {
    obj.pointer("/info/props/node.name").and_then(Value::as_str)
}

fn first_props(node: &Value) -> Option<&Value> {
    node.pointer("/info/params/Props/0")
        .filter(|p| p.is_object())
}

fn mean_cbrt(node: &Value) -> Option<f64> {
    let volumes = first_props(node)?.get("channelVolumes")?.as_array()?;
    if volumes.is_empty() {
        return None;
    }
    let sum = volumes.iter().map(Value::as_f64).sum::<Option<f64>>()?;
    let count = f64::from(u32::try_from(volumes.len()).ok()?);
    Some((sum / count).max(0.0).cbrt())
}

fn is_muted(node: &Value) -> bool {
    first_props(node)
        .and_then(|p| p.get("mute"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn default_sink_name(dump: &[Value]) -> Option<&str> {
    dump.iter()
        .filter(|o| o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Metadata"))
        .filter(|o| o.pointer("/props/metadata.name").and_then(Value::as_str) == Some("default"))
        .filter_map(|o| o.get("metadata").and_then(Value::as_array))
        .flatten()
        .filter(|e| e.get("key").and_then(Value::as_str) == Some("default.audio.sink"))
        .find_map(|e| e.pointer("/value/name").and_then(Value::as_str))
}

fn percent(factor: f64) -> u8 {
    let scaled = (factor * 100.0).round();
    (0..=100u8)
        .rev()
        .find(|&v| f64::from(v) <= scaled)
        .unwrap_or(0)
}

fn level(playing: bool, muted: bool, volume: u8) -> Level {
    if !playing || muted || volume == 0 {
        Level::Off
    } else if volume <= 40 {
        Level::Low
    } else if volume <= 70 {
        Level::Mid
    } else {
        Level::High
    }
}

/// Compute the overlay state from a `pw-dump` document and the MPRIS
/// playback status, when known.
#[must_use]
pub fn compute_state(dump: &Value, playback: Option<&str>) -> MusicState {
    let Some(dump) = dump.as_array() else {
        return MusicState::NO_MUSIC;
    };
    let Some(spotify) = dump.iter().find(|o| {
        node_name(o) == Some("spotify")
            && node_props(o)
                .and_then(|p| p.get("media.class"))
                .and_then(Value::as_str)
                == Some("Stream/Output/Audio")
    }) else {
        return MusicState::NO_MUSIC;
    };

    let sink =
        default_sink_name(dump).and_then(|name| dump.iter().find(|o| node_name(o) == Some(name)));
    let spotify_factor = mean_cbrt(spotify);
    let sink_factor = sink.and_then(mean_cbrt).unwrap_or(1.0);
    let volume = spotify_factor.map_or(0, |f| percent(f * sink_factor));

    let muted = is_muted(spotify) || sink.is_some_and(is_muted);
    let playing = match playback {
        Some(status) => status == "Playing",
        None => {
            node_props(spotify)
                .and_then(|p| p.get("pulse.corked"))
                .and_then(Value::as_str)
                != Some("true")
        }
    };
    MusicState {
        playing,
        muted,
        volume,
        level: level(playing, muted, volume),
        track: None,
        jam: None,
        bpm: None,
        catjam: false,
        heart_rate: None,
        stocks: Vec::new(),
        steps: None,
    }
}

fn wait_with_deadline(
    child: &mut std::process::Child,
    program: &str,
) -> Result<ExitStatus, ReadError> {
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ReadError::Timeout {
                    program: program.to_owned(),
                    seconds: COMMAND_TIMEOUT.as_secs(),
                });
            }
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ReadError::Wait {
                    program: program.to_owned(),
                    source,
                });
            }
        }
    }
}

fn run(program: &str, args: &[&str]) -> Result<Vec<u8>, ReadError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| ReadError::Spawn {
            program: program.to_owned(),
            source,
        })?;
    let mut stdout = child.stdout.take().expect("stdout was requested as piped");
    thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            stdout.read_to_end(&mut buf).map(|_| buf)
        });
        let outcome = wait_with_deadline(&mut child, program);
        let output = reader.join().expect("reader thread does not panic");
        let status = outcome?;
        if !status.success() {
            return Err(ReadError::Status {
                program: program.to_owned(),
                status,
            });
        }
        output.map_err(|source| ReadError::Read {
            program: program.to_owned(),
            source,
        })
    })
}

fn read_dump(commands: &Commands<'_>) -> Result<Value, ReadError> {
    let out = run(commands.pw_dump, &[])?;
    serde_json::from_slice(&out).map_err(|source| ReadError::ParseDump {
        program: commands.pw_dump.to_owned(),
        source,
    })
}

fn parse_playback(output: &str) -> Option<String> {
    let mut parts = output.split('"');
    parts.next()?;
    let status = parts.next()?;
    parts.next()?;
    Some(status.to_owned())
}

fn read_playback(commands: &Commands<'_>) -> Result<Option<String>, ReadError> {
    let out = run(
        commands.busctl,
        &[
            "--user",
            "get-property",
            "org.mpris.MediaPlayer2.spotify",
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
            "PlaybackStatus",
        ],
    )?;
    Ok(parse_playback(&String::from_utf8_lossy(&out)))
}

fn read_track(commands: &Commands<'_>) -> Result<Option<Track>, ReadError> {
    let out = run(
        commands.busctl,
        &[
            "--user",
            "--json=short",
            "get-property",
            "org.mpris.MediaPlayer2.spotify",
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player",
            "Metadata",
        ],
    )?;
    Ok(parse_metadata(&String::from_utf8_lossy(&out)))
}

fn chain(err: &dyn Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Read the current state using the given programs; never fails, falling
/// back to [`MusicState::NO_MUSIC`] when `pw-dump` cannot be read.
#[must_use]
pub fn read_state_with(commands: &Commands<'_>) -> MusicState {
    let dump = match read_dump(commands) {
        Ok(dump) => dump,
        Err(err) => {
            tracing::warn!(error = %chain(&err), "reading pw-dump failed");
            return MusicState::NO_MUSIC;
        }
    };
    let playback = match read_playback(commands) {
        Ok(playback) => playback,
        Err(err) => {
            tracing::debug!(error = %chain(&err), "reading playback status failed");
            None
        }
    };
    let mut state = compute_state(&dump, playback.as_deref());
    state.track = match read_track(commands) {
        Ok(track) => track,
        Err(err) => {
            tracing::debug!(error = %chain(&err), "reading track metadata failed");
            None
        }
    };
    state
}

/// Read the current state with the real `pw-dump` and `busctl`.
#[must_use]
pub fn read_state() -> MusicState {
    read_state_with(&Commands::SYSTEM)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::{Mutex, PoisonError};

    use serde_json::json;

    use super::*;

    static SPAWN_LOCK: Mutex<()> = Mutex::new(());

    const SPOTIFY_68: &str = include_str!("../fixtures/spotify_68.json");
    const NO_SPOTIFY: &str = include_str!("../fixtures/no_spotify.json");

    fn load(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    fn find_node<'a>(dump: &'a mut Value, name: &str) -> &'a mut Value {
        dump.as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| node_name(o) == Some(name))
            .unwrap()
    }

    fn props0<'a>(dump: &'a mut Value, name: &str) -> &'a mut Value {
        find_node(dump, name)
            .pointer_mut("/info/params/Props/0")
            .unwrap()
    }

    fn with_vols(sp: f64, sk: f64) -> Value {
        let mut d = load(SPOTIFY_68);
        props0(&mut d, "spotify")["channelVolumes"] = json!([sp, sp]);
        props0(&mut d, "alsa_output.x")["channelVolumes"] = json!([sk, sk]);
        d
    }

    fn state(volume: u8, level: Level, playing: bool, muted: bool) -> MusicState {
        MusicState {
            playing,
            muted,
            volume,
            level,
            track: None,
            jam: None,
            bpm: None,
            catjam: false,
            heart_rate: None,
            stocks: Vec::new(),
            steps: None,
        }
    }

    #[test]
    fn playing() {
        assert_eq!(
            compute_state(&load(SPOTIFY_68), Some("Playing")),
            state(68, Level::Mid, true, false)
        );
    }

    #[test]
    fn paused() {
        assert_eq!(
            compute_state(&load(SPOTIFY_68), Some("Paused")),
            state(68, Level::Off, false, false)
        );
    }

    #[test]
    fn no_spotify() {
        assert_eq!(compute_state(&load(NO_SPOTIFY), None), MusicState::NO_MUSIC);
    }

    #[test]
    fn missing_props_no_crash() {
        let mut d = load(SPOTIFY_68);
        find_node(&mut d, "spotify")["info"]
            .as_object_mut()
            .unwrap()
            .remove("params");
        let s = compute_state(&d, Some("Playing"));
        assert_eq!(s.volume, 0);
        assert_eq!(s.level, Level::Off);
    }

    #[test]
    fn cubic_scale() {
        assert_eq!(
            compute_state(&with_vols(0.125, 1.0), Some("Playing")).volume,
            50
        );
    }

    #[test]
    fn sink_muted() {
        let mut d = with_vols(0.125, 1.0);
        props0(&mut d, "alsa_output.x")["mute"] = json!(true);
        let s = compute_state(&d, Some("Playing"));
        assert!(s.muted);
        assert_eq!(s.level, Level::Off);
        assert_eq!(s.volume, 50);
    }

    #[test]
    fn stream_muted() {
        let mut d = load(SPOTIFY_68);
        props0(&mut d, "spotify")["mute"] = json!(true);
        let s = compute_state(&d, Some("Playing"));
        assert!(s.muted);
        assert_eq!((s.level, s.volume), (Level::Off, 68));
    }

    #[test]
    fn threshold_edges() {
        let cases = [
            (40u8, Level::Low),
            (41, Level::Mid),
            (70, Level::Mid),
            (71, Level::High),
            (1, Level::Low),
            (100, Level::High),
        ];
        for (pct, expected) in cases {
            let cube = (f64::from(pct) / 100.0).powi(3);
            let s = compute_state(&with_vols(cube, 1.0), Some("Playing"));
            assert_eq!((s.volume, s.level), (pct, expected));
        }
    }

    #[test]
    fn zero_volume_off() {
        let s = compute_state(&with_vols(0.0, 1.0), Some("Playing"));
        assert_eq!((s.volume, s.level), (0, Level::Off));
    }

    #[test]
    fn clamp() {
        assert_eq!(
            compute_state(&with_vols(5.0, 5.0), Some("Playing")).volume,
            100
        );
    }

    #[test]
    fn no_sink_factor_one() {
        let mut d = load(SPOTIFY_68);
        d.as_array_mut().unwrap().retain(|o| {
            o.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Metadata")
                && node_name(o) != Some("alsa_output.x")
        });
        assert_eq!(compute_state(&d, Some("Playing")).volume, 68);
    }

    #[test]
    fn playback_none_falls_back_to_corked() {
        let mut d = load(SPOTIFY_68);
        assert!(compute_state(&d, None).playing);
        find_node(&mut d, "spotify")["info"]["props"]["pulse.corked"] = json!("true");
        assert!(!compute_state(&d, None).playing);
    }

    #[test]
    fn garbage_input() {
        let junk = json!([null, 3, "x", {"info": 5}]);
        assert_eq!(compute_state(&junk, None).level, Level::Off);
        assert_eq!(compute_state(&json!({"a": 1}), None), MusicState::NO_MUSIC);
    }

    #[test]
    fn serializes_to_documented_json() {
        assert_eq!(
            serde_json::to_value(state(68, Level::Mid, true, false)).unwrap(),
            json!({"playing": true, "muted": false, "volume": 68, "level": "mid", "track": null, "jam": null, "bpm": null, "catjam": false, "heart_rate": null, "stocks": [], "steps": null})
        );
    }

    #[test]
    fn parse_playback_takes_first_quoted_text() {
        assert_eq!(
            parse_playback("s \"Playing\"\n").as_deref(),
            Some("Playing")
        );
        assert_eq!(parse_playback("s Playing"), None);
    }

    fn script(dir: &Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn read_state_survives_spawn_failure() {
        let _guard = lock();
        let commands = Commands {
            pw_dump: "/nonexistent/pw-dump",
            busctl: "/nonexistent/busctl",
        };
        assert_eq!(read_state_with(&commands), MusicState::NO_MUSIC);
    }

    #[test]
    fn read_state_happy() {
        let _guard = lock();
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("dump.json");
        fs::write(&fixture, SPOTIFY_68).unwrap();
        let pw_dump = script(
            dir.path(),
            "pw-dump",
            &format!("cat {}", fixture.to_str().unwrap()),
        );
        let busctl = script(dir.path(), "busctl", "echo 's \"Playing\"'");
        let commands = Commands {
            pw_dump: &pw_dump,
            busctl: &busctl,
        };
        assert_eq!(
            read_state_with(&commands),
            state(68, Level::Mid, true, false)
        );
    }

    #[test]
    fn bad_json_and_nonzero() {
        let _guard = lock();
        let dir = tempfile::tempdir().unwrap();
        let pw_dump = script(dir.path(), "pw-dump", "echo 'not json'");
        let busctl = script(dir.path(), "busctl", "exit 1");
        let commands = Commands {
            pw_dump: &pw_dump,
            busctl: &busctl,
        };
        assert_eq!(read_state_with(&commands), MusicState::NO_MUSIC);
    }

    #[test]
    fn busctl_failure_falls_back_to_corked() {
        let _guard = lock();
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("dump.json");
        fs::write(&fixture, SPOTIFY_68).unwrap();
        let pw_dump = script(
            dir.path(),
            "pw-dump",
            &format!("cat {}", fixture.to_str().unwrap()),
        );
        let busctl = script(dir.path(), "busctl", "exit 1");
        let commands = Commands {
            pw_dump: &pw_dump,
            busctl: &busctl,
        };
        assert_eq!(
            read_state_with(&commands),
            state(68, Level::Mid, true, false)
        );
    }

    #[test]
    fn read_state_includes_track() {
        let _guard = lock();
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("dump.json");
        fs::write(&fixture, SPOTIFY_68).unwrap();
        let meta = dir.path().join("meta.json");
        fs::write(&meta, include_str!("../fixtures/metadata.json")).unwrap();
        let pw_dump = script(
            dir.path(),
            "pw-dump",
            &format!("cat {}", fixture.to_str().unwrap()),
        );
        let busctl = script(
            dir.path(),
            "busctl",
            &format!(
                "case \"$*\" in *Metadata) cat {} ;; *) echo 's \"Playing\"' ;; esac",
                meta.to_str().unwrap()
            ),
        );
        let commands = Commands {
            pw_dump: &pw_dump,
            busctl: &busctl,
        };
        let got = read_state_with(&commands);
        assert_eq!(got.track.unwrap().title, "Jaka Jaan");
        assert!(got.playing);
    }

    #[test]
    fn timeout() {
        let _guard = lock();
        let dir = tempfile::tempdir().unwrap();
        let pw_dump = script(dir.path(), "pw-dump", "exec sleep 5");
        let busctl = script(dir.path(), "busctl", "exit 1");
        let commands = Commands {
            pw_dump: &pw_dump,
            busctl: &busctl,
        };
        let started = Instant::now();
        assert_eq!(read_state_with(&commands), MusicState::NO_MUSIC);
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
