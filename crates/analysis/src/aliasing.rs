//! Aliasing: energy that is not on the harmonic series of the note.
//!
//! A steady, periodic voice only has energy at k·f0. A source that isn't band-limited
//! also produces harmonics above Nyquist, which fold back to `sample_rate − k·f0`, in
//! between the real harmonics. With noise, jitter and vibrato off, everything between
//! the harmonics is aliasing (or a bug).
//!
//! ```text
//!  dB │ ▌     ▌     ▌     ▌      harmonics (k·f0)
//!     │ ▌  ▖  ▌ ▖   ▌  ▖  ▌      ▖ = folded-back partials: what we measure
//!     └──────────────────────── Hz
//! ```

use crate::harmonics::{Spectrum, refine_f0};
use crate::power_db;

#[derive(Clone, Copy, Debug)]
pub struct Aliasing {
    /// The refined fundamental, Hz.
    pub f0: f64,
    /// Power between the harmonics relative to power on them, dB (20 Hz..20 kHz).
    pub total_db: f64,
    /// The strongest component between the harmonics relative to the strongest
    /// harmonic, dB. This is what an ear notices first.
    pub worst_db: f64,
    /// Power exactly where folded-back partials land (|k·f0| reflected about Nyquist,
    /// for the partials above it) relative to the harmonic power, dB. Unlike
    /// `total_db` this ignores noise, so it measures aliasing alone.
    pub folded_db: f64,
    /// The loudest single folded-back partial relative to the loudest harmonic, dB.
    pub folded_worst_db: f64,
}

/// Measures aliasing on a steady stretch of a periodic signal near pitch `f0`.
pub fn aliasing(samples: &[f32], sample_rate: f64, f0: f64) -> Aliasing {
    let spectrum = Spectrum::of(samples, sample_rate);
    let f0 = refine_f0(&spectrum, f0, sample_rate);
    let hz_per_bin = spectrum.hz_per_bin;

    // Bins within the window's main lobe (±4 bins) of a harmonic, plus a margin for the
    // remaining f0 error, which grows with the harmonic number.
    let lobe = 6.0;
    let on_harmonic = |bin: usize| {
        let hz = bin as f64 * hz_per_bin;
        let k = (hz / f0).round();
        k >= 1.0 && ((hz - k * f0) / hz_per_bin).abs() <= lobe
    };

    let low = (20.0 / hz_per_bin).ceil() as usize;
    let high = ((20000.0_f64).min(sample_rate * 0.49) / hz_per_bin) as usize;
    let (mut harmonic, mut between) = (0.0, 0.0);
    let (mut loudest_harmonic, mut loudest_between) = (0.0_f64, 0.0_f64);
    for (bin, &p) in spectrum.power.iter().enumerate().take(high + 1).skip(low) {
        if on_harmonic(bin) {
            harmonic += p;
            loudest_harmonic = loudest_harmonic.max(p);
        } else {
            between += p;
            loudest_between = loudest_between.max(p);
        }
    }
    // Images of the partials above Nyquist, up to 8× the sample rate. Each image is
    // counted once, and images that land on a real harmonic can't be told apart from it.
    let nyquist = sample_rate / 2.0;
    let top = 20000.0_f64.min(sample_rate * 0.49);
    let mut images: Vec<f64> = Vec::new();
    let mut k = (nyquist / f0).floor() + 1.0;
    while k * f0 < 8.0 * sample_rate {
        let image = ((k * f0 + nyquist).rem_euclid(sample_rate) - nyquist).abs();
        let distance = (image / f0 - (image / f0).round()).abs() * f0 / hz_per_bin;
        let seen = images
            .iter()
            .any(|&i| ((i - image) / hz_per_bin).abs() < 8.0);
        if image > 20.0 && image < top && distance > 2.0 * lobe && !seen {
            images.push(image);
        }
        k += 1.0;
    }
    let folded: f64 = images.iter().map(|&hz| spectrum.power_at(hz, 4.0)).sum();
    let folded_worst = images
        .iter()
        .map(|&hz| spectrum.power_at(hz, 4.0))
        .fold(0.0, f64::max);
    let loudest_partial = (1..)
        .map(|k| k as f64 * f0)
        .take_while(|&hz| hz < top)
        .map(|hz| spectrum.power_at(hz, 4.0))
        .fold(0.0, f64::max);
    Aliasing {
        f0,
        total_db: power_db(between / harmonic.max(1e-30)),
        worst_db: power_db(loudest_between / loudest_harmonic.max(1e-30)),
        folded_db: power_db(folded / harmonic.max(1e-30)),
        folded_worst_db: power_db(folded_worst / loudest_partial.max(1e-30)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::sawtooth;

    #[test]
    fn a_band_limited_saw_has_no_aliasing_and_a_naive_one_does() {
        let f0 = 1046.5; // C6
        let clean = aliasing(&sawtooth(f0, 48000.0, 1.5, true), 48000.0, f0);
        let naive = aliasing(&sawtooth(f0, 48000.0, 1.5, false), 48000.0, f0);
        assert!(
            clean.total_db < -90.0 && clean.folded_db < -90.0,
            "clean {clean:?}"
        );
        assert!(
            naive.total_db > -40.0 && naive.folded_db > -40.0,
            "naive {naive:?}"
        );
        assert!((clean.f0 - f0).abs() < 0.01);
    }
}
