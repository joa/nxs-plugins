//! 2:1 decimation with a linear-phase halfband FIR.
//!
//! Oscillators and nonlinearities that run at twice the sample rate produce content
//! between the output's Nyquist frequency and their own. Before every second sample is
//! dropped, that band must be removed, or it folds straight back into the audible
//! range. A halfband low-pass is centred on the output Nyquist, so every other tap is
//! zero and half the multiplications vanish:
//!
//! ```text
//!   gain │‾‾‾‾‾‾‾‾‾‾╲            pass band: 0 .. 20 kHz (at a 48 kHz output)
//!        │           ╲           stop band: from 28 kHz, ≥ 100 dB down
//!        │            ╲______
//!        └──────────┬──┼──┬───── Hz (at 96 kHz)
//!                  20  24  28
//! ```
//!
//! The taps are a Kaiser-windowed sinc (Kaiser, "Nonrecursive digital filter design
//! using the I0-sinh window function", ISCAS 1974), with the length and β from
//! Kaiser's design formulas for 100 dB of stop-band attenuation and a 20..28 kHz
//! transition at 96 kHz: β = 0.1102·(A − 8.7) and N ≈ (A − 8)/(2.285·Δω).
//! Delay: `(TAPS − 1)/2` input samples, i.e. 19.5 output samples.

/// Filter length. N = 4K + 3, the shape for which a halfband's end taps are non-zero.
pub const TAPS: usize = 79;
const HALF: usize = (TAPS - 1) / 2;
/// Interpolating then decimating delays by this many high-rate samples (77): 39 for
/// the interpolator, 39 for the decimator, less the one its output index skips.
/// Half of it, 38.5, at the low rate.
pub const ROUND_TRIP_DELAY: usize = 2 * HALF - 1;
/// The non-zero taps either side of the centre: offsets 1, 3, 5, ..., HALF.
const PAIRS: usize = HALF.div_ceil(2);

/// Halfband taps for odd offsets 1, 3, ..., HALF from the centre. The centre is 0.5.
pub fn design() -> [f32; PAIRS] {
    let attenuation = 100.0_f64;
    let beta = 0.1102 * (attenuation - 8.7);
    let i0 = |x: f64| {
        // Bessel I0 by its power series; converges fast for the β used here.
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += term;
            k += 1.0;
        }
        sum
    };
    let mut taps = [0.0_f32; PAIRS];
    for (i, tap) in taps.iter_mut().enumerate() {
        let n = (2 * i + 1) as f64;
        let sinc = (std::f64::consts::PI * n / 2.0).sin() / (std::f64::consts::PI * n);
        let r = n / HALF as f64;
        let window = i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta);
        *tap = (sinc * window) as f32;
    }
    taps
}

/// One channel of 2:1 decimation.
#[derive(Clone, Debug)]
pub struct Decimator {
    taps: [f32; PAIRS],
    /// The last TAPS inputs, written twice (at `pos` and `pos + TAPS`) so any window
    /// of TAPS samples is contiguous: no wrap-around inside the inner loop.
    history: [f32; 2 * TAPS],
    pos: usize,
}

impl Default for Decimator {
    fn default() -> Self {
        Self::new()
    }
}

impl Decimator {
    pub fn new() -> Self {
        Self {
            taps: design(),
            history: [0.0; 2 * TAPS],
            pos: 0,
        }
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.history[self.pos] = x;
        self.history[self.pos + TAPS] = x;
        self.pos = if self.pos + 1 == TAPS {
            0
        } else {
            self.pos + 1
        };
    }

    /// Takes two consecutive samples at the high rate, returns one at the low rate.
    #[inline]
    pub fn process(&mut self, first: f32, second: f32) -> f32 {
        self.push(first);
        self.push(second);
        // The window, oldest first: w[0] is TAPS samples back, w[TAPS − 1] the newest.
        let w = &self.history[self.pos..self.pos + TAPS];
        let mut sum = 0.5 * w[HALF];
        for (i, &tap) in self.taps.iter().enumerate() {
            let offset = 2 * i + 1;
            sum += tap * (w[HALF - offset] + w[HALF + offset]);
        }
        sum
    }

    pub fn reset(&mut self) {
        self.history = [0.0; 2 * TAPS];
        self.pos = 0;
    }
}

/// One channel of 1:2 interpolation with the same halfband filter.
///
/// Zero-stuffing and filtering with gain 2 splits into two phases: the odd outputs
/// are the input delayed (only the centre tap meets a non-zero sample), the even
/// outputs are the filter's non-zero side taps. Delay: 19.5 input samples;
/// interpolating then decimating delays by 38.5 samples at the low rate.
#[derive(Clone, Debug)]
pub struct Interpolator {
    taps: [f32; PAIRS],
    /// The last PAIRS·2 inputs, written twice so any window is contiguous.
    history: [f32; 4 * PAIRS],
    pos: usize,
}

impl Default for Interpolator {
    fn default() -> Self {
        Self::new()
    }
}

impl Interpolator {
    const LEN: usize = 2 * PAIRS;

    pub fn new() -> Self {
        Self {
            taps: design(),
            history: [0.0; 4 * PAIRS],
            pos: 0,
        }
    }

    /// Takes one sample at the low rate, returns two at the high rate.
    #[inline]
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        self.history[self.pos] = x;
        self.history[self.pos + Self::LEN] = x;
        self.pos = (self.pos + 1) % Self::LEN;
        // w[LEN − 1] is the newest input, w[LEN − 1 − d] is d samples back.
        let w = &self.history[self.pos..self.pos + Self::LEN];
        let back = |d: usize| w[Self::LEN - 1 - d];
        // With m the newest index: y[2m] = 2·Σ taps[i]·(x[m−19+i] + x[m−20−i]),
        // y[2m+1] = x[m−19]. Offsets from the newest sample: 19 − i and 20 + i.
        let half = PAIRS - 1; // 19
        let mut even = 0.0;
        for (i, &tap) in self.taps.iter().enumerate() {
            even += tap * (back(half - i) + back(half + 1 + i));
        }
        (2.0 * even, back(half))
    }

    pub fn reset(&mut self) {
        self.history = [0.0; 4 * PAIRS];
        self.pos = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Magnitude response in dB at `hz` for a 96 kHz input.
    fn response_db(hz: f64) -> f64 {
        let taps = design();
        let w = 2.0 * PI * hz / 96000.0;
        let mut h = 0.5;
        for (i, &tap) in taps.iter().enumerate() {
            h += 2.0 * tap as f64 * (w * (2 * i + 1) as f64).cos();
        }
        20.0 * h.abs().max(1e-20).log10()
    }

    #[test]
    fn passes_the_audio_band_and_stops_above_28_khz() {
        for hz in [20.0, 1000.0, 10000.0, 18000.0, 20000.0] {
            assert!(
                response_db(hz).abs() < 0.01,
                "{hz} Hz: {} dB",
                response_db(hz)
            );
        }
        let mut worst = f64::NEG_INFINITY;
        for i in 0..=2000 {
            let hz = 28000.0 + 20000.0 * i as f64 / 2000.0;
            worst = worst.max(response_db(hz));
        }
        assert!(worst < -100.0, "stop band {worst} dB");
    }

    #[test]
    fn a_sine_passes_at_unit_gain_after_the_delay() {
        let mut d = Decimator::new();
        let hz = 3000.0;
        let x = |n: usize| (2.0 * PI * hz * n as f64 / 96000.0).sin() as f32;
        let out: Vec<f32> = (0..2000)
            .map(|i| d.process(x(2 * i), x(2 * i + 1)))
            .collect();
        // Output n corresponds to input 2n + 1 − 39.
        for (n, &y) in out.iter().enumerate().skip(100) {
            let expected = x(2 * n + 1 - HALF);
            assert!((y - expected).abs() < 1e-4, "{n}: {} vs {expected}", y);
        }
    }

    #[test]
    fn interpolating_then_decimating_is_a_pure_delay_of_38_and_a_half_samples() {
        // Interpolation delays by 39 high-rate samples, decimation by 39 more minus
        // the one its output index skips: 77 high-rate samples, 38.5 at the low rate.
        let (mut up, mut down) = (Interpolator::new(), Decimator::new());
        let x = |t: f64| (2.0 * PI * 5000.0 * t / 48000.0).sin() as f32;
        let out: Vec<f32> = (0..4000)
            .map(|n| {
                let (a, b) = up.process(x(n as f64));
                down.process(a, b)
            })
            .collect();
        for (n, &y) in out.iter().enumerate().skip(200) {
            let expected = x(n as f64 - 38.5);
            assert!((y - expected).abs() < 1e-4, "{n}: {y} vs {expected}");
        }
    }
}
