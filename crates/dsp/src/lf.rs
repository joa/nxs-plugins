//! The Liljencrants–Fant (LF) model of the glottal pulse, controlled by Rd.
//!
//! The LF model describes the *derivative* of glottal airflow over one period, which is
//! what excites the vocal tract once lip radiation (+6 dB/octave) is folded in. With the
//! period normalised to 1:
//!
//! ```text
//!  E(t)
//!   │      ╭──╮                     open phase: E(t) = E0·e^{αt}·sin(πt/tp)
//!   │    ╭─╯  ╰╮                    0 ≤ t ≤ te
//!  0┼───╯──────╰╮──────────────╮──
//!   │           │          ╭───╯   return phase: E(t) = −Ee/(ε·ta)·(e^{−ε(t−te)} − e^{−ε(1−te)})
//!   │           │     ╭────╯       te < t ≤ 1
//!  −Ee          ╰─────╯
//!   0      tp   te   te+ta        1
//! ```
//!
//! `tp` is the peak of the flow, `te` the moment of strongest excitation (the glottis
//! snapping shut), `ta` how abruptly it shuts. Fant (1995) showed that one number, the
//! shape parameter Rd, predicts all three for natural voices: low Rd (≈ 0.3) is a
//! pressed, tense voice with a fast closure and strong high harmonics; high Rd (≈ 2.7)
//! is breathy, with a gentle closure and a steep spectral tilt.
//!
//! References: Fant, Liljencrants & Lin (1985), "A four-parameter model of glottal
//! flow", STL-QPSR 26(4); Fant (1995), "The LF-model revisited. Transformations and
//! frequency domain analysis", STL-QPSR 36(2-3), eqs. for Ra, Rk, Rg in terms of Rd.

use core::f64::consts::PI;

/// The softest and the most pressed voice the Rd predictions cover (Fant 1995).
pub const RD_MIN: f64 = 0.3;
pub const RD_MAX: f64 = 2.7;

/// The timing of one LF pulse, as fractions of the period.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LfShape {
    /// Peak of the glottal flow.
    pub tp: f64,
    /// Strongest negative excitation (main closure).
    pub te: f64,
    /// Return-phase time constant: how long the closure takes to complete.
    pub ta: f64,
}

impl LfShape {
    /// Fant's (1995) prediction of the LF timing from Rd:
    ///
    /// ```text
    /// Ra = (−1 + 4.8·Rd) / 100
    /// Rk = (22.4 + 11.8·Rd) / 100
    /// Rg = (Rk/4)·(0.5 + 1.2·Rk) / (0.11·Rd − Ra·(0.5 + 1.2·Rk))
    /// tp = 1/(2·Rg),  te = tp·(1 + Rk),  ta = Ra
    /// ```
    pub fn from_rd(rd: f64) -> Self {
        let rd = rd.clamp(RD_MIN, RD_MAX);
        let ra = (-1.0 + 4.8 * rd) / 100.0;
        let rk = (22.4 + 11.8 * rd) / 100.0;
        let rg = (rk / 4.0) * (0.5 + 1.2 * rk) / (0.11 * rd - ra * (0.5 + 1.2 * rk));
        let tp = 1.0 / (2.0 * rg);
        let te = tp * (1.0 + rk);
        Self { tp, te, ta: ra }
    }
}

/// One LF pulse with its constants solved, ready to sample. `Ee` (the excitation
/// strength) is 1.
#[derive(Clone, Copy, Debug)]
pub struct LfPulse {
    pub shape: LfShape,
    /// Growth rate of the open phase.
    pub alpha: f64,
    /// Return-phase decay rate.
    pub epsilon: f64,
    e0: f64,
}

impl LfPulse {
    pub fn new(shape: LfShape) -> Self {
        let LfShape { tp, te, ta } = shape;
        let wg = PI / tp;
        let closed = 1.0 - te;

        // ε from ε·ta = 1 − e^{−ε(1−te)} (Newton, starting from the ta ≪ 1 solution).
        let mut epsilon = 1.0 / ta;
        for _ in 0..50 {
            let f = epsilon * ta - 1.0 + (-epsilon * closed).exp();
            let df = ta - closed * (-epsilon * closed).exp();
            let step = f / df;
            epsilon -= step;
            if step.abs() < 1e-12 * epsilon {
                break;
            }
        }

        // The return phase's share of the flow (with Ee = 1); the open phase must
        // balance it so the flow ends where it started (no net flow per period).
        let e_closed = (-epsilon * closed).exp();
        let return_area =
            -(1.0 / (epsilon * ta)) * ((1.0 - e_closed) / epsilon - closed * e_closed);
        let open_area = |alpha: f64| {
            // E0 makes E(te) = −1.
            let e0 = -1.0 / ((alpha * te).exp() * (wg * te).sin());
            e0 * ((alpha * te).exp() * (alpha * (wg * te).sin() - wg * (wg * te).cos()) + wg)
                / (alpha * alpha + wg * wg)
        };

        // α by bisection: the net flow changes sign exactly once over this range.
        let (mut lo, mut hi) = (-200.0, 200.0);
        let net = |alpha: f64| open_area(alpha) + return_area;
        let rising = net(hi) > net(lo);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if (net(mid) > 0.0) == rising {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let alpha = 0.5 * (lo + hi);
        let e0 = -1.0 / ((alpha * te).exp() * (wg * te).sin());
        Self {
            shape,
            alpha,
            epsilon,
            e0,
        }
    }

    /// The flow derivative at phase `t` in 0..1.
    pub fn at(&self, t: f64) -> f64 {
        let LfShape { tp, te, ta } = self.shape;
        if t <= te {
            self.e0 * (self.alpha * t).exp() * (PI * t / tp).sin()
        } else {
            -(1.0 / (self.epsilon * ta))
                * ((-self.epsilon * (t - te)).exp() - (-self.epsilon * (1.0 - te)).exp())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_voice_timing_is_plausible() {
        // Rd = 1 is a typical modal voice: open quotient ≈ 0.6, closure fast.
        let s = LfShape::from_rd(1.0);
        assert!((0.3..0.5).contains(&s.tp), "{s:?}");
        assert!((0.45..0.7).contains(&s.te), "{s:?}");
        assert!((0.01..0.06).contains(&s.ta), "{s:?}");
    }

    #[test]
    fn pulse_is_continuous_and_has_no_net_flow() {
        for rd in [0.3, 0.6, 1.0, 1.7, 2.7] {
            let p = LfPulse::new(LfShape::from_rd(rd));
            let te = p.shape.te;
            assert!((p.at(te) + 1.0).abs() < 1e-9, "E(te) = −Ee");
            assert!((p.at(te + 1e-12) + 1.0).abs() < 1e-6, "continuous at te");
            assert!(p.at(1.0).abs() < 1e-9, "returns to zero");
            let n = 100_000;
            let flow: f64 = (0..n)
                .map(|i| p.at((i as f64 + 0.5) / n as f64))
                .sum::<f64>()
                / n as f64;
            assert!(flow.abs() < 1e-4, "Rd {rd}: net flow {flow}");
        }
    }

    #[test]
    fn higher_rd_is_softer_in_the_treble() {
        // The share of energy above the 10th harmonic falls as Rd rises.
        let treble = |rd: f64| {
            let p = LfPulse::new(LfShape::from_rd(rd));
            let n = 4096;
            let mut re: Vec<f64> = (0..n).map(|i| p.at(i as f64 / n as f64)).collect();
            let mut im = vec![0.0; n];
            crate::fft::fft(&mut re, &mut im);
            let power = |k: usize| re[k] * re[k] + im[k] * im[k];
            (10..200).map(power).sum::<f64>() / (1..10).map(power).sum::<f64>()
        };
        assert!(treble(0.5) > treble(1.0) && treble(1.0) > treble(2.5));
    }
}
