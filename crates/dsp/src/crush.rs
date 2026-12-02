//! Bit crushing and sample-and-hold downsampling.
//!
//! [`Crush`] is Caticom's: a fixed grid of 2^(bits−1) levels per unit, rounded to
//! nearest, then held for `factor` samples. It is meant for a signal path that plays
//! once. In a feedback loop its rounding never lets a tail decay to zero (a limit
//! cycle), and below about 4 bits it turns quiet signals into silence.
//!
//! [`LevelCrush`] is the one for echoes (Nine Lives). Two changes fix both:
//!
//! ```text
//!   step = level · 2^(1 − bits)      level: the signal's peak, released over 50 ms
//!   y    = trunc(x / step) · step    toward zero, so |y| ≤ |x|
//! ```
//!
//! - The grid follows the signal's level, so a quiet echo is crushed as coarsely as
//!   a loud one instead of vanishing.
//! - Truncation toward zero never makes a sample larger, so the rounding can't hold
//!   anything up: silence in, silence out, and every tail decays.
//!
//! Then the same sample-and-hold as [`Crush`].

/// Caticom's bitcrush and sample-and-hold. 16 bits and a factor of 1 are off.
#[derive(Clone, Copy, Debug, Default)]
pub struct Crush {
    held: [f32; 2],
    count: u32,
}

impl Crush {
    #[inline]
    pub fn tick(&mut self, x: [f32; 2], bits: u32, factor: u32) -> [f32; 2] {
        let quantised = if bits >= 16 {
            x
        } else {
            let levels = (1u32 << (bits.max(2) - 1)) as f32;
            x.map(|v| (v * levels).round() / levels)
        };
        if factor <= 1 {
            self.count = 0;
            return quantised;
        }
        if self.count == 0 {
            self.held = quantised;
        }
        self.count = (self.count + 1) % factor;
        self.held
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Release time of [`LevelCrush`]'s level follower, seconds.
const LEVEL_RELEASE: f32 = 0.05;
/// Below this level (−100 dBFS) the grid stops shrinking.
const LEVEL_FLOOR: f32 = 1e-5;

/// A bitcrush whose grid follows the signal's level, truncating toward zero.
#[derive(Clone, Copy, Debug)]
pub struct LevelCrush {
    level: f32,
    release: f32,
    held: [f32; 2],
    count: u32,
}

impl LevelCrush {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            level: 0.0,
            release: (-1.0 / (LEVEL_RELEASE * sample_rate)).exp(),
            held: [0.0; 2],
            count: 0,
        }
    }

    /// `bits` from 1 to 16 (16 is off), each value held for `factor` samples (1 is
    /// off).
    #[inline]
    pub fn tick(&mut self, x: [f32; 2], bits: u32, factor: u32) -> [f32; 2] {
        let peak = x[0].abs().max(x[1].abs());
        self.level = if peak > self.level {
            peak
        } else {
            self.level * self.release
        };
        let quantised = if bits >= 16 {
            x
        } else {
            let step = self.level.max(LEVEL_FLOOR) * 2f32.powi(1 - bits.max(1) as i32);
            x.map(|v| (v / step).trunc() * step)
        };
        if factor <= 1 {
            self.count = 0;
            return quantised;
        }
        if self.count == 0 {
            self.held = quantised;
        }
        self.count = (self.count + 1) % factor;
        self.held
    }

    pub fn reset(&mut self) {
        self.level = 0.0;
        self.held = [0.0; 2];
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amplitude: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amplitude * (i as f32 * 0.0571).sin())
            .collect()
    }

    #[test]
    fn level_crush_never_grows_a_sample_and_keeps_silence_silent() {
        let mut c = LevelCrush::new(48_000.0);
        for (i, v) in sine(0.8, 48_000).into_iter().enumerate() {
            let [y, _] = c.tick([v, v], 3, 1);
            assert!(y.abs() <= v.abs(), "sample {i}: {y} from {v}");
        }
        let mut c = LevelCrush::new(48_000.0);
        for _ in 0..1000 {
            assert_eq!(c.tick([0.0; 2], 2, 4), [0.0; 2]);
        }
    }

    #[test]
    fn level_crush_crushes_quiet_signals_as_hard_as_loud_ones() {
        // The same sine at 0 and −60 dBFS keeps the same share of its power.
        let share = |a: f32| {
            let mut c = LevelCrush::new(48_000.0);
            let (mut p_in, mut p_out) = (0.0f64, 0.0f64);
            for &v in &sine(a, 48_000)[4800..] {
                let [y, _] = c.tick([v, v], 4, 1);
                p_in += (v * v) as f64;
                p_out += (y * y) as f64;
            }
            10.0 * (p_out / p_in).log10()
        };
        let (loud, quiet) = (share(1.0), share(1e-3));
        assert!(loud > -3.0 && (loud - quiet).abs() < 0.1, "{loud} {quiet}");
    }

    #[test]
    fn level_crush_at_16_bits_is_transparent() {
        let mut c = LevelCrush::new(48_000.0);
        assert_eq!(c.tick([0.123, -0.456], 16, 1), [0.123, -0.456]);
    }

    #[test]
    fn crush_quantises_and_holds() {
        let mut c = Crush::default();
        assert_eq!(c.tick([0.3, -0.3], 2, 1), [0.5, -0.5]);
        assert_eq!(c.tick([0.3, 0.1], 16, 1), [0.3, 0.1]);
        let mut c = Crush::default();
        let held: Vec<f32> = (0..6).map(|i| c.tick([i as f32, 0.0], 16, 3)[0]).collect();
        assert_eq!(held, [0.0, 0.0, 0.0, 3.0, 3.0, 3.0]);
    }
}
