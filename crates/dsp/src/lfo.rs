//! A low-frequency oscillator: a phase in 0..1, a shape read from it, and what a modern
//! LFO adds around that: a delay and fade-in after the note starts, a start phase,
//! smoothing, and unipolar output.
//!
//! ```text
//!   triangle  /\        sine  .-.        square  ┌─┐        saw up  /|  /    saw down |\
//!            /  \  /         /   \   /           │ │ ┌           /  | /             | \
//!                \/               '-'              └─┘          /   |/              |  \
//!   sample & hold: a new random level at the start of every cycle, held through it
//! ```
//!
//! Every shape starts at 0 (square and S&H at their first level) and rises, so a
//! retriggered LFO begins from the knob's set value and moves up first.

/// The wave an LFO draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Triangle,
    Sine,
    Square,
    SawUp,
    SawDown,
    SampleHold,
}

impl Shape {
    /// The order of the LFO block's Shape param (`scripts/lfo.mjs`).
    pub const ALL: [Shape; 6] = [
        Shape::Triangle,
        Shape::Sine,
        Shape::Square,
        Shape::SawUp,
        Shape::SawDown,
        Shape::SampleHold,
    ];

    pub fn from_param(value: f32) -> Self {
        Self::ALL[(value.round().max(0.0) as usize).min(Self::ALL.len() - 1)]
    }

    /// The wave's value at `phase` (0..1), in −1..1. Sample & hold has no fixed wave:
    /// [`Lfo::value`] reads its held level instead.
    pub fn at(self, phase: f32) -> f32 {
        let p = phase - phase.floor();
        match self {
            Shape::Triangle => {
                if p < 0.25 {
                    4.0 * p
                } else if p < 0.75 {
                    2.0 - 4.0 * p
                } else {
                    4.0 * p - 4.0
                }
            }
            Shape::Sine => (core::f32::consts::TAU * p).sin(),
            Shape::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            // Starts at 0 and rises to 1 at half a cycle, then jumps to −1.
            Shape::SawUp => {
                if p < 0.5 {
                    2.0 * p
                } else {
                    2.0 * p - 2.0
                }
            }
            Shape::SawDown => -Shape::SawUp.at(p),
            Shape::SampleHold => 0.0,
        }
    }
}

/// One LFO's phase, and the level sample & hold holds through the current cycle.
#[derive(Clone, Copy, Debug)]
pub struct Lfo {
    phase: f32,
    held: f32,
    seed: u32,
}

impl Default for Lfo {
    fn default() -> Self {
        Self::seeded(0x1F0_5EED)
    }
}

impl Lfo {
    /// An LFO whose sample & hold levels come from `seed` (give voices different ones).
    pub fn seeded(seed: u32) -> Self {
        let mut lfo = Self {
            phase: 0.0,
            held: 0.0,
            seed: seed.max(1),
        };
        lfo.new_level();
        lfo
    }

    /// Back to the start of the cycle (retrigger), with a fresh held level.
    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.new_level();
    }

    /// Moves `hz × seconds` cycles along.
    pub fn advance(&mut self, hz: f32, seconds: f32) {
        let next = self.phase + hz * seconds;
        if next >= 1.0 {
            self.new_level();
        }
        self.phase = next - next.floor();
    }

    /// Jumps to `phase` (0..1), e.g. one locked to the song position.
    pub fn set_phase(&mut self, phase: f32) {
        let next = phase - phase.floor();
        if next < self.phase {
            self.new_level();
        }
        self.phase = next;
    }

    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// The shape's value now, −1..1, read `offset` cycles ahead (the start phase).
    pub fn value(&self, shape: Shape, offset: f32) -> f32 {
        match shape {
            Shape::SampleHold => self.held,
            _ => shape.at(self.phase + offset),
        }
    }

    fn new_level(&mut self) {
        // xorshift32: plenty for a level per LFO cycle.
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        self.held = (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0;
    }
}

/// How far into its delay and fade-in a voice's LFO is: 0 during the delay, rising
/// linearly to 1 over the fade-in, 1 after.
#[derive(Clone, Copy, Debug, Default)]
pub struct Onset {
    seconds: f32,
}

impl Onset {
    pub fn reset(&mut self) {
        self.seconds = 0.0;
    }

    pub fn advance(&mut self, seconds: f32) {
        // Stop counting once past any delay and fade a knob can set (2 × 10 s).
        self.seconds = (self.seconds + seconds).min(100.0);
    }

    pub fn depth(&self, delay: f32, fade: f32) -> f32 {
        let t = self.seconds - delay;
        if t < 0.0 {
            0.0
        } else if fade <= 0.0 {
            // No fade: full depth from the moment the delay is over (or at once).
            1.0
        } else {
            (t / fade).min(1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_shapes_start_at_zero_rising_and_peak_at_a_quarter() {
        for shape in [Shape::Triangle, Shape::Sine] {
            assert!(shape.at(0.0).abs() < 1e-6);
            assert!(shape.at(0.01) > 0.0);
            assert!((shape.at(0.25) - 1.0).abs() < 1e-5);
            assert!((shape.at(0.75) + 1.0).abs() < 1e-5);
        }
        assert!(Shape::SawUp.at(0.0).abs() < 1e-6 && Shape::SawUp.at(0.1) > 0.0);
        assert!(Shape::SawDown.at(0.1) < 0.0);
        assert_eq!(Shape::Square.at(0.2), 1.0);
        assert_eq!(Shape::Square.at(0.7), -1.0);
    }

    #[test]
    fn every_shape_stays_in_range_and_averages_near_zero() {
        for shape in Shape::ALL {
            let mut lfo = Lfo::seeded(7);
            let (mut sum, mut n) = (0.0, 0);
            for _ in 0..100_000 {
                lfo.advance(3.0, 0.001);
                let v = lfo.value(shape, 0.0);
                assert!((-1.0..=1.0).contains(&v), "{shape:?} {v}");
                sum += v as f64;
                n += 1;
            }
            assert!(
                (sum / n as f64).abs() < 0.1,
                "{shape:?} mean {}",
                sum / n as f64
            );
        }
    }

    #[test]
    fn sample_and_hold_changes_once_per_cycle() {
        let mut lfo = Lfo::seeded(3);
        let mut changes = 0;
        let mut last = lfo.value(Shape::SampleHold, 0.0);
        for _ in 0..10_000 {
            lfo.advance(2.0, 0.001); // 2 Hz for 10 s: 20 cycles
            let v = lfo.value(Shape::SampleHold, 0.0);
            if v != last {
                changes += 1;
            }
            last = v;
        }
        assert!((19..=20).contains(&changes), "{changes}");
    }

    #[test]
    fn onset_waits_for_the_delay_then_fades_in() {
        let mut onset = Onset::default();
        onset.advance(0.4);
        assert_eq!(onset.depth(0.5, 1.0), 0.0);
        onset.advance(0.6); // 0.5 s into a 1 s fade
        assert!((onset.depth(0.5, 1.0) - 0.5).abs() < 1e-6);
        onset.advance(1.0);
        assert_eq!(onset.depth(0.5, 1.0), 1.0);
        assert_eq!(Onset::default().depth(0.0, 0.0), 1.0);
    }

    #[test]
    fn one_hertz_for_a_second_is_one_cycle() {
        let mut lfo = Lfo::default();
        for _ in 0..1000 {
            lfo.advance(1.0, 0.001);
        }
        let p = lfo.phase();
        assert!(p < 1e-3 || p > 1.0 - 1e-3, "{p}");
    }
}
