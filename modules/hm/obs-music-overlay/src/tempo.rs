//! BPM estimation from raw audio samples.

use std::str::FromStr;

use thiserror::Error;

/// Inclusive BPM range in which catJAM is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpmRange {
    /// Lower bound, inclusive.
    pub min: f32,
    /// Upper bound, inclusive.
    pub max: f32,
}

/// A `--catjam-bpm` value that is not `MIN-MAX` with `0 < MIN < MAX`.
#[derive(Debug, Error)]
#[error("expected MIN-MAX with 0 < MIN < MAX, overlapping 80-160, got {0:?}")]
pub struct RangeError(pub String);

impl BpmRange {
    /// 110 to 130 BPM.
    pub const DEFAULT: BpmRange = BpmRange {
        min: 110.0,
        max: 130.0,
    };

    /// Whether `bpm` lies within the range, bounds included.
    #[must_use]
    pub fn contains(&self, bpm: f32) -> bool {
        (self.min..=self.max).contains(&bpm)
    }
}

impl FromStr for BpmRange {
    type Err = RangeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || RangeError(s.to_owned());
        let (lo, hi) = s.split_once('-').ok_or_else(bad)?;
        let min: f32 = lo.trim().parse().map_err(|_| bad())?;
        let max: f32 = hi.trim().parse().map_err(|_| bad())?;
        if min.is_finite()
            && max.is_finite()
            && min > 0.0
            && min < max
            && max >= 80.0
            && min < 160.0
        {
            Ok(BpmRange { min, max })
        } else {
            Err(bad())
        }
    }
}

const FRAME: usize = 256;
const HOP: usize = 64;
const MIN_SECS: usize = 2;
const MIN_RMS: f32 = 1e-4;
const MIN_PEAK: f32 = 0.2;
const SEARCH_MIN_BPM: f32 = 60.0;
const SEARCH_MAX_BPM: f32 = 200.0;

/// Positive first difference of the frame RMS, mean removed.
#[expect(clippy::cast_precision_loss, reason = "frame sizes are small")]
fn onset_envelope(samples: &[f32]) -> Vec<f32> {
    let rms: Vec<f32> = samples
        .windows(FRAME)
        .step_by(HOP)
        .map(|w| (w.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt())
        .collect();
    let mut onset: Vec<f32> = rms.windows(2).map(|p| (p[1] - p[0]).max(0.0)).collect();
    let mean = onset.iter().sum::<f32>() / onset.len().max(1) as f32;
    for o in &mut onset {
        *o -= mean;
    }
    onset
}

/// Normalized autocorrelation of `x` at `lag`.
#[expect(clippy::cast_precision_loss, reason = "lengths are small")]
fn autocorr(x: &[f32], lag: usize, energy: f32) -> f32 {
    let n = x.len();
    let sum: f32 = x[..n - lag].iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
    sum / energy * n as f32 / (n - lag) as f32
}

/// Estimate the tempo of `samples` (mono, `rate` Hz), folded into [80, 160).
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "lags and sample counts are small and positive"
)]
pub fn estimate(samples: &[f32], rate: u32) -> Option<f32> {
    if rate == 0 || samples.len() < rate as usize * MIN_SECS {
        return None;
    }
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    if power.sqrt() < MIN_RMS {
        return None;
    }
    let onset = onset_envelope(samples);
    let energy: f32 = onset.iter().map(|v| v * v).sum();
    if energy <= 0.0 {
        return None;
    }
    let fps = rate as f32 / HOP as f32;
    let lo = ((fps * 60.0 / SEARCH_MAX_BPM).floor() as usize).max(2);
    let hi = (fps * 60.0 / SEARCH_MIN_BPM).ceil() as usize;
    if onset.len() <= hi + 2 {
        return None;
    }
    let acf: Vec<f32> = (lo - 1..=hi + 1)
        .map(|l| autocorr(&onset, l, energy))
        .collect();
    let (best, peak) = (1..acf.len() - 1)
        .map(|i| (i, acf[i]))
        .filter(|&(i, v)| v >= acf[i - 1] && v >= acf[i + 1])
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if peak < MIN_PEAK {
        return None;
    }
    let (a, b, c) = (acf[best - 1], acf[best], acf[best + 1]);
    let denom = a - 2.0 * b + c;
    let shift = if denom < 0.0 {
        (0.5 * (a - c) / denom).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let lag = (best + lo - 1) as f32 + shift;
    let mut pick = (fold(60.0 * fps / lag), f32::MIN);
    for ratio in [1.0, 2.0 / 3.0, 1.5, 2.0, 0.5, 4.0 / 3.0, 0.75] {
        let bpm = fold(60.0 * fps / (lag * ratio));
        let score = comb_score(&onset, energy, 60.0 * fps / bpm).max(0.0) * tempo_prior(bpm);
        if score > pick.1 + 1e-4 {
            pick = (bpm, score);
        }
    }
    Some(pick.0)
}

/// Log-Gaussian prior centred at 120 BPM, sigma half an octave.
fn tempo_prior(bpm: f32) -> f32 {
    let octaves = (bpm / 120.0).log2() / 0.5;
    (-0.5 * octaves * octaves).exp()
}

/// Fold `bpm` into [80, 160) by powers of two.
fn fold(mut bpm: f32) -> f32 {
    while bpm < 80.0 {
        bpm *= 2.0;
    }
    while bpm >= 160.0 {
        bpm /= 2.0;
    }
    bpm
}

/// Sum of the autocorrelation at `lag` and its first three multiples, so a
/// true beat period outscores a sub-rhythm that only lines up occasionally.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "lags are small and positive"
)]
fn comb_score(onset: &[f32], energy: f32, lag: f32) -> f32 {
    (1..=4)
        .map(|k| (lag * k as f32).round() as usize)
        .filter(|&l| l >= 2 && l <= onset.len() / 2)
        .map(|l| {
            // Tolerate rounding of fractional lags by taking the best neighbour.
            (l - 1..=l + 1)
                .map(|m| autocorr(onset, m, energy))
                .fold(f32::MIN, f32::max)
        })
        .sum()
}

#[cfg(test)]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test helpers"
)]
mod tests {
    use super::*;

    fn clicks(bpm: f32, rate: u32, secs: f32) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        let period = (rate as f32 * 60.0 / bpm) as usize;
        let mut out = vec![0.0f32; n];
        let mut i = 0;
        while i < n {
            for k in 0..200.min(n - i) {
                let sign = if k % 2 == 0 { 0.8 } else { -0.8 };
                out[i + k] = (1.0 - k as f32 / 200.0) * sign;
            }
            i += period;
        }
        out
    }

    fn near(got: Option<f32>, want: f32) {
        let got = got.expect("a tempo");
        assert!((got - want).abs() <= 2.0, "got {got}, want {want}");
    }

    #[test]
    fn detects_tempos() {
        for bpm in [100.0, 120.0, 128.0, 150.0] {
            near(estimate(&clicks(bpm, 8000, 8.0), 8000), bpm);
        }
    }
    #[test]
    fn folds_half_time() {
        near(estimate(&clicks(60.0, 8000, 8.0), 8000), 120.0);
    }
    #[test]
    fn folds_double_time() {
        near(estimate(&clicks(200.0, 8000, 8.0), 8000), 100.0);
    }
    /// Weak kicks on every beat of a 4-beat bar plus strong hits at beats 0,
    /// 1.5 and 3: the strongest single lag is the 3:2 sub-rhythm (82 BPM),
    /// but only the beat period repeats across bars.
    #[test]
    fn prefers_beat_over_dotted_syncopation() {
        let rate = 8000;
        let t = rate as f32 * 60.0 / 123.0;
        let mut out = vec![0.0f32; rate as usize * 8];
        for bar in 0..5 {
            let hits = [(0.0, 0.2), (1.0, 0.2), (2.0, 0.2), (3.0, 0.2)]
                .into_iter()
                .chain([(0.0, 1.0), (1.5, 1.0), (3.0, 1.0)]);
            for (pos, amp) in hits {
                let start = ((bar as f32 * 4.0 + pos) * t) as usize;
                for k in 0..200.min(out.len().saturating_sub(start)) {
                    let sign = if k % 2 == 0 { amp } else { -amp };
                    out[start + k] += (1.0 - k as f32 / 200.0) * sign;
                }
            }
        }
        near(estimate(&out, rate), 123.0);
    }
    #[test]
    fn kick_with_offbeat_hats() {
        let rate = 8000;
        let mut out = clicks(120.0, rate, 8.0);
        let period = rate as usize / 2;
        for start in (period / 2..out.len()).step_by(period) {
            for k in 0..60.min(out.len() - start) {
                let sign = if k % 2 == 0 { 0.3 } else { -0.3 };
                out[start + k] += (1.0 - k as f32 / 60.0) * sign;
            }
        }
        near(estimate(&out, rate), 120.0);
    }
    /// Kicks at 123 BPM (1.0) over a pulse train at 0.75 of the beat period
    /// (0.8): the louder beat must beat the 82 BPM fold of the other train.
    #[test]
    fn prefers_louder_beat_over_two_thirds() {
        let rate = 8000;
        let t = rate as f32 * 60.0 / 123.0;
        let mut out = vec![0.0f32; rate as usize * 8];
        for (period, amp) in [(t, 1.0f32), (t * 0.75, 0.8)] {
            let mut pos = 0.0f32;
            while (pos as usize) < out.len() {
                let start = pos as usize;
                for k in 0..200.min(out.len() - start) {
                    let sign = if k % 2 == 0 { amp } else { -amp };
                    out[start + k] += (1.0 - k as f32 / 200.0) * sign;
                }
                pos += period;
            }
        }
        near(estimate(&out, rate), 123.0);
    }
    #[test]
    fn silence_is_none() {
        assert_eq!(estimate(&vec![0.0; 64000], 8000), None);
    }
    #[test]
    fn short_is_none() {
        assert_eq!(estimate(&clicks(120.0, 8000, 1.0), 8000), None);
    }
    #[test]
    fn noise_is_none() {
        let mut x: u32 = 12345;
        let noise: Vec<f32> = (0..64000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
            })
            .collect();
        assert_eq!(estimate(&noise, 8000), None);
    }
    #[test]
    fn range_parses() {
        let r: BpmRange = "110-130".parse().unwrap();
        assert_eq!((r.min, r.max), (110.0, 130.0));
        assert!("70-90".parse::<BpmRange>().is_ok());
        for bad in [
            "130-110", "abc", "0-10", "110", "110-", "-5-10", "60-75", "170-190",
        ] {
            assert!(bad.parse::<BpmRange>().is_err(), "{bad}");
        }
    }
    #[test]
    fn range_inclusive() {
        let r = BpmRange::DEFAULT;
        assert!(r.contains(110.0) && r.contains(130.0) && r.contains(120.0));
        assert!(!r.contains(109.9) && !r.contains(130.5));
    }
}
