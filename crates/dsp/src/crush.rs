//! Bit crushing and sample-and-hold downsampling.
//!
//! [`Crush`] is Caticom's: a fixed grid of 2^(bits−1) levels per unit, rounded to
//! nearest, then held for `factor` samples. It is meant for a signal path that plays
//! once. In a feedback loop its rounding never lets a tail decay to zero (a limit
//! cycle), and below about 4 bits it turns quiet signals into silence.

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

#[cfg(test)]
mod tests {
    use super::*;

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
