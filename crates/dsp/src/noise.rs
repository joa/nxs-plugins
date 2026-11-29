//! Noise for breath, frication, jitter and shimmer.

/// A fast, deterministic white-noise source (xorshift32). The same seed always gives
/// the same sound, which keeps renders and tests reproducible.
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    state: u32,
}

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self { state: seed.max(1) }
    }

    /// Uniform in −1..1.
    #[inline]
    pub fn white(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x as i32) as f32 * (1.0 / 2_147_483_648.0)
    }

    /// Approximately Gaussian with mean 0 and standard deviation 1 (sum of four
    /// uniforms, which is plenty for a per-period perturbation).
    pub fn gaussian(&mut self) -> f32 {
        // Each uniform in −1..1 has variance 1/3, so four of them have 4/3.
        (self.white() + self.white() + self.white() + self.white()) * (3.0_f32 / 4.0).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_is_centred_and_gaussian_has_unit_spread() {
        let mut n = Noise::new(1);
        let samples: Vec<f32> = (0..100_000).map(|_| n.gaussian()).collect();
        let mean = samples.iter().sum::<f32>() / samples.len() as f32;
        let var =
            samples.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / samples.len() as f32;
        assert!(
            mean.abs() < 0.02 && (var - 1.0).abs() < 0.03,
            "mean {mean} var {var}"
        );
    }
}
