//! Band-limited saw, pulse and sub-octave square by PolyBLEP.
//!
//! A naive saw jumps from +1 to −1 once per cycle. That jump has energy at every
//! frequency, and everything above Nyquist folds back as aliasing. PolyBLEP
//! (Välimäki & Huovilainen, "Antialiasing oscillators in subtractive synthesis", IEEE
//! Signal Processing Magazine 24(2), 2007) replaces the samples either side of the
//! jump with a two-sample polynomial correction, which turns the hard step into the
//! step of a short, smooth low-pass kernel:
//!
//! ```text
//!   naive      │╲  │╲         corrected   │╲  ╭╲
//!              │ ╲ │ ╲                    │ ╲╮ ╲    the two samples at each jump
//!              │  ╲│  ╲                   │  ╰  ╲   follow a polynomial
//! ```
//!
//! The correction's spectrum falls like sinc²(f/fs), so the partials that would fold
//! back from just above the sample rate are suppressed most. It runs best oversampled
//! (Sedere di Gatto runs it at 2×, then decimates; see [`crate::halfband`]).
//!
//! `t` is the phase in 0..1 and `dt` the phase increment per sample (f/fs, < 0.5).

/// The two-sample PolyBLEP residual: the difference between a band-limited unit step
/// (from −1 to +1, 2 high) and the naive one, around a jump at phase 0.
#[inline]
pub fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        // The sample just after the jump.
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        // The sample just before it.
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A rising saw from −1 to +1.
#[inline]
pub fn saw(t: f32, dt: f32) -> f32 {
    2.0 * t - 1.0 - poly_blep(t, dt)
}

/// A pulse that is +1 for the first `width` of the cycle and −1 for the rest, with its
/// DC removed (so changing the width never shifts the waveform's centre, like an
/// AC-coupled analog pulse). `width` is kept inside 0.02..0.98: narrower pulses would
/// put both edges into one sample.
#[inline]
pub fn pulse(t: f32, width: f32, dt: f32) -> f32 {
    let width = width.clamp(0.02, 0.98);
    let naive = if t < width { 1.0 } else { -1.0 };
    let mut falling = t - width;
    if falling < 0.0 {
        falling += 1.0;
    }
    naive + poly_blep(t, dt) - poly_blep(falling, dt) - (2.0 * width - 1.0)
}

/// A phase accumulator with a sub-octave: one oscillator's phase, plus the phase of a
/// square one octave down that flips exactly when the main phase wraps (as a
/// flip-flop clocked by the main oscillator does in a Juno).
#[derive(Clone, Copy, Debug, Default)]
pub struct BlepPhase {
    /// Phase in 0..1.
    pub t: f32,
    /// Phase increment per sample.
    pub dt: f32,
    /// Which half of the sub-octave cycle we are in.
    odd: bool,
}

impl BlepPhase {
    pub fn set_frequency(&mut self, hz: f32, sample_rate: f32) {
        // Keep both PolyBLEP corrections of a cycle apart, even under extreme
        // modulation.
        self.dt = (hz / sample_rate).clamp(0.0, 0.45);
    }

    /// Starts the cycle at `phase` (0..1), e.g. a random phase on note-on.
    pub fn set_phase(&mut self, phase: f32) {
        self.t = phase.fract().abs();
        self.odd = false;
    }

    /// Moves one sample forward.
    #[inline]
    pub fn advance(&mut self) {
        self.t += self.dt;
        if self.t >= 1.0 {
            self.t -= 1.0;
            self.odd = !self.odd;
        }
    }

    #[inline]
    pub fn saw(&self) -> f32 {
        saw(self.t, self.dt)
    }

    #[inline]
    pub fn pulse(&self, width: f32) -> f32 {
        pulse(self.t, width, self.dt)
    }

    /// The square one octave below: a 50 % pulse on the half-speed phase.
    #[inline]
    pub fn sub(&self) -> f32 {
        let half = 0.5 * (self.t + if self.odd { 1.0 } else { 0.0 });
        pulse(half, 0.5, 0.5 * self.dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_residual_is_continuous_and_zero_away_from_the_jump() {
        let dt = 0.05;
        // At the jump itself the corrected step passes through zero from both sides.
        assert!((poly_blep(0.0, dt) + 1.0).abs() < 1e-6);
        assert!((poly_blep(1.0 - 1e-7, dt) - 1.0).abs() < 1e-4);
        assert_eq!(poly_blep(0.5, dt), 0.0);
        assert!(poly_blep(dt - 1e-6, dt).abs() < 1e-4);
    }

    #[test]
    fn saw_and_pulse_have_no_dc_and_the_right_range() {
        for width in [0.5, 0.25, 0.1] {
            let mut p = BlepPhase::default();
            p.set_frequency(441.0, 44100.0);
            let (mut saw_sum, mut pulse_sum, mut peak) = (0.0, 0.0, 0.0_f32);
            for _ in 0..44100 {
                saw_sum += p.saw() as f64;
                pulse_sum += p.pulse(width) as f64;
                peak = peak.max(p.saw().abs());
                p.advance();
            }
            assert!((saw_sum / 44100.0).abs() < 1e-3, "saw DC");
            assert!(
                (pulse_sum / 44100.0).abs() < 1e-3,
                "pulse {width} DC {}",
                pulse_sum / 44100.0
            );
            assert!(peak <= 1.0 + 1e-6);
        }
    }

    #[test]
    fn the_sub_runs_at_half_the_frequency() {
        let mut p = BlepPhase::default();
        p.set_frequency(1000.0, 48000.0);
        let mut rises = 0;
        let mut previous = p.sub();
        for _ in 0..48000 {
            p.advance();
            let s = p.sub();
            if previous < 0.0 && s >= 0.0 {
                rises += 1;
            }
            previous = s;
        }
        assert!((499..=501).contains(&rises), "{rises}");
    }
}
