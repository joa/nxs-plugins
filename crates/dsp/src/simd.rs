//! Four f32 lanes at once.
//!
//! In the wasm build (with `simd128`, see `.cargo/config.toml`) [`F4`] is one `v128`
//! register and every operation is one instruction. Natively it is a plain array,
//! which the compiler vectorises on its own, so tests run the same arithmetic.
//!
//! Only the handful of operations the DSP needs are here.

use core::ops::{Add, Div, Mul, Sub};

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod imp {
    use super::*;
    use core::arch::wasm32::*;

    #[derive(Clone, Copy, Debug)]
    pub struct F4(v128);

    impl F4 {
        #[inline(always)]
        pub fn new(a: f32, b: f32, c: f32, d: f32) -> Self {
            F4(f32x4(a, b, c, d))
        }
        #[inline(always)]
        pub fn splat(x: f32) -> Self {
            F4(f32x4_splat(x))
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            [
                f32x4_extract_lane::<0>(self.0),
                f32x4_extract_lane::<1>(self.0),
                f32x4_extract_lane::<2>(self.0),
                f32x4_extract_lane::<3>(self.0),
            ]
        }
        #[inline(always)]
        pub fn lane3(self) -> f32 {
            f32x4_extract_lane::<3>(self.0)
        }
        /// `[x, self[0], self[1], self[2]]`: every lane moves up one, `x` comes in.
        #[inline(always)]
        pub fn shift_in(self, x: f32) -> Self {
            F4(i32x4_shuffle::<4, 0, 1, 2>(self.0, f32x4_splat(x)))
        }
        /// Each lane rounded down (wraps oscillator phases).
        #[inline(always)]
        pub fn floor(self) -> Self {
            F4(f32x4_floor(self.0))
        }
        /// Each lane's square root (one instruction).
        #[inline(always)]
        pub fn sqrt(self) -> Self {
            F4(f32x4_sqrt(self.0))
        }
        /// Each lane's magnitude.
        #[inline(always)]
        pub fn abs(self) -> Self {
            F4(f32x4_abs(self.0))
        }
        /// The smaller of each pair of lanes (`pmin`: `self` when either is NaN).
        #[inline(always)]
        pub fn min(self, o: Self) -> Self {
            F4(f32x4_pmin(self.0, o.0))
        }
        /// The larger of each pair of lanes (`pmax`: `self` when either is NaN).
        #[inline(always)]
        pub fn max(self, o: Self) -> Self {
            F4(f32x4_pmax(self.0, o.0))
        }
    }

    impl Add for F4 {
        type Output = F4;
        #[inline(always)]
        fn add(self, o: F4) -> F4 {
            F4(f32x4_add(self.0, o.0))
        }
    }
    impl Sub for F4 {
        type Output = F4;
        #[inline(always)]
        fn sub(self, o: F4) -> F4 {
            F4(f32x4_sub(self.0, o.0))
        }
    }
    impl Mul for F4 {
        type Output = F4;
        #[inline(always)]
        fn mul(self, o: F4) -> F4 {
            F4(f32x4_mul(self.0, o.0))
        }
    }
    impl Div for F4 {
        type Output = F4;
        #[inline(always)]
        fn div(self, o: F4) -> F4 {
            F4(f32x4_div(self.0, o.0))
        }
    }
}

#[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
mod imp {
    use super::*;

    #[derive(Clone, Copy, Debug)]
    pub struct F4([f32; 4]);

    impl F4 {
        #[inline(always)]
        pub fn new(a: f32, b: f32, c: f32, d: f32) -> Self {
            F4([a, b, c, d])
        }
        #[inline(always)]
        pub fn splat(x: f32) -> Self {
            F4([x; 4])
        }
        #[inline(always)]
        pub fn to_array(self) -> [f32; 4] {
            self.0
        }
        #[inline(always)]
        pub fn lane3(self) -> f32 {
            self.0[3]
        }
        /// `[x, self[0], self[1], self[2]]`: every lane moves up one, `x` comes in.
        #[inline(always)]
        pub fn shift_in(self, x: f32) -> Self {
            F4([x, self.0[0], self.0[1], self.0[2]])
        }
        /// Each lane rounded down (wraps oscillator phases).
        #[inline(always)]
        pub fn floor(self) -> Self {
            F4(self.0.map(f32::floor))
        }
        /// Each lane's square root (one instruction).
        #[inline(always)]
        pub fn sqrt(self) -> Self {
            F4(self.0.map(f32::sqrt))
        }
        /// Each lane's magnitude.
        #[inline(always)]
        pub fn abs(self) -> Self {
            F4(self.0.map(f32::abs))
        }
        /// The smaller of each pair of lanes (`pmin`: `self` when either is NaN).
        #[inline(always)]
        pub fn min(self, o: Self) -> Self {
            self.zip(o, |a, b| if b < a { b } else { a })
        }
        /// The larger of each pair of lanes (`pmax`: `self` when either is NaN).
        #[inline(always)]
        pub fn max(self, o: Self) -> Self {
            self.zip(o, |a, b| if a < b { b } else { a })
        }
        #[inline(always)]
        fn zip(self, o: Self, f: impl Fn(f32, f32) -> f32) -> Self {
            F4([0, 1, 2, 3].map(|i| f(self.0[i], o.0[i])))
        }
    }

    impl Add for F4 {
        type Output = F4;
        #[inline(always)]
        fn add(self, o: F4) -> F4 {
            self.zip(o, |a, b| a + b)
        }
    }
    impl Sub for F4 {
        type Output = F4;
        #[inline(always)]
        fn sub(self, o: F4) -> F4 {
            self.zip(o, |a, b| a - b)
        }
    }
    impl Mul for F4 {
        type Output = F4;
        #[inline(always)]
        fn mul(self, o: F4) -> F4 {
            self.zip(o, |a, b| a * b)
        }
    }
    impl Div for F4 {
        type Output = F4;
        #[inline(always)]
        fn div(self, o: F4) -> F4 {
            self.zip(o, |a, b| a / b)
        }
    }
}

pub use imp::F4;

impl Default for F4 {
    fn default() -> Self {
        F4::splat(0.0)
    }
}

impl From<[f32; 4]> for F4 {
    fn from(a: [f32; 4]) -> Self {
        F4::new(a[0], a[1], a[2], a[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_and_shift() {
        let a = F4::new(1.0, 2.0, 3.0, 4.0);
        let b = (a * F4::splat(2.0) - F4::splat(1.0)) / F4::splat(1.0);
        assert_eq!(b.to_array(), [1.0, 3.0, 5.0, 7.0]);
        assert_eq!(a.shift_in(9.0).to_array(), [9.0, 1.0, 2.0, 3.0]);
        assert_eq!(a.lane3(), 4.0);
    }

    #[test]
    fn sqrt_abs_min_max() {
        let a = F4::new(4.0, -9.0, 0.0, 2.25);
        let b = F4::new(1.0, 1.0, -1.0, 3.0);
        assert_eq!(a.abs().sqrt().to_array(), [2.0, 3.0, 0.0, 1.5]);
        assert_eq!(a.min(b).to_array(), [1.0, -9.0, -1.0, 2.25]);
        assert_eq!(a.max(b).to_array(), [4.0, 1.0, 0.0, 3.0]);
        // pmin/pmax keep the first operand when the other is NaN.
        let nan = F4::splat(f32::NAN);
        assert_eq!(a.min(nan).to_array()[0], 4.0);
        assert_eq!(a.max(nan).to_array()[0], 4.0);
    }
}
