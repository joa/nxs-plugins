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

#[cfg(test)]
mod tests {
    use super::*;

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
