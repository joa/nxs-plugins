//! Lag: how many samples later one signal is than another, by cross-correlation.
//!
//! The cross-correlation r(k) = Σ a[n]·b[n + k] is largest at the k where b repeats a.
//! It is computed through the FFT (zero-padded, so it is linear, not circular), then
//! the peak is refined to a fraction of a sample by fitting a parabola through it and
//! its two neighbours:
//!
//! ```text
//!   r(k) │        ●            peak at k + δ, δ = (r₋ − r₊) / (2(r₋ − 2r₀ + r₊))
//!        │     ●     ●
//!        │  ●           ●
//!        └──────┬────────── k (samples)
//!               k
//! ```
//!
//! The parabola is a good fit for broadband signals; for a band-limited tone the peak
//! is wide and δ less reliable, so tests use noise or clicks.

use crate::fft::fft;

#[derive(Clone, Copy, Debug)]
pub struct Lag {
    /// Whole samples `b` is later than `a` (negative: earlier).
    pub samples: i64,
    /// The peak refined by a parabola, samples.
    pub refined: f64,
    /// The peak's correlation coefficient: 1 for an exact (scaled) copy, 0 for
    /// unrelated signals.
    pub coefficient: f64,
}

/// The lag of `b` behind `a`, searched within ±`max_lag` samples.
pub fn lag(a: &[f32], b: &[f32], max_lag: usize) -> Lag {
    let n = (a.len().max(b.len()) + max_lag + 1).next_power_of_two() * 2;
    let spectrum = |x: &[f32]| {
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        for (r, &v) in re.iter_mut().zip(x) {
            *r = v as f64;
        }
        fft(&mut re, &mut im);
        (re, im)
    };
    let (ar, ai) = spectrum(a);
    let (br, bi) = spectrum(b);
    // conj(A)·B, then the inverse FFT as a forward FFT of the conjugate, scaled.
    let mut re: Vec<f64> = (0..n).map(|k| ar[k] * br[k] + ai[k] * bi[k]).collect();
    let mut im: Vec<f64> = (0..n).map(|k| -(ar[k] * bi[k] - ai[k] * br[k])).collect();
    fft(&mut re, &mut im);
    let r = |k: i64| re[k.rem_euclid(n as i64) as usize] / n as f64;

    let max_lag = max_lag as i64;
    let best = (-max_lag..=max_lag)
        .max_by(|&x, &y| r(x).total_cmp(&r(y)))
        .unwrap_or(0);
    let (left, mid, right) = (r(best - 1), r(best), r(best + 1));
    let curvature = left - 2.0 * mid + right;
    let delta = if curvature < 0.0 {
        0.5 * (left - right) / curvature
    } else {
        0.0
    };
    let energy = |x: &[f32]| x.iter().map(|&v| v as f64 * v as f64).sum::<f64>();
    let norm = (energy(a) * energy(b)).sqrt();
    Lag {
        samples: best,
        refined: best as f64 + delta,
        coefficient: if norm > 0.0 { mid / norm } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nxs_dsp::Noise;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut g = Noise::new(seed);
        (0..n).map(|_| g.white()).collect()
    }

    /// `x` delayed by `d` whole samples, same length.
    fn shifted(x: &[f32], d: usize) -> Vec<f32> {
        (0..x.len())
            .map(|i| if i >= d { x[i - d] } else { 0.0 })
            .collect()
    }

    #[test]
    fn finds_known_whole_shifts_of_noise() {
        let x = noise(20_000, 3);
        for d in [0, 1, 46, 151, 2560, 9999] {
            let l = lag(&x, &shifted(&x, d), 12_000);
            assert_eq!(l.samples, d as i64, "shift {d}");
            assert!(
                (l.refined - d as f64).abs() < 0.05,
                "shift {d}: {}",
                l.refined
            );
        }
    }

    #[test]
    fn finds_a_negative_shift() {
        let x = noise(20_000, 5);
        let l = lag(&shifted(&x, 300), &x, 1000);
        assert_eq!(l.samples, -300);
    }

    #[test]
    fn a_scaled_copy_has_coefficient_one_and_unrelated_noise_near_zero() {
        let x = noise(20_000, 7);
        let y: Vec<f32> = shifted(&x, 100).iter().map(|v| 0.25 * v).collect();
        let l = lag(&x, &y, 500);
        assert_eq!(l.samples, 100);
        assert!(l.coefficient > 0.99, "{}", l.coefficient);
        let other = lag(&x, &noise(20_000, 8), 500);
        assert!(other.coefficient < 0.05, "{}", other.coefficient);
    }

    #[test]
    fn refines_a_half_sample_shift() {
        // A half-sample shift of noise: average neighbours (a two-tap low-pass whose
        // group delay is exactly 0.5), then 40 more whole samples.
        let x = noise(20_000, 11);
        let half: Vec<f32> = (0..x.len())
            .map(|i| 0.5 * (x[i] + if i > 0 { x[i - 1] } else { 0.0 }))
            .collect();
        let l = lag(&x, &shifted(&half, 40), 200);
        assert!((l.refined - 40.5).abs() < 0.05, "{}", l.refined);
    }
}
