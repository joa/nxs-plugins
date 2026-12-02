//! A delay line read at fractional, moving positions: the heart of a chorus.
//!
//! A bucket-brigade chorus is a delay whose time an LFO sweeps; the moving delay
//! shifts the pitch a little up and down, and mixed with the dry signal that reads as
//! width and shimmer. The read position falls between samples, so it is interpolated
//! with a 4-point, third-order Hermite spline (cheap, smooth, and flat enough for a
//! chorus whose wet path is low-passed anyway).

/// A power-of-two ring buffer.
#[derive(Clone, Debug)]
pub struct DelayLine {
    buffer: Box<[f32]>,
    mask: usize,
    write: usize,
}

impl DelayLine {
    /// Room for at least `max_samples` of delay. Allocates; call from `Plugin::new`.
    pub fn new(max_samples: usize) -> Self {
        let len = (max_samples + 4).next_power_of_two();
        Self {
            buffer: vec![0.0; len].into_boxed_slice(),
            mask: len - 1,
            write: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, x: f32) {
        self.buffer[self.write] = x;
        self.write = (self.write + 1) & self.mask;
    }

    /// The sample `delay` samples before the newest one (1 ≤ delay ≤ max).
    #[inline]
    pub fn read(&self, delay: f32) -> f32 {
        let delay = delay.clamp(1.0, (self.mask - 3) as f32);
        let whole = delay as usize;
        let t = delay - whole as f32;
        // Newest sample is write − 1. Points around the read position, newest first.
        let at = |back: usize| self.buffer[(self.write + self.mask * back + self.mask) & self.mask];
        let (x0, x1, x2, x3) = (at(whole - 1), at(whole), at(whole + 1), at(whole + 2));
        // Hermite between x1 (t = 0) and x2 (t = 1).
        let c1 = 0.5 * (x2 - x0);
        let c2 = x0 - 2.5 * x1 + 2.0 * x2 - 0.5 * x3;
        let c3 = 0.5 * (x3 - x0) + 1.5 * (x1 - x2);
        ((c3 * t + c2) * t + c1) * t + x1
    }

    /// The sample exactly `delay` samples before the newest one (0 ≤ delay ≤ max):
    /// [`read`](Self::read) at a whole number of samples, without the interpolation.
    #[inline]
    pub fn at(&self, delay: usize) -> f32 {
        let delay = delay.min(self.mask - 1);
        self.buffer[(self.write + self.mask - delay) & self.mask]
    }

    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_and_fractional_delays() {
        let mut d = DelayLine::new(64);
        for i in 0..100 {
            d.push(i as f32);
        }
        // Newest is 99; one sample back is 98 (delay 1 = the newest's predecessor).
        assert_eq!(d.read(1.0), 98.0);
        assert_eq!(d.read(10.0), 89.0);
        assert!((d.read(10.5) - 88.5).abs() < 1e-4, "{}", d.read(10.5));
        // Whole delays without interpolation agree with the interpolated read.
        assert_eq!(d.at(0), 99.0);
        for delay in 1..60 {
            assert_eq!(d.at(delay), d.read(delay as f32));
        }
    }
}
