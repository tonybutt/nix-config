//! Bluetooth heart-rate measurement parsing and the shared latest reading.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const STALE_AFTER: Duration = Duration::from_secs(5);

/// Parse a Heart Rate Measurement (0x2A37) value into beats per minute.
#[must_use]
pub fn parse_measurement(bytes: &[u8]) -> Option<u16> {
    let (&flags, rest) = bytes.split_first()?;
    let bpm = if flags & 1 == 0 {
        u16::from(*rest.first()?)
    } else {
        u16::from_le_bytes([*rest.first()?, *rest.get(1)?])
    };
    (bpm > 0).then_some(bpm)
}

/// Shared, cheaply cloneable latest heart rate; expires when not refreshed.
#[derive(Debug, Clone)]
pub struct HeartHandle {
    slot: Arc<Mutex<(Option<u16>, Option<Instant>)>>,
    stale_after: Duration,
}

impl Default for HeartHandle {
    fn default() -> Self {
        Self::with_stale_after(STALE_AFTER)
    }
}

impl HeartHandle {
    /// A handle whose readings expire after `stale_after`.
    #[must_use]
    pub fn with_stale_after(stale_after: Duration) -> HeartHandle {
        HeartHandle {
            slot: Arc::new(Mutex::new((None, None))),
            stale_after,
        }
    }

    /// A handle that always reports `bpm` (for tests and wiring).
    #[must_use]
    pub fn fixed(bpm: Option<u16>) -> HeartHandle {
        let h = HeartHandle::default();
        *h.slot.lock().unwrap_or_else(PoisonError::into_inner) = (bpm, None);
        h
    }

    /// Store a fresh reading.
    pub fn set(&self, bpm: Option<u16>) {
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = (bpm, Some(Instant::now()));
    }

    /// The latest reading, `None` when unknown or stale.
    #[must_use]
    pub fn get(&self) -> Option<u16> {
        let (bpm, at) = *self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match at {
            Some(t) if t.elapsed() > self.stale_after => None,
            _ => bpm,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn parses_u8() {
        assert_eq!(parse_measurement(&[0x06, 0x56]), Some(86));
    }
    #[test]
    fn parses_u16() {
        assert_eq!(parse_measurement(&[0x01, 0x2C, 0x01]), Some(300));
    }
    #[test]
    fn short_is_none() {
        assert_eq!(parse_measurement(&[]), None);
        assert_eq!(parse_measurement(&[0x00]), None);
        assert_eq!(parse_measurement(&[0x01, 0x2C]), None);
    }
    #[test]
    fn zero_is_none() {
        assert_eq!(parse_measurement(&[0x00, 0x00]), None);
    }
    #[test]
    fn fixed_never_expires() {
        assert_eq!(HeartHandle::fixed(Some(86)).get(), Some(86));
    }
    #[test]
    fn set_then_get() {
        let h = HeartHandle::default();
        assert_eq!(h.get(), None);
        h.set(Some(90));
        assert_eq!(h.get(), Some(90));
        h.set(None);
        assert_eq!(h.get(), None);
    }
    #[test]
    fn set_expires() {
        let h = HeartHandle::with_stale_after(Duration::from_millis(50));
        h.set(Some(90));
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(h.get(), None);
    }
}
