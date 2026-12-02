//! Echo by echo: the loudness of each echo of a delay, and how deep two renders null.
//!
//! A delay fed a burst shorter than its time T plays the burst again in every window
//! [start + n·T, start + (n+1)·T). The loudness of echo n is the K-weighted power of
//! that window (BS.1770's weighting, both channels summed, as LUFS). It is not gated:
//! the windows are shorter than BS.1770's 400 ms blocks, and the silence between
//! bursts is the same in every window, so it cancels when echoes are compared.
//!
//! ```text
//!  level │ ▇▇            dry, then echo 1, 2, 3 … each in its own window of T
//!        │ ▇▇   ▆▆   ▅▅   ▃▃   ▂▂
//!        └─┴────┴────┴────┴────┴──► time
//!          start  +T  +2T  +3T
//! ```
//!
//! The weighting runs over the whole signal before it is cut, so a window starts with
//! the filter already settled, as it would be in a meter.

use nxs_dsp::loudness::{KWeighting, power_to_lufs};

/// K-weighted loudness (LUFS, ungated) of `count` consecutive windows of `period`
/// samples, the first starting at `start`.
pub fn window_loudness(
    left: &[f32],
    right: &[f32],
    rate: f64,
    start: usize,
    period: usize,
    count: usize,
) -> Vec<f64> {
    let weigh = |x: &[f32]| -> Vec<f64> {
        let mut k = KWeighting::new(rate);
        x.iter().map(|&v| k.tick(v as f64)).collect()
    };
    let (l, r) = (weigh(left), weigh(right));
    (0..count)
        .map(|n| {
            let a = start + n * period;
            let b = (a + period).min(l.len());
            if a >= b {
                return f64::NEG_INFINITY;
            }
            let power: f64 =
                (a..b).map(|i| l[i] * l[i] + r[i] * r[i]).sum::<f64>() / (b - a) as f64;
            power_to_lufs(power)
        })
        .collect()
}

/// How deep `test` nulls against `reference`: the power of their difference relative
/// to the reference's, in dB. Bit-identical renders give −∞.
pub fn null_depth_db(reference: &[f32], test: &[f32]) -> f64 {
    assert_eq!(reference.len(), test.len(), "renders differ in length");
    let (mut diff, mut power) = (0.0f64, 0.0f64);
    for (&a, &b) in reference.iter().zip(test) {
        let d = a as f64 - b as f64;
        diff += d * d;
        power += a as f64 * a as f64;
    }
    if diff == 0.0 {
        f64::NEG_INFINITY
    } else {
        10.0 * (diff / power.max(1e-300)).log10()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::pink;

    const RATE: f64 = 48_000.0;

    /// An echo train with known gains: each echo is the burst again, n·3 dB down.
    #[test]
    fn an_echo_train_reads_its_gains() {
        let period = (0.3 * RATE) as usize;
        let burst = pink(7, (0.1 * RATE) as usize, 0.25);
        let mut l = vec![0.0f32; period * 10];
        for n in 0..9 {
            let g = 10f32.powf(-3.0 * n as f32 / 20.0);
            for (i, &v) in burst.iter().enumerate() {
                l[n * period + i] = v * g;
            }
        }
        let levels = window_loudness(&l, &l, RATE, 0, period, 9);
        for (n, level) in levels.iter().enumerate() {
            let step = level - levels[0];
            assert!(
                (step + 3.0 * n as f64).abs() < 0.1,
                "echo {n}: {step:.3} LU"
            );
        }
    }

    /// Mono pink at −23 dBFS-ish reads the same in both channels as twice one channel.
    #[test]
    fn channels_add_in_power() {
        let x = pink(3, (2.0 * RATE) as usize, 0.1);
        let silent = vec![0.0f32; x.len()];
        let both = window_loudness(&x, &x, RATE, 0, x.len(), 1)[0];
        let one = window_loudness(&x, &silent, RATE, 0, x.len(), 1)[0];
        assert!((both - one - 3.0103).abs() < 0.01, "{both} vs {one}");
    }

    #[test]
    fn null_depth_of_equal_and_perturbed_renders() {
        let x = pink(5, 48_000, 0.3);
        assert_eq!(null_depth_db(&x, &x), f64::NEG_INFINITY);
        // A copy with a −140 dB (re RMS) perturbation: every 100th sample moved by
        // 1e-6·RMS (about ten f32 steps, so rounding moves the result by < 0.5 dB).
        let rms = crate::rms(&x) as f64;
        let y: Vec<f32> = x
            .iter()
            .enumerate()
            .map(|(i, &v)| (v as f64 + if i % 100 == 0 { 1e-6 * rms } else { 0.0 }) as f32)
            .collect();
        // f32 rounding of the perturbed samples is part of what is measured, so
        // compare against the perturbation that actually landed.
        let landed: f64 = x
            .iter()
            .zip(&y)
            .map(|(&a, &b)| (a as f64 - b as f64).powi(2))
            .sum::<f64>()
            / x.iter().map(|&a| (a as f64).powi(2)).sum::<f64>();
        let depth = null_depth_db(&x, &y);
        assert!((depth - 10.0 * landed.log10()).abs() < 1e-9, "{depth}");
        assert!((depth + 140.0).abs() < 1.0, "{depth:.2} dB, want −140 ± 1");
    }
}
