//! The arithmetic the engine is built on, in two versions.
//!
//! [`Fast`] is what the plugin runs: the f32 real FFT with SIMD butterflies and the
//! polynomial atan2 and sine/cosine of `nxs_dsp`. [`Reference`] is the plain version
//! the measurements compare it with (design §14 P1): the f64 radix-2 FFT and `libm`
//! trigonometry, rounded to f32 only at the end. Everything else in the engine is the
//! same code for both, so their difference is the fast arithmetic's error alone.

use nxs_dsp::fft;
use nxs_dsp::phase;
use nxs_dsp::rfft::RealFft;

pub trait Kernels {
    fn new(n: usize) -> Self;
    /// N real samples to N/2 + 1 bins, unscaled.
    fn forward(&mut self, x: &[f32], re: &mut [f32], im: &mut [f32]);
    /// N/2 + 1 bins to N samples, scaled by 1/N.
    fn inverse(&mut self, re: &[f32], im: &[f32], x: &mut [f32]);
    fn atan2(y: f32, x: f32) -> f32;
    fn sin_cos(theta: f32) -> (f32, f32);
}

pub struct Fast(RealFft);

impl Kernels for Fast {
    fn new(n: usize) -> Self {
        Fast(RealFft::new(n))
    }
    #[inline]
    fn forward(&mut self, x: &[f32], re: &mut [f32], im: &mut [f32]) {
        self.0.forward(x, re, im);
    }
    #[inline]
    fn inverse(&mut self, re: &[f32], im: &[f32], x: &mut [f32]) {
        self.0.inverse(re, im, x);
    }
    #[inline]
    fn atan2(y: f32, x: f32) -> f32 {
        phase::atan2(y, x)
    }
    #[inline]
    fn sin_cos(theta: f32) -> (f32, f32) {
        phase::sin_cos(theta)
    }
}

pub struct Reference {
    re: Vec<f64>,
    im: Vec<f64>,
}

impl Kernels for Reference {
    fn new(n: usize) -> Self {
        Reference {
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }

    fn forward(&mut self, x: &[f32], re: &mut [f32], im: &mut [f32]) {
        let n = x.len();
        for i in 0..n {
            self.re[i] = x[i] as f64;
            self.im[i] = 0.0;
        }
        fft::fft(&mut self.re, &mut self.im);
        for k in 0..=n / 2 {
            re[k] = self.re[k] as f32;
            im[k] = self.im[k] as f32;
        }
    }

    fn inverse(&mut self, re: &[f32], im: &[f32], x: &mut [f32]) {
        // The full Hermitian spectrum, conjugated: FFT(conj(X)) = N·conj(x), and x is
        // real. DC and Nyquist are taken as real, as the fast inverse takes them.
        let n = x.len();
        for k in 0..n {
            let (r, i) = if k <= n / 2 {
                (re[k] as f64, im[k] as f64)
            } else {
                (re[n - k] as f64, -(im[n - k] as f64))
            };
            let i = if k == 0 || k == n / 2 { 0.0 } else { i };
            self.re[k] = r;
            self.im[k] = -i;
        }
        fft::fft(&mut self.re, &mut self.im);
        for t in 0..n {
            x[t] = (self.re[t] / n as f64) as f32;
        }
    }

    fn atan2(y: f32, x: f32) -> f32 {
        (y as f64).atan2(x as f64) as f32
    }

    fn sin_cos(theta: f32) -> (f32, f32) {
        let (s, c) = (theta as f64).sin_cos();
        (s as f32, c as f32)
    }
}
