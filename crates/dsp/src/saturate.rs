//! Soft saturation without new aliasing.
//!
//! Any curve that bends the waveform adds harmonics, and at high notes those land
//! above Nyquist and fold back. First-order antiderivative anti-aliasing (Parker,
//! Zavalishin & Le Bivic, "Reducing the aliasing of nonlinear waveshaping using
//! continuous-time convolution", DAFx 2016) evaluates the curve's average over each
//! sample interval instead of its value at one instant, which acts as a gentle
//! low-pass on exactly the products that would alias:
//!
//! ```text
//! y[n] = (F(x[n]) − F(x[n−1])) / (x[n] − x[n−1])      F = ∫ f
//! ```
//!
//! The curve is a cubic soft clip: linear around zero, flat beyond ±1.
//!
//! ```text
//!  f(x) =  x − x³/3   for |x| ≤ 1     (slope 1 at 0, slope 0 at ±1)
//!       = ±2/3        beyond
//! ```

/// The cubic soft clip.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    let x = x.clamp(-1.0, 1.0);
    x - x * x * x / 3.0
}

/// Its antiderivative.
#[inline]
fn soft_clip_integral(x: f32) -> f32 {
    if x.abs() <= 1.0 {
        let x2 = x * x;
        x2 / 2.0 - x2 * x2 / 12.0
    } else {
        // ∫ beyond the knee: the value at 1 (5/12) plus 2/3 per unit further out.
        5.0 / 12.0 + (x.abs() - 1.0) * 2.0 / 3.0
    }
}

/// The soft clip with antiderivative anti-aliasing. Holds one sample of state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Saturator {
    previous: f32,
}

impl Saturator {
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let dx = x - self.previous;
        let y = if dx.abs() < 1e-4 {
            // The quotient is 0/0 here; the midpoint value is its limit.
            soft_clip(0.5 * (x + self.previous))
        } else {
            (soft_clip_integral(x) - soft_clip_integral(self.previous)) / dx
        };
        self.previous = x;
        y
    }

    pub fn reset(&mut self) {
        self.previous = 0.0;
    }
}

/// tanh with first-order antiderivative anti-aliasing: the mean of tanh over each
/// sample interval, (F(x) − F(x₋₁))/(x − x₋₁) with F(x) = ln cosh x (Parker,
/// Zavalishin & Le Bivic 2016, §5.1, eqs. 19–21). The mean of tanh is always inside
/// −1..1, so the output is bounded whatever goes in.
#[derive(Clone, Copy, Debug, Default)]
pub struct TanhAdaa {
    previous: f32,
}

/// ln cosh x without overflow: |x| + ln(1 + e^(−2|x|)) − ln 2.
#[inline]
fn ln_cosh(x: f32) -> f32 {
    let a = x.abs();
    a + (-2.0 * a).exp().ln_1p() - core::f32::consts::LN_2
}

impl TanhAdaa {
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let dx = x - self.previous;
        let y = if dx.abs() < 1e-3 {
            // The quotient is 0/0 here; tanh at the midpoint is its limit (error O(dx²)).
            (0.5 * (x + self.previous)).tanh()
        } else {
            (ln_cosh(x) - ln_cosh(self.previous)) / dx
        };
        self.previous = x;
        y.clamp(-1.0, 1.0)
    }

    /// Records `x` as the last input without computing anything: keeps the state
    /// current while the saturation is bypassed, so switching it back on can't jump.
    #[inline]
    pub fn follow(&mut self, x: f32) {
        self.previous = x;
    }

    pub fn reset(&mut self) {
        self.previous = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tanh_adaa_follows_tanh_and_stays_bounded() {
        let mut t = TanhAdaa::default();
        let mut worst = 0.0_f32;
        for i in 0..48000 {
            let x = 4.0 * (i as f32 * 0.002).sin();
            let y = t.tick(x);
            assert!((-1.0..=1.0).contains(&y));
            // Against tanh half a sample back (the mean over the last interval).
            let mid = 4.0 * ((i as f32 - 0.5) * 0.002).sin();
            if i > 0 {
                worst = worst.max((y - mid.tanh()).abs());
            }
        }
        assert!(worst < 2e-3, "{worst}");
        let mut t = TanhAdaa::default();
        for x in [1e6_f32, -1e6, 3.0, 3.0 + 1e-7, 0.0] {
            assert!(t.tick(x).is_finite());
        }
    }

    #[test]
    fn integral_matches_the_curve() {
        for i in -300..300 {
            let x = i as f32 / 100.0;
            let h = 1e-2;
            let slope = (soft_clip_integral(x + h) - soft_clip_integral(x - h)) / (2.0 * h);
            assert!((slope - soft_clip(x)).abs() < 2e-3, "x {x}");
        }
    }

    #[test]
    fn quiet_signals_pass_almost_unchanged() {
        let mut s = Saturator::default();
        for i in 0..1000 {
            let x = 0.05 * (i as f32 * 0.01).sin();
            let y = s.tick(x);
            assert!((y - x).abs() < 1e-3);
        }
    }
}
