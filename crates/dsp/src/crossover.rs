//! A three-band Linkwitz–Riley crossover (4th order, 24 dB/octave) whose bands sum to
//! an allpass: flat magnitude, so splitting and re-summing changes only phase.
//!
//! One LR4 split is a 2nd-order Butterworth applied twice. Its low and high outputs
//! are in phase everywhere and add up to a 2nd-order allpass (Linkwitz, JAES 1976):
//!
//! ```text
//!   LP4 + HP4 = (1 + s⁴)/(s² + √2·s + 1)² = (s² − √2·s + 1)/(s² + √2·s + 1) = AP2
//! ```
//!
//! For three bands the high side of the first split is split again. The low band
//! didn't go through that second split, so it gets the second split's allpass instead;
//! then every band carries the same phase and the sum is AP2(f1)·AP2(f2):
//!
//! ```text
//!  x ─┬─ LP4(f1) ─────────── AP2(f2) ─── low
//!     └─ HP4(f1) ─┬─ LP4(f2) ─────────── mid
//!                 └─ HP4(f2) ─────────── high
//! ```
//!
//! The filters are TPT state-variable filters ([`crate::svf`]). The TPT form is the
//! bilinear transform of the analog one, a substitution of s, so every identity above
//! holds for the digital filters too, to rounding. It also lets the crossover
//! frequencies move while audio runs.

use crate::svf::{Svf, SvfCoefficients};
use core::f32::consts::SQRT_2;

/// Coefficients of a 2nd-order Butterworth section at `hz` (Q = 1/√2), exactly
/// prewarped.
pub fn butterworth(hz: f32, sample_rate: f32) -> SvfCoefficients {
    let f = hz.clamp(1.0, 0.49 * sample_rate) as f64;
    SvfCoefficients {
        g: (core::f64::consts::PI * f / sample_rate as f64).tan() as f32,
        k: SQRT_2,
    }
}

/// One LR4 split: a shared first Butterworth stage, then a second low-pass on its
/// low output and a second high-pass on its high output.
#[derive(Clone, Copy, Debug, Default)]
pub struct Split {
    first: Svf,
    low: Svf,
    high: Svf,
}

impl Split {
    /// (low, high), which sum to the allpass of the same coefficients.
    #[inline]
    pub fn tick(&mut self, x: f32, c: SvfCoefficients) -> (f32, f32) {
        let a = self.first.tick(x, c);
        let low = self.low.tick(a.lp, c).lp;
        let high = self.high.tick(a.hp, c).hp;
        (low, high)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The 2nd-order allpass of an SVF: hp − k·bp + lp = x − 2k·bp.
#[inline]
pub fn allpass(svf: &mut Svf, x: f32, c: SvfCoefficients) -> f32 {
    x - 2.0 * c.k * svf.tick(x, c).bp
}

/// Three bands of one channel. Set the frequencies with [`Crossover::set`] (cheap
/// enough to call every few samples while they glide).
#[derive(Clone, Copy, Debug)]
pub struct Crossover {
    first: Split,
    second: Split,
    align: Svf,
    low: SvfCoefficients,
    high: SvfCoefficients,
}

impl Crossover {
    pub fn new(low_hz: f32, high_hz: f32, sample_rate: f32) -> Self {
        Self {
            first: Split::default(),
            second: Split::default(),
            align: Svf::default(),
            low: butterworth(low_hz, sample_rate),
            high: butterworth(high_hz, sample_rate),
        }
    }

    pub fn set(&mut self, low_hz: f32, high_hz: f32, sample_rate: f32) {
        self.low = butterworth(low_hz, sample_rate);
        self.high = butterworth(high_hz, sample_rate);
    }

    /// [low, mid, high].
    #[inline]
    pub fn tick(&mut self, x: f32) -> [f32; 3] {
        let (low, rest) = self.first.tick(x, self.low);
        let (mid, high) = self.second.tick(rest, self.high);
        [allpass(&mut self.align, low, self.high), mid, high]
    }

    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
        self.align.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 96000.0;

    /// Gain in dB of `filter` at `hz`, from the steady state of a sine.
    fn gain_db(hz: f32, mut filter: impl FnMut(f32) -> f32) -> f64 {
        let n = (RATE as usize).max((40.0 * RATE / hz) as usize);
        let w = 2.0 * core::f64::consts::PI * hz as f64 / RATE as f64;
        let (mut power_in, mut power_out) = (0.0, 0.0);
        for i in 0..2 * n {
            let x = (w * i as f64).sin() as f32;
            let y = filter(x);
            if i >= n {
                power_in += (x * x) as f64;
                power_out += (y * y) as f64;
            }
        }
        10.0 * (power_out / power_in).log10()
    }

    #[test]
    fn the_bands_sum_to_the_two_allpasses() {
        let mut crossover = Crossover::new(200.0, 3000.0, RATE);
        let (mut ap1, mut ap2) = (Svf::default(), Svf::default());
        let (c1, c2) = (butterworth(200.0, RATE), butterworth(3000.0, RATE));
        let mut state = 1u32;
        let mut worst = 0.0_f32;
        for _ in 0..96000 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (state >> 8) as f32 / (1 << 24) as f32 - 0.5;
            let sum: f32 = crossover.tick(x).iter().sum();
            let reference = allpass(&mut ap2, allpass(&mut ap1, x, c1), c2);
            worst = worst.max((sum - reference).abs());
        }
        // Rounding only: f32 carries 1.2e-7 per operation through a dozen filter states,
        // so the null sits about 115 dB below a full-scale signal.
        assert!(worst < 2e-6, "{worst}");
    }

    #[test]
    fn the_sum_is_flat_and_each_band_is_minus_6_db_at_its_crossover() {
        for hz in [20.0, 100.0, 200.0, 1000.0, 3000.0, 10000.0, 20000.0] {
            let mut c = Crossover::new(200.0, 3000.0, RATE);
            let db = gain_db(hz, |x| c.tick(x).iter().sum());
            assert!(db.abs() < 0.001, "{hz} Hz: {db} dB");
        }
        let mut c = Crossover::new(200.0, 3000.0, RATE);
        let low = gain_db(200.0, |x| c.tick(x)[0]);
        assert!((low + 6.02).abs() < 0.05, "low at 200 Hz {low}");
        let mut c = Crossover::new(200.0, 3000.0, RATE);
        let high = gain_db(3000.0, |x| c.tick(x)[2]);
        assert!((high + 6.02).abs() < 0.05, "high at 3 kHz {high}");
        // 24 dB/octave: two octaves above the low crossover the low band is ~48 dB down.
        let mut c = Crossover::new(200.0, 3000.0, RATE);
        let low = gain_db(800.0, |x| c.tick(x)[0]);
        assert!((-50.0..-46.0).contains(&low), "low at 800 Hz {low}");
    }

    #[test]
    fn gliding_frequencies_stay_finite_and_close_to_flat() {
        let mut c = Crossover::new(40.0, 1000.0, RATE);
        for i in 0..96000 {
            let t = i as f32 / 96000.0;
            c.set(40.0 + 900.0 * t, 1000.0 + 15000.0 * t, RATE);
            let x = (i as f32 * 0.05).sin();
            let y: f32 = c.tick(x).iter().sum();
            assert!(y.is_finite() && y.abs() < 1.5, "{i}: {y}");
        }
    }
}
