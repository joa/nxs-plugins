//! Cheap maths for the control step, which runs for every particle 750 times a second:
//! wasm has no libm, and `powf`/`sinh` from Rust's are several times slower than these.

/// 2^x (relative error 2e-7): exponent bits plus a degree-5 polynomial on the fraction.
#[inline]
pub fn exp2(x: f32) -> f32 {
    let x = x.clamp(-126.0, 126.0);
    let whole = x.floor();
    let t = x - whole;
    let p = 1.0
        + t * (0.693_156_2
            + t * (0.240_134_9 + t * (0.055_869_54 + t * (0.008_947_277 + t * 0.001_892_067))));
    p * f32::from_bits(((whole as i32 + 127) as u32) << 23)
}

/// e^x.
#[inline]
pub fn exp(x: f32) -> f32 {
    exp2(x * core::f32::consts::LOG2_E)
}

/// The frequency ratio of `semitones`.
#[inline]
pub fn semitones(semitones: f32) -> f32 {
    exp2(semitones * (1.0 / 12.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_std() {
        for i in -400..=400 {
            let x = i as f32 / 20.0;
            assert!((exp2(x) / x.exp2() - 1.0).abs() < 1e-6, "{x}");
            assert!((exp(x / 4.0) / (x / 4.0).exp() - 1.0).abs() < 1e-6, "{x}");
        }
        assert!((semitones(12.0) - 2.0).abs() < 1e-6);
    }
}
