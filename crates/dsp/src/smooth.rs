//! Parameter smoothing.
//!
//! Params arrive once per block. Jumping straight to a new value makes an audible step
//! ("zipper noise"), so values glide towards their target instead.

/// A one-pole low-pass that glides towards a target value.
///
/// After `time` seconds the value has covered about 63% of the distance, after five
/// times that it is practically there.
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    value: f32,
    target: f32,
    coefficient: f32,
}

impl Smoothed {
    /// Starts settled at `value`.
    pub fn new(value: f32, time_seconds: f32, sample_rate: f32) -> Self {
        let coefficient = if time_seconds > 0.0 {
            1.0 - (-1.0 / (time_seconds * sample_rate)).exp()
        } else {
            1.0
        };
        Self {
            value,
            target: value,
            coefficient,
        }
    }

    /// Sets where to glide to.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Jumps to `value` immediately, without gliding.
    pub fn set_immediate(&mut self, value: f32) {
        self.value = value;
        self.target = value;
    }

    /// Moves one sample towards the target and returns the new value.
    pub fn tick(&mut self) -> f32 {
        let next = self.value + (self.target - self.value) * self.coefficient;
        // A one-pole only ever approaches its target. Snap once we're inaudibly close,
        // so the value settles exactly and never drifts into slow denormal numbers. In
        // f32 a slow glide also stalls short of it, once a step rounds to nothing (a
        // 20 ms glide at 48 kHz stops about 3e-5 short of 1): land then too.
        self.value = if next == self.value || (self.target - next).abs() < 1e-6 {
            self.target
        } else {
            next
        };
        self.value
    }

    /// Jumps to the target, as a fresh instance starts. For `reset()`: the next play
    /// must not hear the end of a glide from before the stop.
    pub fn settle(&mut self) {
        self.value = self.target;
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn value(&self) -> f32 {
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glides_to_target() {
        let mut smoothed = Smoothed::new(0.0, 0.01, 48000.0);
        smoothed.set_target(1.0);
        let first = smoothed.tick();
        assert!(first > 0.0 && first < 0.01);
        for _ in 0..4800 {
            smoothed.tick();
        }
        assert!((smoothed.value() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn lands_exactly_on_a_target_it_would_stall_short_of() {
        let mut smoothed = Smoothed::new(0.0, 0.02, 48000.0);
        smoothed.set_target(1.0);
        for _ in 0..48000 {
            smoothed.tick();
        }
        assert_eq!(smoothed.value(), 1.0);
    }

    #[test]
    fn settles_exactly_on_zero() {
        let mut smoothed = Smoothed::new(1.0, 0.02, 48000.0);
        smoothed.set_target(0.0);
        for _ in 0..48000 {
            smoothed.tick();
        }
        assert_eq!(smoothed.value(), 0.0);
    }
}
