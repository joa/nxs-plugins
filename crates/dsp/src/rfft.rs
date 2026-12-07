//! A real FFT for the audio thread: tables built once, no allocation, SIMD butterflies.
//!
//! [`crate::fft::fft`] is the plain f64 version for `new` and for measurements. This
//! one runs in `process`: N real samples become N/2 + 1 bins, and back.
//!
//! ```text
//!   x[0..N] real ──► z[n] = x[2n] + j·x[2n+1]  (N/2 complex points)
//!                ──► complex FFT of N/2        (iterative radix-2, F4 butterflies)
//!                ──► split: X[k] = E[k] + W^k·O[k],  k = 0 … N/2,  W = e^(−2πj/N)
//!                    E[k] = (Z[k] + Z*[N/2−k]) / 2       (spectrum of the even samples)
//!                    O[k] = (Z[k] − Z*[N/2−k]) / 2j      (spectrum of the odd samples)
//! ```
//!
//! Packing the real input into a half-size complex FFT halves the work. The inverse
//! runs the same steps backwards. Every table (bit reversal, twiddles per stage, the
//! split's rotation) is computed in f64 in [`RealFft::new`] and stored as f32, so the
//! only rounding is the f32 arithmetic of the butterflies themselves.

use crate::simd::F4;
use std::f64::consts::PI;

pub struct RealFft {
    n: usize,
    /// Complex points of the inner FFT: N/2.
    m: usize,
    bit_reverse: Box<[u32]>,
    /// Twiddles of every stage, concatenated: the stage whose butterflies are `half`
    /// apart uses entries `half − 1 .. 2·half − 1`, e^(−2πj·k / 2·half).
    twiddle_re: Box<[f32]>,
    twiddle_im: Box<[f32]>,
    /// The split's rotation W^k = e^(−2πj·k/N), k = 0 … N/2.
    split_re: Box<[f32]>,
    split_im: Box<[f32]>,
    /// The inner FFT's working buffers.
    z_re: Box<[f32]>,
    z_im: Box<[f32]>,
}

impl RealFft {
    /// An FFT of `n` real samples; `n` is a power of two, at least 16.
    pub fn new(n: usize) -> Self {
        assert!(
            n.is_power_of_two() && n >= 16,
            "FFT size must be a power of two ≥ 16"
        );
        let m = n / 2;
        let bits = m.trailing_zeros();
        let bit_reverse = (0..m as u32)
            .map(|i| i.reverse_bits() >> (32 - bits))
            .collect();
        let mut twiddle_re = vec![0.0; m - 1];
        let mut twiddle_im = vec![0.0; m - 1];
        let mut half = 1;
        while half < m {
            for k in 0..half {
                let angle = -PI * k as f64 / half as f64;
                twiddle_re[half - 1 + k] = angle.cos() as f32;
                twiddle_im[half - 1 + k] = angle.sin() as f32;
            }
            half *= 2;
        }
        let (split_re, split_im) = (0..=m)
            .map(|k| {
                let angle = -2.0 * PI * k as f64 / n as f64;
                (angle.cos() as f32, angle.sin() as f32)
            })
            .unzip::<f32, f32, Vec<f32>, Vec<f32>>();
        Self {
            n,
            m,
            bit_reverse,
            twiddle_re: twiddle_re.into(),
            twiddle_im: twiddle_im.into(),
            split_re: split_re.into(),
            split_im: split_im.into(),
            z_re: vec![0.0; m].into(),
            z_im: vec![0.0; m].into(),
        }
    }

    /// The number of real samples, N.
    pub fn len(&self) -> usize {
        self.n
    }

    /// Never true: the size is at least 16.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The number of bins, N/2 + 1 (DC to Nyquist).
    pub fn bins(&self) -> usize {
        self.m + 1
    }

    /// `x` (N samples) to its spectrum: `re` and `im` hold N/2 + 1 bins. Unscaled:
    /// a full-scale cosine on bin k reads N/2 there.
    pub fn forward(&mut self, x: &[f32], re: &mut [f32], im: &mut [f32]) {
        let m = self.m;
        assert!(x.len() == self.n && re.len() > m && im.len() > m);
        for (i, &r) in self.bit_reverse.iter().enumerate() {
            let r = r as usize;
            self.z_re[i] = x[2 * r];
            self.z_im[i] = x[2 * r + 1];
        }
        self.butterflies();
        for k in 0..=m {
            // Z[m] is Z[0]: the inner spectrum is periodic in m.
            let (a_re, a_im) = (self.z_re[k % m], self.z_im[k % m]);
            let (b_re, b_im) = (self.z_re[(m - k) % m], -self.z_im[(m - k) % m]);
            let (e_re, e_im) = (0.5 * (a_re + b_re), 0.5 * (a_im + b_im));
            // (a − b) / 2j = (a − b)·(−j/2)
            let (o_re, o_im) = (0.5 * (a_im - b_im), -0.5 * (a_re - b_re));
            let (w_re, w_im) = (self.split_re[k], self.split_im[k]);
            re[k] = e_re + (w_re * o_re - w_im * o_im);
            im[k] = e_im + (w_re * o_im + w_im * o_re);
        }
    }

    /// The spectrum (N/2 + 1 bins) back to N samples, scaled by 1/N so that
    /// `inverse(forward(x)) = x`. The imaginary parts of DC and Nyquist are ignored,
    /// as they are for any real signal.
    pub fn inverse(&mut self, re: &[f32], im: &[f32], x: &mut [f32]) {
        let m = self.m;
        assert!(x.len() == self.n && re.len() > m && im.len() > m);
        let scale = 1.0 / self.n as f32;
        for k in 0..m {
            let (a_re, a_im) = (re[k], if k == 0 { 0.0 } else { im[k] });
            let (b_re, b_im) = (re[m - k], if k == 0 { 0.0 } else { -im[m - k] });
            let (e_re, e_im) = (a_re + b_re, a_im + b_im);
            // O = (a − b) / W^k = (a − b)·conj(W^k)
            let (d_re, d_im) = (a_re - b_re, a_im - b_im);
            let (w_re, w_im) = (self.split_re[k], -self.split_im[k]);
            let (o_re, o_im) = (d_re * w_re - d_im * w_im, d_re * w_im + d_im * w_re);
            // Z = (E + jO)/2 here, since e and o above skip their halves. The inner
            // inverse is conj(FFT(conj(Z)))/m, and (1/2)·(1/m) = 1/N. The conjugates
            // let the forward butterflies run it.
            let (z_re, z_im) = (e_re - o_im, e_im + o_re);
            let r = self.bit_reverse[k] as usize;
            self.z_re[r] = z_re * scale;
            self.z_im[r] = -z_im * scale;
        }
        self.butterflies();
        for i in 0..m {
            x[2 * i] = self.z_re[i];
            x[2 * i + 1] = -self.z_im[i];
        }
    }

    /// The inner complex FFT on bit-reversed `z`, in place (decimation in time).
    fn butterflies(&mut self) {
        let m = self.m;
        let (re, im) = (&mut self.z_re[..], &mut self.z_im[..]);
        // The first two stages have fewer than four butterflies per group: one
        // radix-4 pass does both. Twiddles there are 1 and −j.
        for s in (0..m).step_by(4) {
            let (a_re, a_im) = (re[s] + re[s + 1], im[s] + im[s + 1]);
            let (b_re, b_im) = (re[s] - re[s + 1], im[s] - im[s + 1]);
            let (c_re, c_im) = (re[s + 2] + re[s + 3], im[s + 2] + im[s + 3]);
            let (d_re, d_im) = (re[s + 2] - re[s + 3], im[s + 2] - im[s + 3]);
            re[s] = a_re + c_re;
            im[s] = a_im + c_im;
            re[s + 2] = a_re - c_re;
            im[s + 2] = a_im - c_im;
            // d·(−j) = (d_im, −d_re)
            re[s + 1] = b_re + d_im;
            im[s + 1] = b_im - d_re;
            re[s + 3] = b_re - d_im;
            im[s + 3] = b_im + d_re;
        }
        let mut half = 4;
        while half < m {
            let (tw_re, tw_im) = (
                &self.twiddle_re[half - 1..2 * half - 1],
                &self.twiddle_im[half - 1..2 * half - 1],
            );
            for start in (0..m).step_by(2 * half) {
                for k in (0..half).step_by(4) {
                    let (a, b) = (start + k, start + k + half);
                    let w_re = load(&tw_re[k..]);
                    let w_im = load(&tw_im[k..]);
                    let (x_re, x_im) = (load(&re[b..]), load(&im[b..]));
                    let t_re = x_re * w_re - x_im * w_im;
                    let t_im = x_re * w_im + x_im * w_re;
                    let (y_re, y_im) = (load(&re[a..]), load(&im[a..]));
                    store(y_re - t_re, &mut re[b..]);
                    store(y_im - t_im, &mut im[b..]);
                    store(y_re + t_re, &mut re[a..]);
                    store(y_im + t_im, &mut im[a..]);
                }
            }
            half *= 2;
        }
    }
}

#[inline(always)]
fn load(s: &[f32]) -> F4 {
    F4::new(s[0], s[1], s[2], s[3])
}

#[inline(always)]
fn store(v: F4, s: &mut [f32]) {
    s[..4].copy_from_slice(&v.to_array());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::Noise;

    /// The DFT by its definition, in f64: X[k] = Σ x[n]·e^(−2πjkn/N).
    fn naive_dft(x: &[f32]) -> (Vec<f64>, Vec<f64>) {
        let n = x.len();
        (0..=n / 2)
            .map(|k| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, &v) in x.iter().enumerate() {
                    // Reduce k·i mod N first, so the angle stays exact.
                    let a = -2.0 * PI * ((k * i) % n) as f64 / n as f64;
                    re += v as f64 * a.cos();
                    im += v as f64 * a.sin();
                }
                (re, im)
            })
            .unzip()
    }

    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut g = Noise::new(seed);
        (0..n).map(|_| g.white()).collect()
    }

    /// U1 (docs/floof/design.md §14): relative RMS error against the naive DFT is
    /// at most 1e-6 (−120 dB), at N = 2048 and 4096.
    #[test]
    fn forward_matches_the_naive_dft() {
        for n in [16, 64, 2048, 4096] {
            let x = noise(n, n as u32);
            let (want_re, want_im) = naive_dft(&x);
            let mut fft = RealFft::new(n);
            let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
            fft.forward(&x, &mut re, &mut im);
            let (mut err, mut power) = (0.0, 0.0);
            for k in 0..=n / 2 {
                err += (re[k] as f64 - want_re[k]).powi(2) + (im[k] as f64 - want_im[k]).powi(2);
                power += want_re[k].powi(2) + want_im[k].powi(2);
            }
            let relative = (err / power).sqrt();
            println!("U1 N = {n}: relative RMS error {relative:.2e}");
            assert!(relative <= 1e-6, "N = {n}: {relative:e}");
        }
    }

    #[test]
    fn inverse_undoes_forward() {
        for n in [16, 2048, 4096] {
            let x = noise(n, 7);
            let mut fft = RealFft::new(n);
            let (mut re, mut im) = (vec![0.0; n / 2 + 1], vec![0.0; n / 2 + 1]);
            fft.forward(&x, &mut re, &mut im);
            let mut y = vec![0.0; n];
            fft.inverse(&re, &im, &mut y);
            let err = x
                .iter()
                .zip(&y)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(err < 1e-5, "N = {n}: {err}");
        }
    }

    #[test]
    fn inverse_matches_the_naive_inverse_dft() {
        // A spectrum that no real signal of this length has exactly (random bins):
        // the inverse must still return Re of the Hermitian extension.
        let n = 64;
        let mut g = Noise::new(3);
        let re: Vec<f32> = (0..=n / 2).map(|_| g.white()).collect();
        let mut im: Vec<f32> = (0..=n / 2).map(|_| g.white()).collect();
        im[0] = 0.0;
        im[n / 2] = 0.0;
        let mut fft = RealFft::new(n);
        let mut y = vec![0.0; n];
        fft.inverse(&re, &im, &mut y);
        for (t, &v) in y.iter().enumerate() {
            let mut want = 0.0;
            for k in 0..n {
                let (r, i) = if k <= n / 2 {
                    (re[k] as f64, im[k] as f64)
                } else {
                    (re[n - k] as f64, -(im[n - k] as f64))
                };
                let a = 2.0 * PI * ((k * t) % n) as f64 / n as f64;
                want += r * a.cos() - i * a.sin();
            }
            want /= n as f64;
            assert!((v as f64 - want).abs() < 1e-5, "t = {t}: {v} vs {want}");
        }
    }
}
