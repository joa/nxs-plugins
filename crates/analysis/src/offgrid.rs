//! Aliasing in dBFS for a sound made of *known* partials, harmonic or not.
//!
//! [`aliasing`](crate::aliasing) assumes one harmonic series. A supersaw is five
//! detuned saws, so its spectrum is five interleaved series, and the energy between
//! one series' harmonics is another series, not aliasing. Here the caller lists every
//! partial the sound should contain (for example k·fᵢ below Nyquist for each
//! oscillator i), and anything else in the band is an off-grid product: a folded
//! partial, an intermodulation product or a bug.
//!
//! ```text
//!  dBFS │ ▌▌▌   ▌▌▌   ▌▌▌     expected partials (masked)
//!       │ ▌▌▌ ▖ ▌▌▌  ▖▌▌▌     ▖ = off-grid components: what we measure
//!       └──────────────────── Hz
//! ```
//!
//! Levels are absolute: a full-scale sine (amplitude 1) reads 0 dBFS, which is what
//! a budget in dBFS needs. A component's level is the power in its window main lobe
//! (±4 bins), so it doesn't depend on where it falls between bins.

use crate::fft::{blackman_harris, power_spectrum};
use crate::power_db;

#[derive(Clone, Copy, Debug)]
pub struct OffGrid {
    /// The loudest off-grid component in the band, dBFS.
    pub worst_dbfs: f64,
    /// Where it is, Hz.
    pub worst_hz: f64,
    /// All off-grid power in the band together, dBFS.
    pub total_dbfs: f64,
}

/// Bins either side of an expected partial that belong to it: the Blackman-Harris main
/// lobe (±4 bins) plus a margin for frequency error.
pub const MASK_BINS: f64 = 6.0;

/// Measures off-grid components between `band.0` and `band.1` Hz.
///
/// `partials` are the frequencies the sound should contain, in Hz; each masks
/// ±[`MASK_BINS`] around it. The analysis uses the longest power-of-two stretch of
/// `samples` up to 2^16, so pass a steady part of the sound.
pub fn off_grid(samples: &[f32], sample_rate: f64, partials: &[f64], band: (f64, f64)) -> OffGrid {
    let mut n = 1024;
    while n * 2 <= samples.len() && n < 1 << 16 {
        n *= 2;
    }
    let samples = &samples[..n.min(samples.len())];
    let window = blackman_harris(samples.len());
    let power = power_spectrum(samples, &window, n);
    let hz_per_bin = sample_rate / n as f64;

    // A full-scale sine puts (Σw/2)² into its peak bin and N·Σw²/4 into its main lobe
    // (Parseval over the one-sided spectrum); dividing by that reads it as 0 dBFS.
    let full_scale = n as f64 * window.iter().map(|w| w * w).sum::<f64>() / 4.0;

    let mut masked = vec![false; power.len()];
    for &hz in partials {
        let centre = hz / hz_per_bin;
        let lo = (centre - MASK_BINS).ceil().max(0.0) as usize;
        let hi = ((centre + MASK_BINS).floor().max(0.0) as usize).min(power.len() - 1);
        for m in masked.iter_mut().take(hi + 1).skip(lo) {
            *m = true;
        }
    }

    let first = (band.0 / hz_per_bin).ceil().max(1.0) as usize;
    let last = ((band.1 / hz_per_bin).floor() as usize).min(power.len() - 2);
    // Only unmasked bins count: next to a mask, a lobe would otherwise pick up the
    // skirt of an expected partial's own main lobe.
    let lobe = |k: usize| -> f64 {
        (k.saturating_sub(4)..=(k + 4).min(power.len() - 1))
            .filter(|&j| !masked[j])
            .map(|j| power[j])
            .sum()
    };

    let (mut total, mut worst, mut worst_bin) = (0.0, 0.0_f64, first);
    for k in first..=last {
        if masked[k] {
            continue;
        }
        total += power[k];
        // A component is a local peak; its level is the power of its main lobe.
        if power[k] >= power[k - 1] && power[k] >= power[k + 1] {
            let p = lobe(k);
            if p > worst {
                worst = p;
                worst_bin = k;
            }
        }
    }
    OffGrid {
        worst_dbfs: power_db(worst / full_scale),
        worst_hz: worst_bin as f64 * hz_per_bin,
        total_dbfs: power_db(total / full_scale),
    }
}

/// The partials of saws at `frequencies` below `max_hz`: k·fᵢ for every k ≥ 1.
pub fn saw_partials(frequencies: &[f64], max_hz: f64) -> Vec<f64> {
    let mut out = Vec::new();
    for &f in frequencies {
        let mut k = 1.0;
        while k * f < max_hz {
            out.push(k * f);
            k += 1.0;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: f64 = 48000.0;

    fn sine(hz: f64, amplitude: f64, phase: f64, n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| amplitude * (2.0 * PI * hz * i as f64 / RATE + phase).sin())
            .collect()
    }

    fn to_f32(x: &[f64]) -> Vec<f32> {
        x.iter().map(|&s| s as f32).collect()
    }

    #[test]
    fn a_full_scale_sine_reads_zero_dbfs_wherever_it_falls() {
        // On a bin, between two bins, and a quarter bin off: the lobe sum keeps it at 0.
        for hz in [3000.0, 3000.0 + 0.366, 4321.123] {
            let x = to_f32(&sine(hz, 1.0, 0.3, 1 << 16));
            let m = off_grid(&x, RATE, &[], (20.0, 10000.0));
            assert!(m.worst_dbfs.abs() < 0.1, "{hz} Hz: {m:?}");
            assert!((m.worst_hz - hz).abs() < 1.0);
        }
    }

    #[test]
    fn a_planted_tone_reads_its_level_next_to_masked_partials() {
        // Five detuned, band-limited saws (exact, from their harmonics) at -12 dBFS
        // each, plus tones planted at known levels between the partials.
        let n = 1 << 16;
        let freqs = [
            1046.5 * 0.9893,
            1046.5 * 0.9939,
            1046.5,
            1046.5 * 1.0061,
            1046.5 * 1.0104,
        ];
        let mut x = vec![0.0; n];
        for (i, &f) in freqs.iter().enumerate() {
            let mut k = 1.0;
            while k * f < RATE / 2.0 {
                let s = sine(k * f, 0.25 / k, i as f64 * 1.7 + k, n);
                x.iter_mut().zip(&s).for_each(|(a, b)| *a += b);
                k += 1.0;
            }
        }
        let partials = saw_partials(&freqs, RATE / 2.0);
        let clean = off_grid(&to_f32(&x), RATE, &partials, (20.0, 10000.0));
        // The measurement floor: the window's sidelobes sit 92 dB under each partial,
        // so next to these −12 dBFS partials the meter can't read below about −100
        // dBFS. That is still 20 dB under an −80 dBFS budget.
        assert!(clean.worst_dbfs < -95.0, "clean {clean:?}");

        // Planted at -80 and -60 dBFS, mid-way between harmonic clusters.
        for (dbfs, hz) in [(-80.0, 1600.0), (-60.0, 7800.0)] {
            let amplitude = 10f64.powf(dbfs / 20.0);
            let planted: Vec<f64> = x
                .iter()
                .zip(sine(hz, amplitude, 0.0, n))
                .map(|(a, b)| a + b)
                .collect();
            let m = off_grid(&to_f32(&planted), RATE, &partials, (20.0, 10000.0));
            assert!(
                (m.worst_dbfs - dbfs).abs() < 0.5,
                "planted {dbfs} dBFS at {hz} Hz: {m:?}"
            );
            assert!((m.worst_hz - hz).abs() < 2.0);
        }
    }

    #[test]
    fn naive_saws_alias_far_above_the_budget() {
        let n = 1 << 16;
        let f = 1046.5;
        let x: Vec<f32> = (0..n)
            .map(|i| (0.5 * (2.0 * (f * i as f64 / RATE).fract() - 1.0)) as f32)
            .collect();
        let m = off_grid(&x, RATE, &saw_partials(&[f], RATE / 2.0), (20.0, 10000.0));
        assert!(m.worst_dbfs > -50.0, "{m:?}");
    }
}
