//! The harmonic series of a steady note: precise pitch and the power of each partial.

use crate::fft::{blackman_harris, power_spectrum};

/// One partial: frequency in Hz and power (arbitrary but consistent units).
#[derive(Clone, Copy, Debug)]
pub struct Partial {
    pub frequency: f64,
    pub power: f64,
}

/// A long, windowed spectrum of a steady stretch, plus its bin width.
pub struct Spectrum {
    pub power: Vec<f64>,
    pub hz_per_bin: f64,
}

impl Spectrum {
    /// Blackman-Harris over up to 2^16 samples (1.4 s at 48 kHz): narrow enough to
    /// resolve harmonics of the lowest notes, with sidelobes far below any alias.
    pub fn of(samples: &[f32], sample_rate: f64) -> Self {
        let mut n = 1024;
        while n * 2 <= samples.len() && n < 1 << 16 {
            n *= 2;
        }
        let samples = &samples[..n.min(samples.len())];
        let window = blackman_harris(samples.len());
        Self {
            power: power_spectrum(samples, &window, n),
            hz_per_bin: sample_rate / n as f64,
        }
    }

    /// The interpolated frequency of the loudest peak within `span` Hz of `hz`.
    pub fn peak_near(&self, hz: f64, span: f64) -> f64 {
        let p = &self.power;
        let centre = hz / self.hz_per_bin;
        let span = (span / self.hz_per_bin).max(3.0);
        let lo = ((centre - span).max(1.0)) as usize;
        let hi = ((centre + span) as usize).min(p.len() - 2).max(lo);
        let k = (lo..=hi)
            .max_by(|&a, &b| p[a].total_cmp(&p[b]))
            .unwrap_or(lo)
            .max(1);
        let ln = |i: usize| p[i].max(1e-300).ln();
        let offset = 0.5 * (ln(k - 1) - ln(k + 1)) / (ln(k - 1) - 2.0 * ln(k) + ln(k + 1));
        let offset = if offset.is_finite() {
            offset.clamp(-0.5, 0.5)
        } else {
            0.0
        };
        (k as f64 + offset) * self.hz_per_bin
    }

    /// Total power within `lobe` bins of `hz` (the window's main lobe is ±4 bins).
    pub fn power_at(&self, hz: f64, lobe: f64) -> f64 {
        let centre = hz / self.hz_per_bin;
        let lo = (centre - lobe).ceil().max(0.0) as usize;
        let hi = ((centre + lobe).floor() as usize).min(self.power.len() - 1);
        self.power[lo..=hi].iter().sum()
    }
}

/// Refines a pitch guess (within ±3 %) from a high, strong harmonic, where an error in
/// f0 is multiplied and therefore easy to see. A weak harmonic would let noise or a
/// stray peak pull the estimate, so the reference is the harmonic with the most power
/// times its number, among the first 24 below 0.2·fs.
pub fn refine_f0(spectrum: &Spectrum, guess: f64, sample_rate: f64) -> f64 {
    let mut f0 = spectrum.peak_near(guess, guess * 0.03);
    for _ in 0..2 {
        let best = (1..=24)
            .map(|k| k as f64)
            .take_while(|k| k * f0 < sample_rate * 0.2)
            .max_by(|a, b| {
                let score = |k: f64| spectrum.power_at(k * f0, 4.0) * k;
                score(*a).total_cmp(&score(*b))
            })
            .unwrap_or(1.0);
        f0 = spectrum.peak_near(best * f0, 0.3 * f0) / best;
    }
    f0
}

/// The partials k·f0 below `max_hz`, with their measured power.
pub fn partials(
    samples: &[f32],
    sample_rate: f64,
    f0_guess: f64,
    max_hz: f64,
) -> (f64, Vec<Partial>) {
    let spectrum = Spectrum::of(samples, sample_rate);
    let f0 = refine_f0(&spectrum, f0_guess, sample_rate);
    let list = (1..)
        .map(|k| k as f64 * f0)
        .take_while(|&hz| hz < max_hz)
        .map(|hz| Partial {
            frequency: hz,
            power: spectrum.power_at(hz, 4.0),
        })
        .collect();
    (f0, list)
}
