//! Second-order EQ filters whose magnitude matches their analog prototype.
//!
//! The usual digital EQ (the bilinear transform, as in the RBJ cookbook) squeezes
//! the whole analog frequency axis into 0..Nyquist. Near Nyquist this "cramps" the
//! response: a bell at 12 kHz comes out narrower and lopsided at 48 kHz, and a high
//! shelf never reaches its gain. A mastering EQ that matches spectra needs its
//! filters to do what the curve says.
//!
//! Vicanek's matched design ("Matched Second Order Digital Filters", 2016) keeps the
//! analog poles exactly (impulse invariance for the denominator) and chooses the
//! numerator so the magnitude is exact at three frequencies: DC, Nyquist and the
//! filter's own frequency. In between, the error stays a small fraction of a dB.
//!
//! ```text
//!   poles:  a1 = −2·e^(−ζω)·cos(ω·√(1−ζ²))      a2 = e^(−2ζω)      ζ = 1/(2Q)
//!   |H|² at DC, Nyquist and ω0  →  B0, B1, B2  →  b0, b1, b2
//! ```
//!
//! Analog prototypes are the RBJ cookbook's (s normalised to the filter frequency):
//!
//! ```text
//!   bell        (s² + s·A/Q + 1) / (s² + s/(A·Q) + 1)            A = 10^(dB/40)
//!   low shelf   A·(s² + s·√A/Q + A) / (A·s² + s·√A/Q + 1)
//!   high shelf  A·(A·s² + s·√A/Q + 1) / (s² + s·√A/Q + A)
//! ```

use std::f64::consts::PI;

/// A filter shape and its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Bell {
        hz: f64,
        q: f64,
        db: f64,
    },
    LowShelf {
        hz: f64,
        q: f64,
        db: f64,
    },
    HighShelf {
        hz: f64,
        q: f64,
        db: f64,
    },
    /// Butterworth-style high-pass of the given Q (0.7071 is Butterworth).
    HighPass {
        hz: f64,
        q: f64,
    },
}

/// Analog transfer function (n2·s² + n1·s + n0) / (d2·s² + d1·s + d0), s in units
/// of the filter frequency.
#[derive(Clone, Copy, Debug)]
struct Analog {
    n: [f64; 3],
    d: [f64; 3],
}

impl Analog {
    fn of(shape: Shape) -> (Self, f64) {
        match shape {
            Shape::Bell { hz, q, db } => {
                let a = 10f64.powf(db / 40.0);
                (
                    Analog {
                        n: [1.0, a / q, 1.0],
                        d: [1.0, 1.0 / (a * q), 1.0],
                    },
                    hz,
                )
            }
            Shape::LowShelf { hz, q, db } => {
                let a = 10f64.powf(db / 40.0);
                let r = a.sqrt() / q;
                (
                    Analog {
                        n: [a, a * r, a * a],
                        d: [a, r, 1.0],
                    },
                    hz,
                )
            }
            Shape::HighShelf { hz, q, db } => {
                let a = 10f64.powf(db / 40.0);
                let r = a.sqrt() / q;
                (
                    Analog {
                        n: [a * a, a * r, a],
                        d: [1.0, r, a],
                    },
                    hz,
                )
            }
            Shape::HighPass { hz, q } => (
                Analog {
                    n: [1.0, 0.0, 0.0],
                    d: [1.0, 1.0 / q, 1.0],
                },
                hz,
            ),
        }
    }

    /// |H(jΩ)|², Ω in units of the filter frequency.
    fn power(&self, omega: f64) -> f64 {
        let w2 = omega * omega;
        let (nr, ni) = (self.n[2] - self.n[0] * w2, self.n[1] * omega);
        let (dr, di) = (self.d[2] - self.d[0] * w2, self.d[1] * omega);
        (nr * nr + ni * ni) / (dr * dr + di * di)
    }
}

/// Normalised biquad coefficients: y = b0·x + b1·x₋₁ + b2·x₋₂ − a1·y₋₁ − a2·y₋₂.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    pub b: [f32; 3],
    pub a: [f32; 2],
}

impl Coefficients {
    pub const IDENTITY: Self = Self {
        b: [1.0, 0.0, 0.0],
        a: [0.0, 0.0],
    };

    /// Vicanek's matched design for `shape` at `sample_rate`.
    ///
    /// Cuts are built as the inverse of the matching boost. The cookbook's bells and
    /// shelves are exact reciprocals (−g dB is 1/(+g dB)), and the boost's damped
    /// zeros match better than the cut's heavily damped poles would: a 6 kHz, −6 dB,
    /// Q 0.5 bell drops from 0.52 dB of error to the boost's 0.35.
    pub fn matched(shape: Shape, sample_rate: f64) -> Self {
        let boost = match shape {
            Shape::Bell { hz, q, db } if db < 0.0 => Some(Shape::Bell { hz, q, db: -db }),
            Shape::LowShelf { hz, q, db } if db < 0.0 => Some(Shape::LowShelf { hz, q, db: -db }),
            Shape::HighShelf { hz, q, db } if db < 0.0 => Some(Shape::HighShelf { hz, q, db: -db }),
            _ => None,
        };
        if let Some(boost) = boost {
            return Self::matched_direct(boost, sample_rate).inverse();
        }
        Self::matched_direct(shape, sample_rate)
    }

    /// 1/H: zeros become poles. Only valid for minimum-phase filters, which the
    /// matched boosts are (their zeros come from a stable analog numerator).
    fn inverse(&self) -> Self {
        let b0 = self.b[0];
        Self {
            b: [1.0 / b0, self.a[0] / b0, self.a[1] / b0],
            a: [self.b[1] / b0, self.b[2] / b0],
        }
    }

    fn matched_direct(shape: Shape, sample_rate: f64) -> Self {
        let (analog, hz) = Analog::of(shape);
        // Keep the filter frequency inside the band; the prototype is still matched
        // at DC and Nyquist.
        let hz = hz.clamp(1.0, 0.49 * sample_rate);
        let w0 = 2.0 * PI * hz / sample_rate;

        // Poles of the analog denominator, mapped exactly (z = e^(sT)).
        let natural = (analog.d[2] / analog.d[0]).sqrt(); // in units of hz
        let zeta = analog.d[1] / (2.0 * (analog.d[0] * analog.d[2]).sqrt());
        let wp = w0 * natural;
        let decay = (-zeta * wp).exp();
        let a1 = if zeta <= 1.0 {
            -2.0 * decay * (wp * (1.0 - zeta * zeta).sqrt()).cos()
        } else {
            -2.0 * decay * (wp * (zeta * zeta - 1.0).sqrt()).cosh()
        };
        let a2 = decay * decay;

        // |A(e^jw)|² = A0·φ0 + A1·φ1 + A2·φ2 with φ0 = cos²(w/2), φ1 = sin²(w/2),
        // φ2 = 4·φ0·φ1; the same form holds for the numerator with B0..B2.
        let big_a = [(1.0 + a1 + a2).powi(2), (1.0 - a1 + a2).powi(2), -4.0 * a2];
        let phi = |w: f64| {
            let s = (w / 2.0).sin().powi(2);
            [1.0 - s, s, 4.0 * (1.0 - s) * s]
        };
        let dot = |x: [f64; 3], p: [f64; 3]| x[0] * p[0] + x[1] * p[1] + x[2] * p[2];

        let nyquist = sample_rate / 2.0 / hz;
        let b0_sq = big_a[0] * analog.power(0.0);
        let b1_sq = big_a[1] * analog.power(nyquist);
        let p = phi(w0);
        let b2_big = (analog.power(1.0) * dot(big_a, p) - b0_sq * p[0] - b1_sq * p[1]) / p[2];

        // Back from B0, B1, B2 to b0, b1, b2 (Vicanek eqs. 37–40).
        let (r0, r1) = (b0_sq.max(0.0).sqrt(), b1_sq.max(0.0).sqrt());
        let w = 0.5 * (r0 + r1);
        let b0 = 0.5 * (w + (w * w + b2_big).max(0.0).sqrt());
        let b2 = if b0 > 0.0 { -b2_big / (4.0 * b0) } else { 0.0 };
        let b1 = 0.5 * (r0 - r1);
        Self {
            b: [b0 as f32, b1 as f32, b2 as f32],
            a: [a1 as f32, a2 as f32],
        }
    }

    /// Magnitude in dB at `hz`.
    pub fn response_db(&self, hz: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * PI * hz / sample_rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let b = self.b.map(f64::from);
        let a = self.a.map(f64::from);
        let (br, bi) = (b[0] + b[1] * c1 + b[2] * c2, -b[1] * s1 - b[2] * s2);
        let (ar, ai) = (1.0 + a[0] * c1 + a[1] * c2, -a[0] * s1 - a[1] * s2);
        10.0 * ((br * br + bi * bi) / (ar * ar + ai * ai))
            .max(1e-30)
            .log10()
    }
}

/// The analog prototype's magnitude in dB at `hz`: what the EQ is meant to do.
pub fn analog_response_db(shape: Shape, hz: f64) -> f64 {
    let (analog, f0) = Analog::of(shape);
    10.0 * analog.power(hz / f0).max(1e-30).log10()
}

/// One biquad (transposed direct form II) with its state.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub coefficients: Coefficients,
    s: [f32; 2],
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            coefficients: Coefficients::IDENTITY,
            s: [0.0; 2],
        }
    }
}

impl Biquad {
    pub fn new(coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            s: [0.0; 2],
        }
    }

    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let Coefficients { b, a } = self.coefficients;
        let y = b[0] * x + self.s[0];
        self.s[0] = b[1] * x - a[0] * y + self.s[1];
        self.s[1] = b[2] * x - a[1] * y;
        // Snap a silent tail to zero before it reaches the slow denormal range.
        for s in &mut self.s {
            if s.abs() < 1e-20 {
                *s = 0.0;
            }
        }
        y
    }

    pub fn reset(&mut self) {
        self.s = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48000.0;

    /// Largest |digital − analog| in dB from 20 Hz to `top` Hz.
    fn worst_error(shape: Shape, top: f64) -> f64 {
        let c = Coefficients::matched(shape, RATE);
        let mut worst: f64 = 0.0;
        for i in 0..=400 {
            let hz = 20.0 * (top / 20.0_f64).powf(i as f64 / 400.0);
            worst = worst.max((c.response_db(hz, RATE) - analog_response_db(shape, hz)).abs());
        }
        worst
    }

    /// The RBJ cookbook bell by the bilinear transform, for comparison.
    fn bilinear_bell(hz: f64, q: f64, db: f64) -> Coefficients {
        let a = 10f64.powf(db / 40.0);
        let w0 = 2.0 * PI * hz / RATE;
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Coefficients {
            b: [
                ((1.0 + alpha * a) / a0) as f32,
                (-2.0 * w0.cos() / a0) as f32,
                ((1.0 - alpha * a) / a0) as f32,
            ],
            a: [
                (-2.0 * w0.cos() / a0) as f32,
                ((1.0 - alpha / a) / a0) as f32,
            ],
        }
    }

    #[test]
    fn bells_match_the_analog_prototype_in_the_band_the_eq_uses() {
        // Measured worst case over this grid: 0.35 dB (6 kHz, ±6 dB, Q 0.5). The
        // three-point match is exact at DC, f0 and Nyquist; wide bells drift most in
        // between. The EQ fits against these digital responses, not the analog
        // ones, so this error never reaches the correction itself.
        for hz in [60.0, 400.0, 1000.0, 3000.0, 6000.0] {
            for db in [-6.0, -1.0, 1.0, 6.0] {
                for q in [0.5, 0.9, 2.0] {
                    let e = worst_error(Shape::Bell { hz, q, db }, 20000.0);
                    assert!(e < 0.4, "bell {hz} Hz {db} dB Q {q}: {e} dB");
                }
            }
        }
    }

    #[test]
    fn near_nyquist_matched_bells_cramp_far_less_than_bilinear_ones() {
        for hz in [10000.0, 16000.0] {
            for db in [-6.0, 6.0] {
                let shape = Shape::Bell { hz, q: 0.9, db };
                let matched = worst_error(shape, 20000.0);
                let c = bilinear_bell(hz, 0.9, db);
                let mut bilinear: f64 = 0.0;
                for i in 0..=400 {
                    let f = 20.0 * (1000.0_f64).powf(i as f64 / 400.0);
                    bilinear =
                        bilinear.max((c.response_db(f, RATE) - analog_response_db(shape, f)).abs());
                }
                assert!(
                    matched < 0.5 * bilinear,
                    "{hz} Hz {db} dB: matched {matched}, bilinear {bilinear}"
                );
            }
        }
    }

    #[test]
    fn shelves_match_the_analog_prototype() {
        for hz in [80.0, 150.0, 6000.0, 10000.0] {
            for db in [-6.0, 3.0, 6.0] {
                let low = worst_error(
                    Shape::LowShelf {
                        hz,
                        q: std::f64::consts::FRAC_1_SQRT_2,
                        db,
                    },
                    20000.0,
                );
                let high = worst_error(
                    Shape::HighShelf {
                        hz,
                        q: std::f64::consts::FRAC_1_SQRT_2,
                        db,
                    },
                    20000.0,
                );
                assert!(low < 0.1, "low shelf {hz} {db}: {low}");
                assert!(high < 0.1, "high shelf {hz} {db}: {high}");
            }
        }
    }

    #[test]
    fn a_bell_reaches_its_gain_where_bilinear_would_cramp() {
        let c = Coefficients::matched(
            Shape::Bell {
                hz: 15000.0,
                q: 1.0,
                db: 6.0,
            },
            RATE,
        );
        assert!((c.response_db(15000.0, RATE) - 6.0).abs() < 0.01);
    }

    #[test]
    fn zero_gain_is_transparent() {
        for shape in [
            Shape::Bell {
                hz: 1000.0,
                q: 1.0,
                db: 0.0,
            },
            Shape::LowShelf {
                hz: 100.0,
                q: std::f64::consts::FRAC_1_SQRT_2,
                db: 0.0,
            },
            Shape::HighShelf {
                hz: 8000.0,
                q: std::f64::consts::FRAC_1_SQRT_2,
                db: 0.0,
            },
        ] {
            let c = Coefficients::matched(shape, RATE);
            for hz in [20.0, 1000.0, 20000.0] {
                assert!(c.response_db(hz, RATE).abs() < 1e-4, "{shape:?} at {hz}");
            }
        }
    }

    #[test]
    fn the_filter_runs_what_the_coefficients_say() {
        let c = Coefficients::matched(
            Shape::Bell {
                hz: 1000.0,
                q: 1.0,
                db: 6.0,
            },
            RATE,
        );
        let mut f = Biquad::new(c);
        let mut peak = 0.0_f32;
        for n in 0..48000 {
            let y = f.tick((2.0 * PI * 1000.0 * n as f64 / RATE).sin() as f32);
            if n > 24000 {
                peak = peak.max(y.abs());
            }
        }
        assert!((20.0 * (peak as f64).log10() - 6.0).abs() < 0.02, "{peak}");
    }
}
