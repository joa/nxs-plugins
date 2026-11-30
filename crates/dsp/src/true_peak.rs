//! True peak: the highest level of the continuous waveform the samples describe.
//!
//! A DAC doesn't output the samples; it outputs the smooth band-limited curve through
//! them, and that curve can rise above every sample between two of them:
//!
//! ```text
//!        ·  ╭─╮  ·         · = samples, all at or below 0 dBFS
//!       ·  ╱   ╲  ·        ╭╮ = the reconstructed wave, which peaks above them
//!      · ╱       ╲ ·
//! ```
//!
//! ITU-R BS.1770 Annex 2 estimates it by upsampling 4× and taking the largest
//! magnitude. This upsampler is a polyphase windowed sinc: 32 input samples per
//! output point, Kaiser β = 8. Phase 0 lands exactly on the input sample (the sinc
//! is 0 at every other integer), so the reading is never below the sample peak.
//! Phases 1–3 interpolate the points a quarter, a half and three quarters of the way
//! to the next sample.
//!
//! The reading lags the input by [`DELAY`] samples. Accuracy is checked against EBU
//! Tech 3341 cases 15–23 in `nxs-analysis`.

/// Taps per phase of the meter's kernel. It spans 32 input samples.
pub const TAPS: usize = 32;
/// Input samples between a sample arriving and the meter's reading of the stretch
/// after it.
pub const DELAY: usize = TAPS / 2;
const PHASES: usize = 4;

/// Polyphase windowed-sinc kernel: `taps` per phase, Kaiser β = 8.
fn kernel(taps: usize) -> Vec<[f32; PHASES]> {
    let beta = 8.0_f64;
    let i0 = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += term;
            k += 1.0;
        }
        sum
    };
    let half = (taps / 2) as f64;
    let mut out = vec![[0.0_f32; PHASES]; taps];
    for phase in 0..PHASES {
        let mut values = vec![0.0_f64; taps];
        for (d, value) in values.iter_mut().enumerate() {
            // Tap d multiplies the sample d steps back from the newest. The point
            // being estimated sits taps/2 − phase/4 samples back.
            let t = d as f64 - half + phase as f64 / PHASES as f64;
            let sinc = if t == 0.0 {
                1.0
            } else {
                (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t)
            };
            let r = t / (half + 1.0);
            *value = sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta);
        }
        // Unit gain at DC for every phase, so a constant reads as itself.
        let sum: f64 = values.iter().sum();
        for (row, value) in out.iter_mut().zip(&values) {
            row[phase] = (value / sum) as f32;
        }
    }
    out
}

/// A streaming 4× true-peak detector for one channel.
///
/// [`TruePeak::new`] is the meter: 32 taps per phase, the plain maximum of the four
/// points, as BS.1770 Annex 2 describes (and ffmpeg's ebur128 does). Measured
/// against exact interpolation (`nxs-analysis` example `true_peak_error`), it reads
/// up to 0.17 dB low on a 12 kHz sine (the crest falls between the 4× points) and
/// up to 0.26 dB low on noise band-limited to 20 kHz: within EBU's −0.4 dB.
///
/// [`TruePeak::precise`] is for limiting, where a low reading becomes an over: 64
/// taps per phase (flatter up to Nyquist) and a parabola through the 4× points
/// around each crest, which recovers the crest between them.
#[derive(Clone, Debug)]
pub struct TruePeak {
    /// taps[d][phase]: the weight of the sample d steps back for each phase.
    taps: Vec<[f32; PHASES]>,
    /// The last `len` inputs, written twice so any window is contiguous.
    history: Vec<f32>,
    pos: usize,
    len: usize,
    refine: bool,
    /// The last two magnitudes of the 4× stream, oldest first.
    previous: [f32; 2],
}

impl Default for TruePeak {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeak {
    /// The meter (BS.1770 style).
    pub fn new() -> Self {
        Self::build(TAPS, false)
    }

    /// The limiter's detector: longer kernel, crests refined. Reads the stretch after
    /// the sample [`PRECISE_DELAY`] steps back, one 4× point later than that.
    pub fn precise() -> Self {
        Self::build(PRECISE_TAPS, true)
    }

    fn build(len: usize, refine: bool) -> Self {
        Self {
            taps: kernel(len),
            history: vec![0.0; 2 * len],
            pos: 0,
            len,
            refine,
            previous: [0.0; 2],
        }
    }

    /// Takes the next sample and returns the largest magnitude of the four points
    /// that start at the sample `taps/2` steps back (refined, for `precise`).
    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let len = self.len;
        self.history[self.pos] = x;
        self.history[self.pos + len] = x;
        self.pos = (self.pos + 1) % len;
        // Newest last: window[len − 1] is x, window[len − 1 − d] is d steps back.
        let window = &self.history[self.pos..self.pos + len];
        let mut points = [0.0_f32; PHASES];
        for (d, weights) in self.taps.iter().enumerate() {
            let v = window[len - 1 - d];
            for (p, w) in points.iter_mut().zip(weights) {
                *p += w * v;
            }
        }
        let mut peak = 0.0_f32;
        for p in points {
            let a = p.abs();
            peak = peak.max(a);
            if self.refine {
                // A crest at the middle of the last three points: the vertex of the
                // parabola through them (on magnitudes) is where it really peaks.
                let [y0, y1] = self.previous;
                if y1 >= y0 && y1 >= a {
                    let curvature = y0 - 2.0 * y1 + a;
                    if curvature < 0.0 {
                        peak = peak.max(y1 - 0.125 * (y0 - a) * (y0 - a) / curvature);
                    }
                }
                self.previous = [y1, a];
            }
        }
        peak
    }

    pub fn reset(&mut self) {
        self.history.fill(0.0);
        self.pos = 0;
        self.previous = [0.0; 2];
    }
}

/// Taps per phase of the precise detector.
pub const PRECISE_TAPS: usize = 64;
/// Its delay, as [`DELAY`] is the meter's.
pub const PRECISE_DELAY: usize = PRECISE_TAPS / 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_zero_is_the_sample_itself() {
        let taps = kernel(TAPS);
        for (d, weights) in taps.iter().enumerate() {
            let expected = if d == DELAY { 1.0 } else { 0.0 };
            assert!(
                (weights[0] - expected).abs() < 1e-7,
                "tap {d}: {}",
                weights[0]
            );
        }
    }

    #[test]
    fn finds_the_peak_between_samples() {
        // A sine at fs/4 with 45° phase: samples at ±0.707, the wave at ±1.
        let mut tp = TruePeak::new();
        let mut peak = 0.0_f32;
        for n in 0..4800 {
            let x = (std::f64::consts::FRAC_PI_2 * n as f64 + std::f64::consts::FRAC_PI_4).sin();
            let reading = tp.tick(x as f32);
            // Skip the onset: switching a sine on abruptly rings (Gibbs).
            if n > 4 * TAPS {
                peak = peak.max(reading);
            }
        }
        assert!((peak - 1.0).abs() < 0.01, "{peak}");
    }

    #[test]
    fn readings_lag_by_their_delay() {
        for (mut tp, delay) in [
            (TruePeak::new(), DELAY),
            (TruePeak::precise(), PRECISE_DELAY),
        ] {
            let readings: Vec<f32> = (0..200)
                .map(|n| tp.tick(if n == 50 { 1.0 } else { 0.0 }))
                .collect();
            let loudest = (0..readings.len())
                .max_by(|&a, &b| readings[a].total_cmp(&readings[b]))
                .unwrap();
            eprintln!(
                "delay {delay}: loudest reading at {} ({}), around: {:?}",
                loudest,
                readings[loudest],
                &readings[loudest - 2..loudest + 3]
            );
            assert_eq!(loudest, 50 + delay);
        }
    }
}
