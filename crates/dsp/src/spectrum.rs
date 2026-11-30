//! Long-term average spectrum of mid and side, in 1/3-octave bands, relative to
//! loudness. This is the one definition the genre tables (tools/genre-tables/ltas.py)
//! and the plugin both use, so "target − input" compares like with like. A test
//! checks both against a fixture.
//!
//! Definition ("ltas-1"):
//!
//! ```text
//! mid = (L + R)/2, side = (L − R)/2
//! frames of N samples (8192 up to 50 kHz, 16384 up to 100 kHz, 32768 above),
//!   periodic Hann window, hop N/2
//! bin power   P_k = 2·|X_k|² / (N·Σw²)            k = 1 .. N/2 − 1
//!             (a white noise of variance σ² gives Σ P_k = σ²)
//! band power  Σ_k P_k · overlap(bin k, band)      bin k spans (k ± ½)·fs/N;
//!             bands: 31 ISO 1/3-octaves, centres 1000·2^(i/3), i = −17 .. 13,
//!             edges at centre·2^(±1/6)
//! K power     Σ_k 2·|K(f_k)|²·(P_mid,k + P_side,k)   (= K-weighted L² + R²)
//! frames whose K power is below −70 LUFS are skipped (silence)
//! value       10·log10(mean band power / mean K power)   dB re loudness
//! ```
//!
//! Averaging power over frames and dividing by the K-weighted total makes each value
//! "how loud this band is relative to the whole", independent of the level: the same
//! master at −8 or −14 LUFS has the same spectrum. The genre tables average over a
//! whole clip; the plugin averages exponentially (see [`LongTermSpectrum`]).

use crate::fft::fft;
use crate::loudness::{KWeighting, lufs_to_power};

/// Number of 1/3-octave bands, 20 Hz to 20 kHz.
pub const BANDS: usize = 31;

/// Centre frequency of band `i`, Hz.
pub fn band_centre(i: usize) -> f64 {
    1000.0 * 2f64.powf((i as f64 - 17.0) / 3.0)
}

/// FFT size for a sample rate: about 170 ms of audio, a power of two.
pub fn frame_size(sample_rate: f64) -> usize {
    if sample_rate <= 50000.0 {
        8192
    } else if sample_rate <= 100000.0 {
        16384
    } else {
        32768
    }
}

/// One band's bins: from `first`, with a weight per bin.
struct BandBins {
    first: usize,
    weights: Vec<f64>,
}

/// One frame's analysis.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub mid: [f64; BANDS],
    pub side: [f64; BANDS],
    pub k_power: f64,
}

/// Cuts stereo audio into frames and measures each one's band powers.
///
/// Allocates in `new` only. Each completed frame costs one complex FFT of size N
/// (mid and side share it: mid in the real part, side in the imaginary part).
pub struct BandAnalyzer {
    n: usize,
    window: Vec<f64>,
    norm: f64,
    /// The last N mid and side samples, oldest first after `pos`.
    mid: Vec<f32>,
    side: Vec<f32>,
    pos: usize,
    /// Samples until the next frame is due.
    countdown: usize,
    re: Vec<f64>,
    im: Vec<f64>,
    bands: Vec<BandBins>,
    k_gain: Vec<f64>,
}

impl BandAnalyzer {
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate as f64;
        let n = frame_size(sample_rate);
        let window: Vec<f64> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos())
            .collect();
        let sum_sq: f64 = window.iter().map(|w| w * w).sum();
        let bin_hz = sample_rate / n as f64;
        let bands = (0..BANDS)
            .map(|b| {
                let c = band_centre(b);
                let (lo, hi) = (
                    c * 2f64.powf(-1.0 / 6.0),
                    (c * 2f64.powf(1.0 / 6.0)).min(sample_rate / 2.0),
                );
                let first = ((lo / bin_hz - 0.5).floor().max(1.0)) as usize;
                let last = ((hi / bin_hz + 0.5).ceil() as usize).min(n / 2 - 1);
                let weights = (first..=last)
                    .map(|k| {
                        let (a, z) = ((k as f64 - 0.5) * bin_hz, (k as f64 + 0.5) * bin_hz);
                        ((z.min(hi) - a.max(lo)) / bin_hz).max(0.0)
                    })
                    .collect();
                BandBins { first, weights }
            })
            .collect();
        let k = KWeighting::new(sample_rate);
        let k_gain = (0..n / 2)
            .map(|i| k.power_gain(i as f64 * bin_hz, sample_rate))
            .collect();
        Self {
            n,
            window,
            norm: 2.0 / (n as f64 * sum_sq),
            mid: vec![0.0; n],
            side: vec![0.0; n],
            pos: 0,
            countdown: n,
            re: vec![0.0; n],
            im: vec![0.0; n],
            bands,
            k_gain,
        }
    }

    /// Hop between frames, samples.
    pub fn hop(&self) -> usize {
        self.n / 2
    }

    /// Feeds one stereo sample; returns a frame when one completes.
    #[inline]
    pub fn push(&mut self, left: f32, right: f32) -> Option<Frame> {
        self.mid[self.pos] = 0.5 * (left + right);
        self.side[self.pos] = 0.5 * (left - right);
        self.pos = (self.pos + 1) % self.n;
        self.countdown -= 1;
        if self.countdown > 0 {
            return None;
        }
        self.countdown = self.n / 2;
        Some(self.analyse())
    }

    fn analyse(&mut self) -> Frame {
        let n = self.n;
        for i in 0..n {
            let at = (self.pos + i) % n;
            self.re[i] = self.mid[at] as f64 * self.window[i];
            self.im[i] = self.side[at] as f64 * self.window[i];
        }
        fft(&mut self.re, &mut self.im);
        // Z = M + jS. For real m, s: M_k = (Z_k + conj Z_{N−k})/2,
        // S_k = (Z_k − conj Z_{N−k})/(2j).
        let mut frame = Frame {
            mid: [0.0; BANDS],
            side: [0.0; BANDS],
            k_power: 0.0,
        };
        let bin = |re: &[f64], im: &[f64], k: usize| {
            let (zr, zi, wr, wi) = (re[k], im[k], re[n - k], -im[n - k]);
            let (mr, mi) = (0.5 * (zr + wr), 0.5 * (zi + wi));
            let (sr, si) = (0.5 * (zi - wi), -0.5 * (zr - wr));
            (mr * mr + mi * mi, sr * sr + si * si)
        };
        for k in 1..n / 2 {
            let (pm, ps) = bin(&self.re, &self.im, k);
            frame.k_power += 2.0 * self.k_gain[k] * (pm + ps) * self.norm;
        }
        for (b, band) in self.bands.iter().enumerate() {
            let (mut m, mut s) = (0.0, 0.0);
            for (j, &w) in band.weights.iter().enumerate() {
                let (pm, ps) = bin(&self.re, &self.im, band.first + j);
                m += w * pm;
                s += w * ps;
            }
            frame.mid[b] = m * self.norm;
            frame.side[b] = s * self.norm;
        }
        frame
    }

    pub fn reset(&mut self) {
        self.mid.fill(0.0);
        self.side.fill(0.0);
        self.pos = 0;
        self.countdown = self.n;
    }
}

/// Whether a frame is loud enough to count (above −70 LUFS).
pub fn audible(frame: &Frame) -> bool {
    frame.k_power > lufs_to_power(-70.0)
}

/// Exponential average of frames, giving the "ltas-1" values in dB.
#[derive(Clone, Debug)]
pub struct LongTermSpectrum {
    mid: [f64; BANDS],
    side: [f64; BANDS],
    k_power: f64,
    /// How much of the average is real data rather than the empty start, 0..1.
    pub confidence: f64,
}

impl Default for LongTermSpectrum {
    fn default() -> Self {
        Self {
            mid: [0.0; BANDS],
            side: [0.0; BANDS],
            k_power: 0.0,
            confidence: 0.0,
        }
    }
}

impl LongTermSpectrum {
    /// Folds in a frame with weight `alpha` (0..1). Silent frames are ignored.
    pub fn add(&mut self, frame: &Frame, alpha: f64) {
        if !audible(frame) {
            return;
        }
        for b in 0..BANDS {
            self.mid[b] += alpha * (frame.mid[b] - self.mid[b]);
            self.side[b] += alpha * (frame.side[b] - self.side[b]);
        }
        self.k_power += alpha * (frame.k_power - self.k_power);
        self.confidence += alpha * (1.0 - self.confidence);
    }

    /// Mid and side values, dB re loudness. Before any data, −100 dB everywhere.
    pub fn values(&self, mid: &mut [f32; BANDS], side: &mut [f32; BANDS]) {
        let k = self.k_power.max(1e-30);
        for b in 0..BANDS {
            mid[b] = (10.0 * (self.mid[b] / k).max(1e-10).log10()) as f32;
            side[b] = (10.0 * (self.side[b] / k).max(1e-10).log10()) as f32;
        }
    }

    /// Replaces the average with stored values (dB re loudness), as if learned.
    pub fn restore(&mut self, mid: &[f32; BANDS], side: &[f32; BANDS]) {
        self.k_power = 1.0;
        for b in 0..BANDS {
            self.mid[b] = 10f64.powf(mid[b] as f64 / 10.0);
            self.side[b] = 10f64.powf(side[b] as f64 / 10.0);
        }
        self.confidence = 1.0;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_noise_band_powers_follow_bandwidth() {
        // White noise: power per band ∝ bandwidth, so each band is 1 dB (a third of
        // an octave in 10·log10 2 ≈ 3 dB per octave) above the one below.
        let mut a = BandAnalyzer::new(48000.0);
        let mut lt = LongTermSpectrum::default();
        let mut state = 12345u32;
        let mut noise = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let mut frames = 0.0;
        for _ in 0..48000 * 60 {
            let (l, r) = (noise(), noise());
            if let Some(f) = a.push(l, r) {
                // A plain mean over all frames: weight 1/k for the k-th.
                frames += 1.0;
                lt.add(&f, 1.0 / frames);
            }
        }
        let (mut mid, mut side) = ([0.0; BANDS], [0.0; BANDS]);
        lt.values(&mut mid, &mut side);
        for b in 12..28 {
            let step = mid[b + 1] - mid[b];
            assert!((step - 1.0).abs() < 0.25, "band {b}: step {step}");
            // Independent channels: mid and side carry equal power.
            assert!(
                (mid[b] - side[b]).abs() < 0.5,
                "band {b}: {} vs {}",
                mid[b],
                side[b]
            );
        }
    }

    #[test]
    fn a_sine_lands_in_its_band_with_its_power() {
        let mut a = BandAnalyzer::new(48000.0);
        let mut last = None;
        for n in 0..48000 {
            let x = (2.0 * std::f64::consts::PI * 1000.0 * n as f64 / 48000.0).sin() as f32;
            if let Some(f) = a.push(x, x) {
                last = Some(f);
            }
        }
        let f = last.unwrap();
        // Band 17 is 1 kHz. Mid = the sine, power ½; side silent.
        assert!(
            (10.0 * (f.mid[17] / 0.5).log10()).abs() < 0.1,
            "{}",
            f.mid[17]
        );
        assert!(f.side[17] < 1e-12);
    }

    /// tools/genre-tables/ltas.py computes the same analysis in numpy; its output on
    /// a deterministic signal is committed as `ltas-1.fixture`. If either side
    /// changes alone, the genre tables and the plugin stop measuring the same thing.
    #[test]
    fn matches_the_python_fixture() {
        let fixture = include_str!("ltas-1.fixture");
        let row = |name: &str| -> Vec<f32> {
            let line = fixture
                .lines()
                .find(|l| l.starts_with(name))
                .expect("fixture row");
            line.split_whitespace()
                .skip(1)
                .map(|v| v.parse().unwrap())
                .collect()
        };
        let (want_mid, want_side) = (row("mid "), row("side "));

        // fixture_signal() in ltas.py: LCG noise (nxs_analysis::noise_signal) plus sines.
        let noise = |seed: u32, len: usize| {
            let mut state = seed.wrapping_mul(2654435761).wrapping_add(1);
            (0..len)
                .map(move |_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 8) as f64 / (1 << 24) as f64 - 0.5
                })
                .collect::<Vec<f64>>()
        };
        let (rate, len) = (48000.0, 48000 * 6);
        let (n1, n2) = (noise(1, len), noise(2, len));
        let mut analyzer = BandAnalyzer::new(rate as f32);
        let mut lt = LongTermSpectrum::default();
        let mut frames = 0.0;
        for i in 0..len {
            let t = i as f64 / rate;
            let tone = 0.3 * (2.0 * std::f64::consts::PI * 997.0 * t).sin();
            let left = (n1[i] + tone) as f32;
            let right =
                (0.5 * n2[i] + tone + 0.2 * (2.0 * std::f64::consts::PI * 60.0 * t).sin()) as f32;
            if let Some(f) = analyzer.push(left, right) {
                frames += 1.0;
                lt.add(&f, 1.0 / frames);
            }
        }
        let (mut mid, mut side) = ([0.0; BANDS], [0.0; BANDS]);
        lt.values(&mut mid, &mut side);
        for b in 0..BANDS {
            assert!(
                (mid[b] - want_mid[b]).abs() < 0.01,
                "mid band {b}: {} vs {}",
                mid[b],
                want_mid[b]
            );
            assert!(
                (side[b] - want_side[b]).abs() < 0.01,
                "side band {b}: {} vs {}",
                side[b],
                want_side[b]
            );
        }
    }
}
