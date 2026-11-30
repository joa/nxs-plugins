//! Band-limited steps with no latency: the minimum-phase BLEP ("MinBLEP").
//!
//! A square wave jumps; a jump has energy at every frequency, and what lies above
//! Nyquist folds back. A band-limited step replaces each jump with the step response
//! of a low-pass. A linear-phase low-pass (a windowed sinc) rings *before* the jump,
//! so it needs a look-ahead: latency. Its minimum-phase twin has the same magnitude
//! response but puts all of its energy after the jump, so a correction can start on
//! the sample of the jump itself (Brandt, "Hard sync without aliasing", ICMC 2001):
//!
//! ```text
//!   naive step    ___|‾‾‾‾      linear phase  __∿/‾∿‾‾     minimum phase  ___/‾∿‾‾
//!                                (rings early)                (all after the edge)
//! ```
//!
//! The table is built once: a Blackman-windowed sinc, made minimum-phase by folding its
//! real cepstrum (Oppenheim & Schafer, *Discrete-Time Signal Processing*, §12.3), then
//! integrated into a step. An oscillator adds `size · (step(t) − 1)` for the samples
//! after each of its jumps, through a [`BlepBuffer`].
//!
//! PolyBLEP corrects two samples with a polynomial and leaves the partials that fold
//! from just below the sample rate only partly suppressed; the cost here is a few dozen
//! multiply-adds per jump, which for a few hundred Hz is next to nothing.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::fft::fft;

/// Zero crossings of the sinc on each side of its centre.
const ZERO_CROSSINGS: usize = 16;
/// Table points per sample.
const OVERSAMPLING: usize = 64;
/// Cutoff as a share of Nyquist: the step is flat to about 0.8·Nyquist and its
/// window's stop band starts before 1.2·Nyquist, so what leaks folds above 0.8·Nyquist.
const CUTOFF: f64 = 0.9;
/// Samples a correction lasts after its jump.
pub const LENGTH: usize = 2 * ZERO_CROSSINGS;

/// The minimum-phase step, minus the ideal step: `residual(x)` for x samples after a
/// jump, so `naive + size·residual` is band-limited.
pub struct MinBlep {
    /// `LENGTH · OVERSAMPLING + 1` points.
    residual: Vec<f32>,
}

impl MinBlep {
    /// The one shared table, built on first use (call it from `Plugin::new`).
    pub fn shared() -> &'static MinBlep {
        static TABLE: OnceLock<MinBlep> = OnceLock::new();
        TABLE.get_or_init(MinBlep::build)
    }

    fn build() -> Self {
        let n = LENGTH * OVERSAMPLING + 1;
        let size = (4 * n).next_power_of_two();

        // The windowed sinc, centred.
        let mut re = vec![0.0; size];
        let mut im = vec![0.0; size];
        let centre = (n - 1) as f64 / 2.0;
        for (i, r) in re.iter_mut().take(n).enumerate() {
            let x = (i as f64 - centre) / OVERSAMPLING as f64;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * CUTOFF * x).sin() / (PI * CUTOFF * x)
            };
            let w = i as f64 / (n - 1) as f64;
            let blackman = 0.42 - 0.5 * (2.0 * PI * w).cos() + 0.08 * (4.0 * PI * w).cos();
            *r = CUTOFF * sinc * blackman;
        }

        // Real cepstrum: IFFT(ln |FFT(h)|).
        fft(&mut re, &mut im);
        for i in 0..size {
            let magnitude = (re[i] * re[i] + im[i] * im[i]).sqrt();
            re[i] = magnitude.max(1e-12).ln();
            im[i] = 0.0;
        }
        inverse(&mut re, &mut im);

        // Fold the anti-causal half onto the causal one: that is the minimum-phase
        // cepstrum with the same magnitude.
        for c in re.iter_mut().take(size / 2).skip(1) {
            *c *= 2.0;
        }
        for c in re.iter_mut().skip(size / 2 + 1) {
            *c = 0.0;
        }
        im.fill(0.0);

        // Back: exp(FFT(folded)), then IFFT.
        fft(&mut re, &mut im);
        for i in 0..size {
            let (m, phase) = (re[i].exp(), im[i]);
            re[i] = m * phase.cos();
            im[i] = m * phase.sin();
        }
        inverse(&mut re, &mut im);

        // Integrate into a step that ends at exactly 1.
        let mut step = Vec::with_capacity(n);
        let mut sum = 0.0;
        for &h in re.iter().take(n) {
            sum += h;
            step.push(sum);
        }
        let end = sum;
        let residual = step.iter().map(|s| (s / end - 1.0) as f32).collect();
        Self { residual }
    }

    /// The residual `x` samples after the jump (0 ≤ x < LENGTH), interpolated.
    #[inline]
    pub fn residual(&self, x: f32) -> f32 {
        let position = x * OVERSAMPLING as f32;
        let i = (position as usize).min(self.residual.len() - 2);
        let frac = position - i as f32;
        self.residual[i] + frac * (self.residual[i + 1] - self.residual[i])
    }
}

fn inverse(re: &mut [f64], im: &mut [f64]) {
    let n = re.len() as f64;
    for v in im.iter_mut() {
        *v = -*v;
    }
    fft(re, im);
    for (r, i) in re.iter_mut().zip(im.iter_mut()) {
        *r /= n;
        *i = -*i / n;
    }
}

/// The corrections of the jumps that are still settling, summed: add a jump with
/// [`BlepBuffer::add`] when it happens, and each sample add [`BlepBuffer::pop`] to the
/// naive waveform.
#[derive(Clone, Copy, Debug)]
pub struct BlepBuffer {
    ring: [f32; LENGTH],
    position: usize,
}

impl Default for BlepBuffer {
    fn default() -> Self {
        Self {
            ring: [0.0; LENGTH],
            position: 0,
        }
    }
}

impl BlepBuffer {
    /// A jump of `size` that happened `since` samples (0..1) before the current one.
    #[inline]
    pub fn add(&mut self, table: &MinBlep, size: f32, since: f32) {
        for k in 0..LENGTH {
            let x = k as f32 + since;
            if x >= LENGTH as f32 {
                break;
            }
            self.ring[(self.position + k) % LENGTH] += size * table.residual(x);
        }
    }

    /// The correction for the current sample; moves on to the next.
    #[inline]
    pub fn pop(&mut self) -> f32 {
        let value = self.ring[self.position];
        self.ring[self.position] = 0.0;
        self.position = (self.position + 1) % LENGTH;
        value
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// A pulse wave band-limited by MinBLEP: +1 for the first `width` of each cycle, −1
/// for the rest.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlepPulse {
    /// Phase 0..1 and increment per sample.
    pub phase: f32,
    pub increment: f32,
    pub width: f32,
    buffer: BlepBuffer,
}

impl BlepPulse {
    pub fn new(hz: f32, width: f32, phase: f32, sample_rate: f32) -> Self {
        Self {
            phase,
            increment: (hz / sample_rate).clamp(0.0, 0.45),
            width: width.clamp(0.01, 0.99),
            buffer: BlepBuffer::default(),
        }
    }

    /// One sample.
    #[inline]
    pub fn tick(&mut self, table: &MinBlep) -> f32 {
        let previous = self.phase;
        let dt = self.increment.max(1e-9);
        self.phase += self.increment;
        let wrapped = self.phase >= 1.0;
        if wrapped {
            self.phase -= 1.0;
            // Rising edge at phase 0, `phase/dt` samples ago.
            self.buffer.add(table, 2.0, self.phase / dt);
        }
        // Falling edge at `width`: crossed before the wrap, or after it.
        let falling_since = if !wrapped && previous < self.width && self.phase >= self.width {
            Some((self.phase - self.width) / dt)
        } else if wrapped && previous < self.width {
            Some((self.phase + 1.0 - self.width) / dt)
        } else if wrapped && self.phase >= self.width {
            Some((self.phase - self.width) / dt)
        } else {
            None
        };
        if let Some(since) = falling_since {
            self.buffer.add(table, -2.0, since.clamp(0.0, 0.999_99));
        }
        let naive = if self.phase < self.width { 1.0 } else { -1.0 };
        naive + self.buffer.pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_step_starts_near_zero_and_settles_at_one() {
        let table = MinBlep::shared();
        // residual = step − 1: about −1 right at the jump, 0 at the end.
        assert!(table.residual(0.0) < -0.9, "{}", table.residual(0.0));
        assert!(table.residual(LENGTH as f32 - 0.01).abs() < 1e-3);
    }

    /// Aliasing of a band-limited square, measured at a known answer: an additive
    /// square (only partials below Nyquist) has none, so whatever the analysis
    /// reports for it is the floor.
    #[test]
    fn a_minblep_square_aliases_far_less_than_a_polyblep_one() {
        let rate = 48000.0_f32;
        let hz = 1234.5_f32;
        let n = 1 << 16;
        let table = MinBlep::shared();
        let mut square = BlepPulse::new(hz, 0.5, 0.0, rate);
        let blep: Vec<f32> = (0..n + 4800)
            .map(|_| square.tick(table))
            .skip(4800)
            .collect();
        let mut t = 0.0_f32;
        let poly: Vec<f32> = (0..n)
            .map(|_| {
                t += hz / rate;
                if t >= 1.0 {
                    t -= 1.0;
                }
                crate::blep::pulse(t, 0.5, hz / rate)
            })
            .collect();
        let folded = |x: &[f32]| folded_db(x, rate as f64, hz as f64);
        let (blep_db, poly_db) = (folded(&blep), folded(&poly));
        println!("folded energy at {hz} Hz: MinBLEP {blep_db:.1} dB, PolyBLEP {poly_db:.1} dB");
        assert!(blep_db < -80.0, "MinBLEP {blep_db:.1} dB");
        assert!(
            blep_db < poly_db - 20.0,
            "MinBLEP {blep_db:.1} vs PolyBLEP {poly_db:.1}"
        );
    }

    /// Power off the odd-harmonic series in 20 Hz..20 kHz relative to the power on it,
    /// dB (a Hann-windowed DFT at each bin; slow, test-only).
    fn folded_db(x: &[f32], rate: f64, f0: f64) -> f64 {
        let n = x.len();
        let mut re: Vec<f64> = x
            .iter()
            .enumerate()
            .map(|(i, &s)| {
                let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos();
                s as f64 * w * w // Hann² for low sidelobes
            })
            .collect();
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        let bin = rate / n as f64;
        let (mut on, mut off) = (0.0, 0.0);
        for k in (20.0 / bin) as usize..(20000.0 / bin) as usize {
            let p = re[k] * re[k] + im[k] * im[k];
            let f = k as f64 * bin;
            let h = (f / f0).round();
            if (f - h * f0).abs() < 8.0 * bin && h >= 1.0 {
                on += p;
            } else {
                off += p;
            }
        }
        10.0 * (off / on).log10()
    }
}
