//! Sample-rate conversion by windowed-sinc interpolation.
//!
//! Formant analysis works on a signal resampled to twice the highest formant of
//! interest (as Praat does), so the LPC poles are spent on the formants and not on the
//! empty top octave.

use std::f64::consts::PI;

/// Resamples `x` from `from` Hz to `to` Hz. When going down, the sinc is widened so it
/// also low-passes at the new Nyquist frequency.
pub fn resample(x: &[f32], from: f64, to: f64) -> Vec<f64> {
    let ratio = to / from;
    let cutoff = ratio.min(1.0) * 0.95; // a little below Nyquist, as a guard band
    let half_width = 32.0 / cutoff; // taps on each side, in input samples
    let out_len = (x.len() as f64 * ratio).floor() as usize;

    (0..out_len)
        .map(|j| {
            let centre = j as f64 / ratio;
            let first = (centre - half_width).ceil().max(0.0) as usize;
            let last = ((centre + half_width).floor() as usize).min(x.len().saturating_sub(1));
            (first..=last)
                .map(|i| {
                    let t = i as f64 - centre;
                    let sinc = if t == 0.0 {
                        1.0
                    } else {
                        (PI * cutoff * t).sin() / (PI * cutoff * t)
                    };
                    // Hann taper over the kernel.
                    let taper = 0.5 + 0.5 * (PI * t / half_width).cos();
                    x[i] as f64 * cutoff * sinc * taper
                })
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_low_sine_and_its_level() {
        let x: Vec<f32> = (0..48000)
            .map(|i| (2.0 * PI * 440.0 * i as f64 / 48000.0).sin() as f32)
            .collect();
        let y = resample(&x, 48000.0, 11000.0);
        assert_eq!(y.len(), 11000);
        let peak = y[1000..10000].iter().fold(0.0_f64, |m, s| m.max(s.abs()));
        assert!((peak - 1.0).abs() < 0.01, "{peak}");
    }
}
