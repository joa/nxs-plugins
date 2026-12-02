//! A recording of the last few seconds, read back at any (fractional) point.
//!
//! [`Capture`] keeps the newest samples of a stereo signal, addressed by an absolute
//! sample index (a counter the caller keeps), and knows which of them it has really
//! recorded: a read outside that range is silence. So clearing it is O(1) (forget the
//! range) and a fresh capture and a cleared one read exactly alike.
//!
//! [`Sinc`] reads between samples with a windowed sinc (polyphase, linearly
//! interpolated between phases). It is for reading at speeds up to 1×, the only ones
//! a tape stop or spin-up plays, so its cutoff stays at the input's Nyquist.
//!
//! ```text
//!   x(p) = Σ_{j = −H+1 … H} x[⌊p⌋ + j] · h(p − ⌊p⌋ − j)     h = sinc · Kaiser, 2H taps
//! ```

/// Half the sinc's length: it reads `HALF` samples on either side.
pub const HALF: usize = 8;
const TAPS: usize = 2 * HALF;
const PHASES: usize = 256;
/// Kaiser β: sidelobes near −80 dB with 16 taps.
const BETA: f64 = 8.0;
/// Cutoff as a share of Nyquist: a little under, so the transition band ends at it.
const CUTOFF: f64 = 0.92;

pub struct Capture {
    left: Box<[f32]>,
    right: Box<[f32]>,
    mask: usize,
    /// Absolute index of the oldest recorded sample, and one past the newest.
    first: u64,
    end: u64,
}

impl Capture {
    /// Room for at least `samples`. Allocates; call from `Plugin::new`.
    pub fn new(samples: usize) -> Self {
        let len = samples.next_power_of_two().max(2 * TAPS);
        Self {
            left: vec![0.0; len].into_boxed_slice(),
            right: vec![0.0; len].into_boxed_slice(),
            mask: len - 1,
            first: 0,
            end: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.mask + 1
    }

    pub fn is_empty(&self) -> bool {
        self.end == self.first
    }

    /// Records the sample with absolute index `at`. Indices must follow each other;
    /// a gap (or a step back) starts a new recording.
    #[inline]
    pub fn push(&mut self, at: u64, sample: [f32; 2]) {
        if at != self.end {
            self.first = at;
        }
        let i = at as usize & self.mask;
        self.left[i] = sample[0];
        self.right[i] = sample[1];
        self.end = at + 1;
        let len = (self.mask + 1) as u64;
        if self.end - self.first > len {
            self.first = self.end - len;
        }
    }

    /// The sample at absolute index `at`, or silence if it isn't recorded.
    #[inline]
    pub fn at(&self, at: i64) -> [f32; 2] {
        if at < self.first as i64 || at >= self.end as i64 {
            return [0.0; 2];
        }
        let i = at as usize & self.mask;
        [self.left[i], self.right[i]]
    }

    /// Forgets everything (O(1)).
    pub fn clear(&mut self) {
        self.first = 0;
        self.end = 0;
    }
}

/// The windowed-sinc table.
pub struct Sinc {
    /// `PHASES + 1` rows of `TAPS` coefficients; row r is for a fraction r / PHASES.
    table: Box<[f32]>,
}

impl Default for Sinc {
    fn default() -> Self {
        Self::new()
    }
}

impl Sinc {
    /// Builds the table. Allocates; call from `Plugin::new`.
    pub fn new() -> Self {
        let mut table = vec![0.0f32; (PHASES + 1) * TAPS];
        for r in 0..=PHASES {
            let frac = r as f64 / PHASES as f64;
            let row = &mut table[r * TAPS..(r + 1) * TAPS];
            let mut sum = 0.0;
            for (n, c) in row.iter_mut().enumerate() {
                // Tap n reads x[⌊p⌋ + n − HALF + 1], at distance d from p.
                let d = n as f64 - (HALF as f64 - 1.0) - frac;
                let x = core::f64::consts::PI * CUTOFF * d;
                let sinc = if x.abs() < 1e-12 { 1.0 } else { x.sin() / x };
                let t = d / HALF as f64;
                let w = if t.abs() >= 1.0 {
                    0.0
                } else {
                    bessel_i0(BETA * (1.0 - t * t).sqrt()) / bessel_i0(BETA)
                };
                let h = CUTOFF * sinc * w;
                *c = h as f32;
                sum += h;
            }
            // Unity gain at DC for every phase, so a held level never ripples.
            for c in row.iter_mut() {
                *c = (*c as f64 / sum) as f32;
            }
        }
        Self {
            table: table.into_boxed_slice(),
        }
    }

    /// `capture` at absolute position `p` (fractional).
    #[inline]
    pub fn read(&self, capture: &Capture, p: f64) -> [f32; 2] {
        let whole = p.floor();
        let frac = ((p - whole) * PHASES as f64) as f32;
        let r = (frac as usize).min(PHASES - 1);
        let t = frac - r as f32;
        let a = &self.table[r * TAPS..(r + 1) * TAPS];
        let b = &self.table[(r + 1) * TAPS..(r + 2) * TAPS];
        let base = whole as i64 - HALF as i64 + 1;
        let mut out = [0.0f32; 2];
        for n in 0..TAPS {
            let h = a[n] + t * (b[n] - a[n]);
            let x = capture.at(base + n as i64);
            out[0] += h * x[0];
            out[1] += h * x[1];
        }
        out
    }
}

/// The modified Bessel function I₀, by its series (converges fast for β ≤ 20).
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < 1e-17 * sum {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_outside_the_recording_are_silent_and_clear_forgets() {
        let mut c = Capture::new(64);
        for i in 0..10 {
            c.push(100 + i, [i as f32, -(i as f32)]);
        }
        assert_eq!(c.at(99), [0.0; 2]);
        assert_eq!(c.at(103), [3.0, -3.0]);
        assert_eq!(c.at(110), [0.0; 2]);
        c.clear();
        assert_eq!(c.at(103), [0.0; 2]);
        // Wrapping: only the newest `len` samples stay.
        for i in 0..200 {
            c.push(i, [i as f32; 2]);
        }
        assert_eq!(c.at(200 - c.len() as i64 - 1), [0.0; 2]);
        assert_eq!(c.at(199), [199.0; 2]);
    }

    #[test]
    fn a_held_level_reads_back_exactly_at_every_fraction() {
        let s = Sinc::new();
        let mut c = Capture::new(256);
        for i in 0..200u64 {
            c.push(i, [0.5, -0.25]);
        }
        for k in 0..100 {
            let y = s.read(&c, 100.0 + k as f64 / 100.0);
            assert!(
                (y[0] - 0.5).abs() < 1e-6 && (y[1] + 0.25).abs() < 1e-6,
                "{y:?}"
            );
        }
    }

    #[test]
    fn a_sine_read_between_samples_is_clean_to_minus_70_db() {
        // A 5 kHz sine at 48 kHz, read at a quarter and two thirds of a sample.
        let s = Sinc::new();
        let mut c = Capture::new(8192);
        let w = 2.0 * core::f64::consts::PI * 5000.0 / 48000.0;
        for i in 0..4000u64 {
            c.push(i, [(w * i as f64).sin() as f32, 0.0]);
        }
        for frac in [0.25, 2.0 / 3.0] {
            let mut err: f64 = 0.0;
            for i in 1000..3000 {
                let p = i as f64 + frac;
                let y = s.read(&c, p)[0] as f64;
                err = err.max((y - (w * p).sin()).abs());
            }
            assert!(
                20.0 * err.log10() < -70.0,
                "frac {frac}: {:.1} dB",
                20.0 * err.log10()
            );
        }
    }
}
