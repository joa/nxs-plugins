//! The window and gain of a weighted overlap-add (WOLA) short-time Fourier transform.
//!
//! Each frame is windowed before the FFT (analysis) and again after the inverse FFT
//! (synthesis), then overlap-added every `hop` samples. With the same window w on
//! both sides, an unmodified spectrum comes back as the input times
//!
//! ```text
//!   S(n) = Σₘ w²(n − m·hop)
//! ```
//!
//! which must be the same for every n (J. O. Smith, *Spectral Audio Signal
//! Processing*, "Choice of WOLA Window": the window must be power complementary).
//! Periodic Hann at a hop of N/4 gives S = 3/2. [`wola_gain`] computes S rather than
//! trusting the number, and refuses a window and hop that don't qualify.

use std::f64::consts::PI;

/// Periodic Hann, w(n) = ½ − ½·cos(2πn/N): the DFT-even form, whose shifted copies
/// sum exactly (the symmetric form, over N − 1, does not). In f64; the audio path
/// stores it as f32, which moves S by about 1e-7 (−140 dB), measured in the tests.
pub fn hann(n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos())
        .collect()
}

/// The overlap-add sum S of `window²` at `hop`, and the gain 1/S that undoes it.
/// `None` if S varies by more than `tolerance` across a hop (the window and hop are
/// not power complementary).
pub fn wola_gain(window: &[f64], hop: usize, tolerance: f64) -> Option<(f64, f64)> {
    let n = window.len();
    assert!(
        hop > 0 && n.is_multiple_of(hop),
        "the hop must divide the frame"
    );
    let sums: Vec<f64> = (0..hop)
        .map(|i| (i..n).step_by(hop).map(|j| window[j].powi(2)).sum())
        .collect();
    let (lo, hi) = sums
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &s| (lo.min(s), hi.max(s)));
    let mean = sums.iter().sum::<f64>() / hop as f64;
    (hi - lo <= tolerance).then_some((mean, 1.0 / mean))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rfft::RealFft;

    /// U2 (docs/floof/design.md §14), first half: S = 1.5 ± 1e-9 for periodic Hann
    /// at N/4, and the gain is derived, not typed.
    #[test]
    fn hann_squared_at_a_quarter_hop_sums_to_three_halves() {
        for n in [2048, 4096, 8192] {
            let (sum, gain) = wola_gain(&hann(n), n / 4, 1e-9).expect("power complementary");
            println!("U2 N = {n}: S = {sum:.16}, gain {gain:.16}");
            assert!((sum - 1.5).abs() <= 1e-9);
        }
        // Half overlap is not enough for Hann²: refused.
        assert!(wola_gain(&hann(2048), 1024, 1e-6).is_none());
        // Stored as f32, as the audio path uses it: S moves by about 1e-7.
        let single: Vec<f64> = hann(2048).iter().map(|&w| w as f32 as f64).collect();
        let (lo, hi) = (0..512)
            .map(|i| {
                (i..2048)
                    .step_by(512)
                    .map(|j| single[j].powi(2))
                    .sum::<f64>()
            })
            .fold((f64::MAX, f64::MIN), |(lo, hi), s| (lo.min(s), hi.max(s)));
        println!("U2 f32 window: S within [{lo:.10}, {hi:.10}]");
        assert!((lo - 1.5).abs() < 1e-6 && (hi - 1.5).abs() < 1e-6);
    }

    /// U2, second half: an impulse at every position of a frame comes back through an
    /// unmodified STFT, delayed by the frame, within 1e-6.
    #[test]
    fn an_unmodified_stft_returns_an_impulse_anywhere() {
        let n = 2048;
        let hop = n / 4;
        let (_, gain) = wola_gain(&hann(n), hop, 1e-9).unwrap();
        let window: Vec<f32> = hann(n).iter().map(|&w| w as f32).collect();
        let gain = gain as f32;
        let mut fft = RealFft::new(n);
        let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
        let mut frame = vec![0.0; n];
        let mut worst = 0.0f32;
        // The signal: silence, an impulse at `at`, silence; long enough that every
        // output sample near the impulse has all four overlapping frames.
        let len = 4 * n;
        for at in 0..n {
            let at = n + at;
            let mut out = vec![0.0f32; len + n];
            let mut start = 0;
            while start + n <= len {
                for i in 0..n {
                    let x = if start + i == at { 1.0 } else { 0.0 };
                    frame[i] = x * window[i];
                }
                fft.forward(&frame, &mut re, &mut im);
                fft.inverse(&re, &im, &mut frame);
                for i in 0..n {
                    out[start + i] += frame[i] * window[i] * gain;
                }
                start += hop;
            }
            for (t, &y) in out.iter().enumerate().take(len - n).skip(n) {
                let want = if t == at { 1.0 } else { 0.0 };
                worst = worst.max((y - want).abs());
            }
        }
        println!("U2 impulse: worst error {worst:.2e}");
        assert!(worst <= 1e-6, "{worst:e}");
    }
}
