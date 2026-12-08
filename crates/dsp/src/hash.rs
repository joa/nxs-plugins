//! Repeatable randomness: a counter-based hash instead of a random generator.
//!
//! A generator's next number depends on how many came before it, so a sound driven by
//! one changes with everything played earlier: a render that starts at bar 17 would
//! differ from one that played through to it. A hash of *where* a choice is made (the
//! seed, the bar, the lane, the step) gives the same number every time that place is
//! reached, whatever came before. That is what lets a sequencer jump, loop and render
//! in any block size and still play the same.
//!
//! The mixer is splitmix64's finaliser (Steele, Lea and Flood, "Fast splittable
//! pseudorandom number generators", OOPSLA 2014), which Schrödinger used first: every
//! input bit moves about half the output bits. [`Draw`] then walks a counter from a
//! keyed start, so one place can make several independent choices in a fixed order.

/// The golden-ratio increment splitmix64 walks its counter by.
pub const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// splitmix64's finaliser: a bijection on u64 with strong avalanche.
#[inline]
pub fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A key from several parts: each part is folded in and mixed, so (1, 2) and (2, 1)
/// differ, and so do keys of different lengths.
pub fn key(parts: &[u64]) -> u64 {
    let mut h = 0x243F_6A88_85A3_08D3; // π's first fraction bits: any non-zero start
    for &p in parts {
        h = mix(h ^ p.wrapping_mul(GOLDEN));
    }
    h
}

/// A stream of numbers from one keyed start: the same key always gives the same
/// numbers, in the same order.
#[derive(Clone, Copy, Debug)]
pub struct Draw(u64);

impl Draw {
    /// Starts at `state` as it is (callers that build their own start).
    pub const fn from_state(state: u64) -> Self {
        Draw(state)
    }

    /// Starts from a key made of `parts` ([`key`]).
    pub fn keyed(parts: &[u64]) -> Self {
        Draw(key(parts))
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GOLDEN);
        mix(self.0)
    }

    /// Uniform in [0, 1), 24 bits.
    #[inline]
    pub fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// True with probability `p`.
    #[inline]
    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }

    /// Uniform in [−1, 1).
    #[inline]
    pub fn signed(&mut self) -> f32 {
        2.0 * self.unit() - 1.0
    }

    /// An index drawn with the given weights (at least one non-zero).
    pub fn pick(&mut self, weights: &[u32]) -> usize {
        let total: u32 = weights.iter().sum();
        let mut r = (self.next_u64() % total.max(1) as u64) as u32;
        for (i, &w) in weights.iter().enumerate() {
            if r < w {
                return i;
            }
            r -= w;
        }
        weights.len() - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_key_gives_the_same_stream_and_parts_are_ordered() {
        let a: Vec<u64> = {
            let mut d = Draw::keyed(&[7, 3, 1]);
            (0..4).map(|_| d.next_u64()).collect()
        };
        let b: Vec<u64> = {
            let mut d = Draw::keyed(&[7, 3, 1]);
            (0..4).map(|_| d.next_u64()).collect()
        };
        assert_eq!(a, b);
        assert_ne!(key(&[1, 2]), key(&[2, 1]));
        assert_ne!(key(&[1]), key(&[1, 0]));
    }

    #[test]
    fn unit_is_uniform_enough() {
        // Neighbouring keys (steps 0..20000 of one lane) must not correlate.
        let mut bins = [0u32; 10];
        for step in 0..20000u64 {
            let u = Draw::keyed(&[0, 5, 2, step]).unit();
            assert!((0.0..1.0).contains(&u));
            bins[(u * 10.0) as usize] += 1;
        }
        for b in bins {
            assert!((1850..2150).contains(&b), "{bins:?}");
        }
    }

    #[test]
    fn mix_matches_splitmix64() {
        // splitmix64 seeded with 0: its first output is mix(GOLDEN).
        assert_eq!(mix(GOLDEN), 0xE220_A839_7B1D_CDAF);
    }
}
