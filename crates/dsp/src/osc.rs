//! Oscillators.
//!
//! A [`Phasor`] only counts where we are in a cycle (0..1). The waveform functions turn
//! that phase into a sample. Keeping the two apart means any waveform can share one
//! phase, which is what makes crossfading between shapes click-free.

use core::f32::consts::TAU;

/// A phase accumulator running from 0 (inclusive) to 1 (exclusive).
#[derive(Clone, Copy, Debug, Default)]
pub struct Phasor {
    phase: f32,
    increment: f32,
}

impl Phasor {
    /// Sets the frequency. The phase is kept, so changing pitch never clicks.
    pub fn set_frequency(&mut self, hz: f32, sample_rate: f32) {
        self.increment = hz / sample_rate;
    }

    /// Restarts the cycle at phase 0.
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    /// The current phase in 0..1.
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// Returns the current phase, then moves one sample forward.
    pub fn tick(&mut self) -> f32 {
        let current = self.phase;
        self.phase += self.increment;
        // `fract` instead of `-= 1.0` also copes with increments above 1 (very high
        // pitches) and keeps the phase from ever leaving 0..1.
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
        }
        current
    }
}

/// A pure sine for a phase in 0..1.
pub fn sine(phase: f32) -> f32 {
    (phase * TAU).sin()
}

/// A deliberately crude sine, like an early sound chip would make one.
///
/// The cycle is read from a tiny table with no interpolation, and each value is rounded
/// to a few levels. The resulting staircase is not band-limited: its sharp edges create
/// harmonics above the Nyquist frequency that fold back (alias) into the audible range.
/// That is the "aliased" sound, and here it is the point rather than a bug.
#[derive(Clone, Debug)]
pub struct SteppedSine {
    table: [f32; Self::STEPS],
}

impl SteppedSine {
    /// Table entries per cycle.
    pub const STEPS: usize = 16;
    /// Amplitude levels on each side of zero (like 4-bit audio: 7 up, 7 down, and 0).
    pub const LEVELS: f32 = 7.0;

    pub fn new() -> Self {
        let mut table = [0.0; Self::STEPS];
        for (step, value) in table.iter_mut().enumerate() {
            let exact = sine(step as f32 / Self::STEPS as f32);
            *value = (exact * Self::LEVELS).round() / Self::LEVELS;
        }
        Self { table }
    }

    /// The staircase value for a phase in 0..1.
    pub fn at(&self, phase: f32) -> f32 {
        // `min` guards against a phase of exactly 1.0 from rounding.
        let step = ((phase * Self::STEPS as f32) as usize).min(Self::STEPS - 1);
        self.table[step]
    }
}

impl Default for SteppedSine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phasor_wraps_and_counts_cycles() {
        let mut phasor = Phasor::default();
        phasor.set_frequency(1000.0, 48000.0);
        let mut wraps = 0;
        let mut previous = 0.0;
        for _ in 0..48000 {
            let phase = phasor.tick();
            assert!((0.0..1.0).contains(&phase));
            if phase < previous {
                wraps += 1;
            }
            previous = phase;
        }
        assert!((999..=1000).contains(&wraps), "{wraps} cycles");
    }

    #[test]
    fn stepped_sine_is_a_quantised_sine() {
        let stepped = SteppedSine::new();
        assert_eq!(stepped.at(0.0), 0.0);
        assert_eq!(stepped.at(0.25), 1.0);
        assert_eq!(stepped.at(0.75), -1.0);
        assert_eq!(stepped.at(1.0), stepped.at(0.99));
        for i in 0..100 {
            let phase = i as f32 / 100.0;
            assert!((stepped.at(phase) - sine(phase)).abs() < 0.5);
        }
    }
}
