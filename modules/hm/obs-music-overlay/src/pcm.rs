//! Little-endian `f32` PCM decoding and a bounded sample ring.

use std::collections::VecDeque;

/// Decode little-endian `f32` samples from `bytes`, appending them to `out`.
///
/// Bytes that do not complete a sample are kept in `carry` for the next call.
pub fn decode(carry: &mut Vec<u8>, bytes: &[u8], out: &mut Vec<f32>) {
    carry.extend_from_slice(bytes);
    let whole = carry.len() / 4 * 4;
    let (chunks, _) = carry[..whole].as_chunks::<4>();
    out.extend(chunks.iter().map(|c| f32::from_le_bytes(*c)));
    carry.drain(..whole);
}

/// Fixed-capacity buffer of samples that drops the oldest when full.
#[derive(Debug)]
pub struct Ring {
    buf: VecDeque<f32>,
    cap: usize,
}

impl Ring {
    /// An empty ring that holds at most `cap` samples.
    #[must_use]
    pub fn new(cap: usize) -> Ring {
        Ring {
            buf: VecDeque::with_capacity(cap),
            cap,
        }
    }

    /// Append `s`, dropping the oldest samples beyond the capacity.
    pub fn push(&mut self, s: &[f32]) {
        self.buf.extend(s);
        let excess = self.buf.len().saturating_sub(self.cap);
        self.buf.drain(..excess);
    }

    /// The stored samples, oldest first.
    #[must_use]
    pub fn samples(&self) -> Vec<f32> {
        self.buf.iter().copied().collect()
    }

    /// Number of stored samples.
    #[must_use]
    #[expect(
        clippy::len_without_is_empty,
        reason = "the plan's API is len only; no caller needs is_empty"
    )]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Remove all stored samples.
    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[expect(
        clippy::assert_is_empty,
        reason = "verbatim test from the plan uses assert! on is_empty"
    )]
    fn decode_split_sample() {
        let bytes = 0.5f32.to_le_bytes();
        let (mut carry, mut out) = (Vec::new(), Vec::new());
        decode(&mut carry, &bytes[..3], &mut out);
        assert!(out.is_empty());
        assert_eq!(carry.len(), 3);
        decode(&mut carry, &bytes[3..], &mut out);
        assert_eq!(out, vec![0.5]);
        assert!(carry.is_empty());
    }
    #[test]
    fn decode_many() {
        let bytes: Vec<u8> = [1.0f32, -1.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (mut carry, mut out) = (Vec::new(), Vec::new());
        decode(&mut carry, &bytes, &mut out);
        assert_eq!(out, vec![1.0, -1.0]);
    }
    #[test]
    fn ring_drops_oldest() {
        let mut r = Ring::new(3);
        r.push(&[1.0, 2.0]);
        r.push(&[3.0, 4.0, 5.0]);
        assert_eq!((r.samples(), r.len()), (vec![3.0, 4.0, 5.0], 3));
        r.clear();
        assert_eq!(r.len(), 0);
    }
}
