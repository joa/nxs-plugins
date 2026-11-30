//! A 4-pole (24 dB/octave) resonant low-pass with the response of a transistor or OTA
//! ladder (Moog, Roland IR3109), built from two TPT state-variable filters.
//!
//! The linear ladder is four identical one-pole stages inside a feedback loop of gain k
//! (Stilson & Smith, "Analyzing the Moog VCF with considerations for digital
//! implementation", ICMC 1996):
//!
//! ```text
//!   H(s) = 1 / ((1 + s/ω)⁴ + k)        k = 0 … 4 (self-oscillation at 4)
//! ```
//!
//! Its four poles solve (1 + s/ω)⁴ = −k, so with c = k^¼ they sit at
//! s/ω = −1 + c·e^(±jπ/4) and −1 + c·e^(±j3π/4): two conjugate pairs. Each pair is one
//! two-pole section, which a TPT SVF ([`crate::svf`]) implements exactly, prewarped at
//! its own frequency:
//!
//! ```text
//!   pair A (resonant):  ω_A = ω·√(1 − √2·c + c²)   damping 2·(1 − c/√2)·ω/ω_A
//!   pair B (damped):    ω_B = ω·√(1 + √2·c + c²)   damping 2·(1 + c/√2)·ω/ω_B
//!   ω_A²·ω_B² = ω⁴·(1 + k),  so H = SVF_A · SVF_B / (1 + k)
//! ```
//!
//! The 1/(1 + k) is the ladder's well-known loss of bass as resonance rises. Unlike a
//! single-sample-delay ladder, this one keeps its tuning and resonance at any cutoff
//! and stays stable when the cutoff moves every sample. It is linear, so it can't
//! self-oscillate the way the hardware does; resonance is capped just below k = 4.

use crate::svf::{Svf, SvfCoefficients, fast_tan};
use core::f32::consts::{PI, SQRT_2};

/// The largest feedback used: resonance peaks at about +26 dB here.
pub const MAX_FEEDBACK: f32 = 3.92;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderCoefficients {
    pub a: SvfCoefficients,
    pub b: SvfCoefficients,
    /// 1/(1 + k).
    pub gain: f32,
}

impl LadderCoefficients {
    /// `cutoff` in Hz, `feedback` k in 0..[`MAX_FEEDBACK`].
    pub fn new(cutoff: f32, feedback: f32, sample_rate: f32) -> Self {
        let k = feedback.clamp(0.0, MAX_FEEDBACK);
        let c = k.sqrt().sqrt();
        let wa = (1.0 - SQRT_2 * c + c * c).sqrt();
        let wb = (1.0 + SQRT_2 * c + c * c).sqrt();
        let section = |w: f32, damping: f32| {
            let f = (cutoff * w).clamp(10.0, 0.45 * sample_rate);
            SvfCoefficients {
                g: fast_tan(PI * f / sample_rate),
                k: damping.max(0.002),
            }
        };
        Self {
            a: section(wa, 2.0 * (1.0 - c / SQRT_2) / wa),
            b: section(wb, 2.0 * (1.0 + c / SQRT_2) / wb),
            gain: 1.0 / (1.0 + k),
        }
    }

    /// Straight-line interpolation between two settings, for gliding across a block.
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            a: SvfCoefficients {
                g: mix(self.a.g, to.a.g),
                k: mix(self.a.k, to.a.k),
            },
            b: SvfCoefficients {
                g: mix(self.b.g, to.b.g),
                k: mix(self.b.k, to.b.k),
            },
            gain: mix(self.gain, to.gain),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Ladder {
    a: Svf,
    b: Svf,
}

impl Ladder {
    #[inline]
    pub fn tick(&mut self, x: f32, c: &LadderCoefficients) -> f32 {
        let y = self.a.resonate(x, c.a);
        self.b.resonate(y, c.b) * c.gain
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Flushes tiny states to zero, so a decaying filter never runs on denormals.
    pub fn flush(&mut self) {
        self.a.flush();
        self.b.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steady-state gain at `hz` for a sine through the filter.
    fn gain_at(c: &LadderCoefficients, hz: f32, rate: f32) -> f32 {
        let mut f = Ladder::default();
        let n = rate as usize;
        let mut peak = 0.0_f32;
        for i in 0..n {
            // Phase in f64: an f32 phase this large would add its own noise floor.
            let phase = 2.0 * std::f64::consts::PI * hz as f64 * i as f64 / rate as f64;
            let y = f.tick(phase.sin() as f32, c);
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    /// The analog ladder's |H(jω)| = 1/|(1 + jΩ)⁴ + k| at Ω = f/fc.
    fn analog(ratio: f32, k: f32) -> f32 {
        // (1 + jΩ)⁴ by repeated complex multiplication.
        let (mut re, mut im) = (1.0_f32, 0.0_f32);
        for _ in 0..4 {
            (re, im) = (re - im * ratio, im + re * ratio);
        }
        1.0 / ((re + k) * (re + k) + im * im).sqrt()
    }

    #[test]
    fn matches_the_analog_ladder_well_below_nyquist() {
        let rate = 96000.0;
        for k in [0.0, 1.0, 2.5, 3.5] {
            let c = LadderCoefficients::new(1000.0, k, rate);
            for hz in [100.0, 500.0, 1000.0, 2000.0, 4000.0] {
                let measured = 20.0 * gain_at(&c, hz, rate).log10();
                let expected = 20.0 * analog(hz / 1000.0, k).log10();
                assert!(
                    (measured - expected).abs() < 0.3,
                    "k {k} at {hz} Hz: {measured:.2} vs {expected:.2} dB"
                );
            }
        }
    }

    #[test]
    fn falls_24_db_per_octave_and_loses_bass_with_resonance() {
        let rate = 96000.0;
        let c = LadderCoefficients::new(500.0, 0.0, rate);
        let octave = 20.0 * (gain_at(&c, 8000.0, rate) / gain_at(&c, 4000.0, rate)).log10();
        assert!((octave + 24.0).abs() < 1.0, "slope {octave:.1} dB/octave");
        let resonant = LadderCoefficients::new(500.0, 3.0, rate);
        assert!(
            (gain_at(&resonant, 20.0, rate) - 0.25).abs() < 0.01,
            "DC gain 1/(1 + k)"
        );
    }

    #[test]
    fn stays_bounded_when_the_cutoff_jumps_every_sample() {
        let rate = 96000.0;
        let mut f = Ladder::default();
        let mut seed = 5_u32;
        for i in 0..200_000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let hz = 20.0 + (seed >> 8) as f32 / (1 << 24) as f32 * 30000.0;
            let c = LadderCoefficients::new(hz, MAX_FEEDBACK, rate);
            let y = f.tick(if i % 300 == 0 { 1.0 } else { 0.0 }, &c);
            assert!(y.is_finite() && y.abs() < 100.0, "{y} at {i}");
        }
    }
}
