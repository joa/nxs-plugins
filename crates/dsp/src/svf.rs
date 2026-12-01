//! The state-variable filter in its "topology-preserving transform" form (Zavalishin,
//! *The Art of VA Filter Design*, 2012; Simper, "Linear trapezoidal integrated SVF").
//!
//! Why this one: its coefficients can change on every sample without blowing up. A
//! direct-form biquad whose coefficients move can leave its stable region in between
//! two stable settings, or pick up a jolt of energy from its stored state; the TPT SVF
//! keeps its state as integrator outputs, which mean the same thing whatever the
//! cutoff, and it is stable for every g > 0, k > 0. That is what lets formants glide.
//!
//! ```text
//!            ┌────────────── k ◄──────────┐
//!  x ─(+)─►[hp]─► ∫ ─►[bp]─┬─► ∫ ─►[lp]──┤
//!      ▲−                  │             │
//!      └───────────────────┴─────────────┘
//! ```
//!
//! One filter gives three responses at once, and any mix of them:
//! - `lp`: ω²/(s² + kωs + ω²), a resonance with unity gain at DC. This is the
//!   vocal-tract formant of a cascade synthesiser (Klatt's resonator).
//! - `bp`: kωs/(…) with unity gain at the centre (as returned by [`Svf::band`]).
//! - a pole–zero pair (`hp + (kz·ωz/ω)·bp + (ωz/ω)²·lp`): the nasal zero.

use core::f32::consts::PI;

/// Coefficients for one setting: centre frequency and damping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvfCoefficients {
    /// tan(π·f/fs): the prewarped integrator gain.
    pub g: f32,
    /// Damping, 1/Q = bandwidth / frequency.
    pub k: f32,
}

impl SvfCoefficients {
    /// A resonance at `hz` with a −3 dB bandwidth of `bandwidth` Hz.
    ///
    /// `fast_tan` keeps this cheap enough to call often; it is exact to 0.1 % up to
    /// 0.45·fs, well past any formant.
    pub fn resonance(hz: f32, bandwidth: f32, sample_rate: f32) -> Self {
        let f = hz.clamp(10.0, 0.45 * sample_rate);
        Self {
            g: fast_tan(PI * f / sample_rate),
            k: (bandwidth / f).clamp(0.002, 4.0),
        }
    }
}

/// The two integrator states.
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    ic1: f32,
    ic2: f32,
}

/// All three outputs of one step.
#[derive(Clone, Copy, Debug)]
pub struct SvfOut {
    pub lp: f32,
    pub bp: f32,
    pub hp: f32,
}

impl Svf {
    /// One sample with the given coefficients (which may differ every call).
    #[inline]
    pub fn tick(&mut self, x: f32, c: SvfCoefficients) -> SvfOut {
        let a1 = 1.0 / (1.0 + c.g * (c.g + c.k));
        let a2 = c.g * a1;
        let a3 = c.g * a2;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        // A decaying tail would otherwise end up on denormals, which wasm runs many
        // times slower, and stay there (the states cycle, they don't reach zero).
        self.flush();
        SvfOut {
            lp: v2,
            bp: v1,
            hp: x - c.k * v1 - v2,
        }
    }

    /// A formant: the low-pass resonance, unity gain at DC.
    #[inline]
    pub fn resonate(&mut self, x: f32, c: SvfCoefficients) -> f32 {
        self.tick(x, c).lp
    }

    /// A band-pass with unity gain at its centre.
    #[inline]
    pub fn band(&mut self, x: f32, c: SvfCoefficients) -> f32 {
        c.k * self.tick(x, c).bp
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// How much is still ringing: the larger of the two states. With no input, the
    /// output stays about this small, so a voice can end once it is inaudible.
    pub fn ringing(&self) -> f32 {
        self.ic1.abs().max(self.ic2.abs())
    }

    /// True once the stored energy is inaudible (below −120 dB).
    pub fn is_quiet(&self) -> bool {
        self.ic1.abs() < 1e-6 && self.ic2.abs() < 1e-6
    }

    /// Flushes tiny states to zero, so a decaying filter never runs on denormals.
    #[inline]
    pub fn flush(&mut self) {
        if self.ic1.abs() < 1e-20 {
            self.ic1 = 0.0;
        }
        if self.ic2.abs() < 1e-20 {
            self.ic2 = 0.0;
        }
    }
}

/// tan(x) for 0 ≤ x < π/2 as the [7/6] Padé approximant (Lambert's continued fraction
/// cut after four terms). Relative error below 1e-3 for x ≤ 0.45·π.
#[inline]
pub fn fast_tan(x: f32) -> f32 {
    let x2 = x * x;
    let num = x * (135135.0 + x2 * (-17325.0 + x2 * (378.0 - x2)));
    let den = 135135.0 + x2 * (-62370.0 + x2 * (3150.0 - 28.0 * x2));
    num / den
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_tan_is_accurate() {
        for i in 1..100 {
            let x = i as f32 / 100.0 * 0.45 * PI;
            let error = (fast_tan(x) / x.tan() - 1.0).abs();
            assert!(error < 1e-3, "x {x}: {error}");
        }
    }

    /// Steady-state gain of the low-pass output at `hz`.
    fn gain_at(c: SvfCoefficients, hz: f32, rate: f32) -> f32 {
        let mut f = Svf::default();
        let n = rate as usize;
        let mut peak = 0.0_f32;
        for i in 0..n {
            let x = (2.0 * PI * hz * i as f32 / rate).sin();
            let y = f.resonate(x, c);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn resonance_peaks_at_its_frequency_with_its_bandwidth() {
        let rate = 48000.0;
        let c = SvfCoefficients::resonance(1000.0, 100.0, rate);
        let centre = gain_at(c, 1000.0, rate);
        // Q = 10: the peak is about 10× the DC gain, and −3 dB 50 Hz either side.
        assert!((centre - 10.0).abs() < 0.3, "centre {centre}");
        let edge = gain_at(c, 1050.0, rate) / centre;
        assert!((edge - 0.707).abs() < 0.05, "edge {edge}");
        assert!((gain_at(c, 20.0, rate) - 1.0).abs() < 0.01, "unity at DC");
    }

    #[test]
    fn stays_bounded_when_the_cutoff_jumps_every_sample() {
        let rate = 48000.0;
        let mut f = Svf::default();
        let mut seed = 9_u32;
        let mut peak = 0.0_f32;
        for i in 0..200_000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let hz = 50.0 + (seed >> 8) as f32 / (1 << 24) as f32 * 20000.0;
            let c = SvfCoefficients::resonance(hz, 0.02 * hz, rate);
            let x = if i % 200 == 0 { 1.0 } else { 0.0 };
            let y = f.resonate(x, c);
            assert!(y.is_finite());
            peak = peak.max(y.abs());
        }
        assert!(peak < 100.0, "peak {peak}");
    }
}
