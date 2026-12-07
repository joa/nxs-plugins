//! What a spectrum's texture is: how noise-like (flatness), whether it repeats
//! (autocorrelation), and how much arrives before an event (pre-echo).
//!
//! Made for Floof's measurements (`docs/floof/design.md` §14 F4, S1–S2, T); each is
//! validated below on signals with known answers.

use crate::fft::{fft, power_spectrum};
use std::f64::consts::PI;

const FRAME: usize = 2048;

/// Spectral flatness (geometric over arithmetic mean of the power spectrum) between
/// `lo` and `hi` Hz, averaged over Hann frames at half overlap. Frames quieter than
/// −100 dB are skipped, and bins are floored 120 dB under each frame's loudest.
/// White noise reads e^(−γ) ≈ 0.561, a pure tone nearly 0.
pub fn flatness(x: &[f32], rate: f64, lo: f64, hi: f64) -> f64 {
    let window: Vec<f64> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / FRAME as f64).cos())
        .collect();
    let (k0, k1) = (
        (lo * FRAME as f64 / rate).ceil() as usize,
        (hi * FRAME as f64 / rate).floor() as usize,
    );
    let (mut sum, mut frames) = (0.0, 0);
    let mut start = 0;
    while start + FRAME <= x.len() {
        let p = power_spectrum(&x[start..start + FRAME], &window, FRAME);
        let band = &p[k0..=k1];
        let mean = band.iter().sum::<f64>() / band.len() as f64;
        if mean > 1e-10 * FRAME as f64 {
            // Bins more than 120 dB under the frame's loudest are at its floor: a
            // synthetic tone's empty bins hold rounding noise near 1e-30, and their
            // logarithms would decide the geometric mean.
            let floor = band.iter().cloned().fold(0.0, f64::max) * 1e-12;
            let log_mean = band.iter().map(|v| v.max(floor).ln()).sum::<f64>() / band.len() as f64;
            sum += log_mean.exp() / mean;
            frames += 1;
        }
        start += FRAME / 2;
    }
    if frames == 0 {
        0.0
    } else {
        sum / frames as f64
    }
}

/// The largest normalised autocorrelation r(τ)/r(0) for lags `lo` … `hi` samples
/// (the biased estimate, via one FFT).
pub fn autocorrelation_max(x: &[f32], lo: usize, hi: usize) -> f64 {
    let n = (2 * x.len()).next_power_of_two();
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    for (r, &v) in re.iter_mut().zip(x) {
        *r = v as f64;
    }
    fft(&mut re, &mut im);
    for k in 0..n {
        re[k] = re[k] * re[k] + im[k] * im[k];
        im[k] = 0.0;
    }
    fft(&mut re, &mut im); // real and even: the forward transform is the inverse·n
    let r0 = re[0];
    (lo..=hi.min(x.len() - 1))
        .map(|lag| re[lag] / r0)
        .fold(f64::MIN, f64::max)
}

/// Pre-echo: the energy of `with − without` in the `span` samples before `at`, in dB
/// re `reference` (the energy of the event put into the input).
pub fn pre_echo_db(with: &[f32], without: &[f32], at: usize, span: usize, reference: f64) -> f64 {
    let e: f64 = (at.saturating_sub(span)..at)
        .map(|i| ((with[i] - without[i]) as f64).powi(2))
        .sum();
    10.0 * (e / reference).max(1e-30).log10()
}

/// [`pre_echo_db`] above `corner` Hz, re the same band of a unit impulse: for an
/// event on a sound with nothing in that band. A process that changes the sound's
/// phases (any phase vocoder that synthesises phases) makes `with − without`
/// differ everywhere, before the event too, without any echo of it; above the
/// sound's top only the event's own energy can differ. The filter is causal
/// (`clicks::high_pass`), so it cannot ring ahead of the event itself.
pub fn pre_echo_above_db(
    with: &[f32],
    without: &[f32],
    at: usize,
    span: usize,
    rate: f64,
    corner: f64,
) -> f64 {
    let a = crate::clicks::high_pass(with, rate, corner);
    let b = crate::clicks::high_pass(without, rate, corner);
    let mut unit = vec![0.0f32; (0.1 * rate) as usize];
    unit[0] = 1.0;
    let reference: f64 = crate::clicks::high_pass(&unit, rate, corner)
        .iter()
        .map(|v| v * v)
        .sum();
    let e: f64 = (at.saturating_sub(span)..at)
        .map(|i| (a[i] - b[i]).powi(2))
        .sum();
    10.0 * (e / reference).max(1e-30).log10()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nxs_dsp::Noise;

    const RATE: f64 = 48_000.0;

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut g = Noise::new(seed);
        (0..n).map(|_| 0.3 * g.gaussian()).collect()
    }

    #[test]
    fn flatness_of_noise_and_a_sine() {
        let f = flatness(&noise(480_000, 1), RATE, 50.0, 16_000.0);
        assert!((f - 0.5615).abs() < 0.02, "noise: {f}");
        let s: Vec<f32> = (0..96_000)
            .map(|i| (2.0 * PI * 1000.0 * i as f64 / RATE).sin() as f32)
            .collect();
        let f = flatness(&s, RATE, 50.0, 16_000.0);
        assert!(f < 0.01, "sine: {f}");
    }

    #[test]
    fn autocorrelation_finds_a_loop_and_not_fresh_noise() {
        let period = 24_000;
        let base = noise(period, 2);
        let looped: Vec<f32> = (0..480_000).map(|i| base[i % period]).collect();
        let r = autocorrelation_max(&looped, 960, 96_000);
        assert!(r > 0.9, "looped: {r}");
        let r = autocorrelation_max(&noise(480_000, 3), 960, 96_000);
        assert!(r < 0.02, "fresh: {r}");
    }

    #[test]
    fn pre_echo_reads_a_known_copy() {
        let without = noise(48_000, 4);
        let mut with = without.clone();
        let at = 24_000;
        with[at] += 1.0;
        with[at - 960] += 0.1; // a copy at −20 dB, 20 ms early
        let got = pre_echo_db(&with, &without, at, 2064, 1.0);
        assert!((got + 20.0).abs() < 0.5, "{got}");
        // Above 8 kHz, the same copy reads the same; the impulse alone reads nothing
        // before itself (a causal filter).
        let got = pre_echo_above_db(&with, &without, at, 2064, RATE, 8000.0);
        assert!((got + 20.0).abs() < 0.5, "above: {got}");
        with[at - 960] -= 0.1;
        let got = pre_echo_above_db(&with, &without, at, 2064, RATE, 8000.0);
        assert!(got < -200.0, "impulse alone: {got}");
    }
}
