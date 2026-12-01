//! Seeds. Every particle's randomness comes from (Seed param, key, particle index), so
//! the same note with the same Seed renders the same, live or offline.

/// A 32-bit integer hash with good avalanche ("lowbias32", C. Wellons' hash prospector).
pub fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// The seed of a note: the Seed param, the key and `variation` (0 unless Vary is on;
/// then the bar the note starts in, or the note's count since the last reset). Nothing
/// that depends on the clock, so live and offline renders agree.
pub fn note_seed(seed_param: u32, key: u8, variation: u32) -> u32 {
    mix(seed_param.wrapping_mul(0x9e37_79b9) ^ mix(key as u32 + 1) ^ mix(variation).rotate_left(7))
}

/// A tiny generator for one particle's draws (direction, pitch, wave, level, ...).
#[derive(Clone, Copy, Debug)]
pub struct Draws(u32);

impl Draws {
    /// Draws for particle `index` of a note.
    pub fn new(note_seed: u32, index: u32) -> Self {
        Draws(mix(note_seed ^ mix(index.wrapping_add(0x51ed_270b))))
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        self.0 = mix(self.0.wrapping_add(0x6d2b_79f5));
        (self.0 >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in [−1, 1).
    pub fn signed(&mut self) -> f32 {
        2.0 * self.unit() - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_are_uniform_and_repeatable() {
        let mut a = Draws::new(note_seed(1, 60, 0), 3);
        let mut b = Draws::new(note_seed(1, 60, 0), 3);
        let mut sum = 0.0;
        for _ in 0..10000 {
            let x = a.unit();
            assert_eq!(x, b.unit());
            assert!((0.0..1.0).contains(&x));
            sum += x as f64;
        }
        assert!((sum / 10000.0 - 0.5).abs() < 0.01);
        assert_ne!(note_seed(1, 60, 0), note_seed(2, 60, 0));
        assert_ne!(note_seed(1, 60, 0), note_seed(1, 61, 0));
        assert_ne!(note_seed(1, 60, 0), note_seed(1, 60, 1));
    }
}
