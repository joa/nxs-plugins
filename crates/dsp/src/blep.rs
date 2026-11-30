//! Band-limited saw, pulse and sub-octave square by PolyBLEP.
//!
//! A naive saw jumps from +1 to −1 once per cycle. That jump has energy at every
//! frequency, and everything above Nyquist folds back as aliasing. PolyBLEP
//! (Välimäki & Huovilainen, "Antialiasing oscillators in subtractive synthesis", IEEE
//! Signal Processing Magazine 24(2), 2007) replaces the samples either side of the
//! jump with a two-sample polynomial correction, which turns the hard step into the
//! step of a short, smooth low-pass kernel:
//!
//! ```text
//!   naive      │╲  │╲         corrected   │╲  ╭╲
//!              │ ╲ │ ╲                    │ ╲╮ ╲    the two samples at each jump
//!              │  ╲│  ╲                   │  ╰  ╲   follow a polynomial
//! ```
//!
//! The correction's spectrum falls like sinc²(f/fs), so the partials that would fold
//! back from just above the sample rate are suppressed most. It runs best oversampled
//! (Sedere di Gatto runs it at 2×, then decimates; see [`crate::halfband`]).
//!
//! `t` is the phase in 0..1 and `dt` the phase increment per sample (f/fs, < 0.5).

/// The two-sample PolyBLEP residual: the difference between a band-limited unit step
/// (from −1 to +1, 2 high) and the naive one, around a jump at phase 0.
#[inline]
pub fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        // The sample just after the jump.
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        // The sample just before it.
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// A rising saw from −1 to +1.
#[inline]
pub fn saw(t: f32, dt: f32) -> f32 {
    2.0 * t - 1.0 - poly_blep(t, dt)
}

/// A pulse that is +1 for the first `width` of the cycle and −1 for the rest, with its
/// DC removed (so changing the width never shifts the waveform's centre, like an
/// AC-coupled analog pulse). `width` is kept inside 0.02..0.98: narrower pulses would
/// put both edges into one sample.
#[inline]
pub fn pulse(t: f32, width: f32, dt: f32) -> f32 {
    let width = width.clamp(0.02, 0.98);
    let naive = if t < width { 1.0 } else { -1.0 };
    let mut falling = t - width;
    if falling < 0.0 {
        falling += 1.0;
    }
    naive + poly_blep(t, dt) - poly_blep(falling, dt) - (2.0 * width - 1.0)
}

/// A phase accumulator with a sub-octave: one oscillator's phase, plus the phase of a
/// square one octave down that flips exactly when the main phase wraps (as a
/// flip-flop clocked by the main oscillator does in a Juno).
#[derive(Clone, Copy, Debug, Default)]
pub struct BlepPhase {
    /// Phase in 0..1.
    pub t: f32,
    /// Phase increment per sample.
    pub dt: f32,
    /// Which half of the sub-octave cycle we are in.
    odd: bool,
}

impl BlepPhase {
    pub fn set_frequency(&mut self, hz: f32, sample_rate: f32) {
        // Keep both PolyBLEP corrections of a cycle apart, even under extreme
        // modulation.
        self.dt = (hz / sample_rate).clamp(0.0, 0.45);
    }

    /// Starts the cycle at `phase` (0..1), e.g. a random phase on note-on.
    pub fn set_phase(&mut self, phase: f32) {
        self.t = phase.fract().abs();
        self.odd = false;
    }

    /// Moves one sample forward.
    #[inline]
    pub fn advance(&mut self) {
        self.t += self.dt;
        if self.t >= 1.0 {
            self.t -= 1.0;
            self.odd = !self.odd;
        }
    }

    #[inline]
    pub fn saw(&self) -> f32 {
        saw(self.t, self.dt)
    }

    #[inline]
    pub fn pulse(&self, width: f32) -> f32 {
        pulse(self.t, width, self.dt)
    }

    /// The square one octave below: a 50 % pulse on the half-speed phase.
    #[inline]
    pub fn sub(&self) -> f32 {
        let half = 0.5 * (self.t + if self.odd { 1.0 } else { 0.0 });
        pulse(half, 0.5, 0.5 * self.dt)
    }
}

/// Band-limited steps, any number per sample: for signals that are piecewise
/// constant, such as a sound chip's output.
///
/// [`poly_blep`] corrects one edge per sample. A chip's noise channel can change level
/// several times within one sample, and its mixer is non-linear, so the edges of the
/// *mixed* output are what has to be band-limited. A [`StepBuffer`] takes each change
/// as (time, size). It adds a band-limited impulse of that size at that exact time,
/// then integrates. The integral of a band-limited impulse is a band-limited step.
/// This is the method of blargg's Blip_Buffer.
///
/// ```text
///   steps in   ─┐ ┌──      impulses   ─┼─┼──     integral   ─╮ ╭──
///               └─┘          (kernel)  │ │                   ╰─╯
/// ```
///
/// The kernel is a Kaiser-windowed sinc, [`STEP_TAPS`] long, cut off at the Nyquist
/// frequency of the rate it runs at. Run at twice the host rate (as Caticom does), it
/// passes 0..0.31·fs flat and is at least 90 dB down from 0.69·fs. That stop edge lies
/// above fs − 20 kHz for any host rate of 44.1 kHz or more, so nothing it lets through
/// folds below 20 kHz. What leaks between 0.5·fs and 0.69·fs folds to between 0.31·fs
/// and 0.5·fs, where the halfband decimator removes it.
///
/// A step's fractional position is looked up in [`STEP_PHASES`] precomputed phases,
/// linearly interpolated: the interpolation error is about (π/PHASES)²/8 of the step,
/// below −98 dB at 512 phases.
///
/// Every phase sums to exactly 1, so [`STEP_TAPS`] samples after a step the output
/// equals the sum of all steps. The buffer then snaps its integrator to that exact sum,
/// so rounding can't drift into DC.
pub const STEP_TAPS: usize = 16;

use crate::simd::F4;
pub const STEP_PHASES: usize = 512;
/// How late a step appears, in samples: it is half way up STEP_DELAY − 0.5 samples
/// after its position (the same for every step, so it is plain latency).
pub const STEP_DELAY: usize = STEP_TAPS / 2 - 1;

/// The kernel: `STEP_PHASES + 1` rows of `STEP_TAPS` taps. Row r is the impulse for a
/// step r/STEP_PHASES of a sample past a sample.
pub struct StepKernel {
    table: Box<[f32]>,
}

impl Default for StepKernel {
    fn default() -> Self {
        Self::new()
    }
}

impl StepKernel {
    pub fn new() -> Self {
        // β for about 90 dB of stop band, by Kaiser's formula (as in halfband.rs).
        let beta = 0.1102 * (90.0 - 8.7);
        let i0 = |x: f64| {
            let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
            while term > 1e-12 * sum {
                term *= (x / (2.0 * k)) * (x / (2.0 * k));
                sum += term;
                k += 1.0;
            }
            sum
        };
        let half = STEP_TAPS as f64 / 2.0;
        let mut table = vec![0.0_f32; (STEP_PHASES + 1) * STEP_TAPS].into_boxed_slice();
        for r in 0..=STEP_PHASES {
            let fraction = r as f64 / STEP_PHASES as f64;
            let mut row = [0.0_f64; STEP_TAPS];
            for (k, tap) in row.iter_mut().enumerate() {
                // Distance of tap k from the impulse's centre, at STEP_DELAY + fraction.
                let x = k as f64 - STEP_DELAY as f64 - fraction;
                let sinc = if x.abs() < 1e-12 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let w = (x / half).clamp(-1.0, 1.0);
                *tap = sinc * i0(beta * (1.0 - w * w).max(0.0).sqrt()) / i0(beta);
            }
            let sum: f64 = row.iter().sum();
            for (k, tap) in row.iter().enumerate() {
                table[r * STEP_TAPS + k] = (tap / sum) as f32;
            }
        }
        Self { table }
    }

    #[inline]
    fn row(&self, r: usize) -> &[f32] {
        &self.table[r * STEP_TAPS..(r + 1) * STEP_TAPS]
    }
}

/// One channel of band-limited steps (see [`STEP_TAPS`] for the method).
pub struct StepBuffer {
    /// Impulses waiting to be integrated, from the start of the current chunk.
    impulses: Box<[f32]>,
    /// The integrator, and the exact sum of every step so far.
    integral: f32,
    level: f64,
    /// Samples from the chunk's start until every impulse added so far is integrated.
    /// From there on, the integrator is exact.
    busy: usize,
}

impl StepBuffer {
    /// For chunks of up to `max_chunk` samples.
    pub fn new(max_chunk: usize) -> Self {
        Self {
            impulses: vec![0.0; max_chunk + STEP_TAPS + 1].into_boxed_slice(),
            integral: 0.0,
            level: 0.0,
            busy: 0,
        }
    }

    /// Adds a step of `size` at `position` samples into the current chunk
    /// (0 ≤ position < the chunk's length). It appears [`STEP_DELAY`] samples later.
    #[inline]
    pub fn step(&mut self, kernel: &StepKernel, position: f32, size: f32) {
        if size == 0.0 || !position.is_finite() || !size.is_finite() {
            return;
        }
        let position = position.max(0.0);
        let whole = position.floor();
        let at = (whole as usize).min(self.impulses.len() - STEP_TAPS - 1);
        let phase = (position - whole) * STEP_PHASES as f32;
        let r = (phase as usize).min(STEP_PHASES - 1);
        let t = phase - r as f32;
        let (a, b) = (kernel.row(r), kernel.row(r + 1));
        let target = &mut self.impulses[at..at + STEP_TAPS];
        // Four taps at a time: a fast noise channel adds hundreds of thousands of
        // steps a second.
        let (t4, size4) = (F4::splat(t), F4::splat(size));
        for k in (0..STEP_TAPS).step_by(4) {
            let four = |x: &[f32]| F4::new(x[k], x[k + 1], x[k + 2], x[k + 3]);
            let (ak, bk) = (four(a), four(b));
            let add = ((bk - ak) * t4 + ak) * size4;
            let sum = (four(target) + add).to_array();
            target[k..k + 4].copy_from_slice(&sum);
        }
        self.level += size as f64;
        self.busy = self.busy.max(at + STEP_TAPS);
    }

    /// Integrates the chunk into `out` (overwriting it) and moves on by its length.
    pub fn render(&mut self, out: &mut [f32]) {
        let n = out.len().min(self.impulses.len() - STEP_TAPS - 1);
        if self.busy == 0 {
            // Nothing in flight: the output is the settled level.
            self.integral = self.level as f32;
            out[..n].fill(self.integral);
            return;
        }
        for (i, y) in out.iter_mut().enumerate().take(n) {
            if i >= self.busy {
                // Every impulse has passed: the exact sum replaces the running one.
                self.integral = self.level as f32;
            } else {
                self.integral += self.impulses[i];
            }
            *y = self.integral;
        }
        // What is still in flight moves to the front; what was used is cleared. (Steps
        // only ever reach index n + STEP_TAPS − 1, so everything after that is zero.)
        self.impulses.copy_within(n..n + STEP_TAPS + 1, 0);
        let used = (STEP_TAPS + 1)..(n + STEP_TAPS + 1).max(STEP_TAPS + 1);
        self.impulses[used].fill(0.0);
        self.busy = self.busy.saturating_sub(n);
    }

    /// Where the output settles: the sum of every step so far.
    pub fn level(&self) -> f32 {
        self.level as f32
    }

    /// True while nothing is in flight and the level is exactly 0: the output is all
    /// zeros, so a caller adding it can skip it.
    pub fn is_idle(&self) -> bool {
        self.busy == 0 && self.level == 0.0
    }

    /// True once the output has settled at exactly 0.
    pub fn is_silent(&self) -> bool {
        self.level == 0.0 && self.busy == 0
    }

    pub fn reset(&mut self) {
        self.impulses.fill(0.0);
        self.integral = 0.0;
        self.level = 0.0;
        self.busy = 0;
    }

    /// Starts settled at `level`, as if it had been there forever (no step).
    pub fn settle_at(&mut self, level: f32) {
        self.reset();
        self.integral = level;
        self.level = level as f64;
    }

    /// Becomes an exact copy of `other` (same length), without allocating.
    pub fn copy_from(&mut self, other: &StepBuffer) {
        self.impulses.copy_from_slice(&other.impulses);
        self.integral = other.integral;
        self.level = other.level;
        self.busy = other.busy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kernel_phase_sums_to_one_and_the_last_meets_the_first_shifted() {
        let kernel = StepKernel::new();
        for r in 0..=STEP_PHASES {
            let sum: f32 = kernel.row(r).iter().sum();
            assert!((sum - 1.0).abs() < 1e-5, "row {r}: {sum}");
        }
        // A step at fraction 1 is a step at fraction 0 one sample later.
        let (last, first) = (kernel.row(STEP_PHASES), kernel.row(0));
        for k in 1..STEP_TAPS {
            assert!((last[k] - first[k - 1]).abs() < 2e-3, "tap {k}");
        }
    }

    #[test]
    fn a_step_settles_exactly_and_late_by_the_delay() {
        let kernel = StepKernel::new();
        let mut buffer = StepBuffer::new(32);
        let mut out = [0.0; 32];
        buffer.step(&kernel, 3.25, 0.7);
        buffer.render(&mut out);
        // Half way up half a sample before 3.25 + delay (the sum includes the centre
        // tap whole), so between samples 9 and 10.
        let centre = 3 + STEP_DELAY;
        assert!(out[centre - 1] < 0.35 && out[centre] > 0.35, "{out:?}");
        let mut later = [0.0; 32];
        buffer.render(&mut later);
        assert!(later.iter().all(|&y| y == 0.7_f32), "{later:?}");
    }

    #[test]
    fn steps_in_the_same_sample_add_up() {
        let kernel = StepKernel::new();
        let (mut one, mut two) = (StepBuffer::new(8), StepBuffer::new(8));
        one.step(&kernel, 2.5, 1.0);
        two.step(&kernel, 2.5, 0.25);
        two.step(&kernel, 2.5, 0.75);
        let (mut a, mut b) = ([0.0; 8], [0.0; 8]);
        for _ in 0..4 {
            one.render(&mut a);
            two.render(&mut b);
            for k in 0..8 {
                assert!((a[k] - b[k]).abs() < 1e-6);
            }
        }
    }

    /// A square wave built from steps at fractional times has no aliases: wherever its
    /// odd harmonics above 0.69·fs fold to below 0.3·fs, the level stays 90 dB below
    /// the fundamental.
    #[test]
    fn a_stepped_square_is_band_limited() {
        let kernel = StepKernel::new();
        let mut buffer = StepBuffer::new(64);
        let fs = 96_000.0_f64;
        let f0 = 2110.6_f64; // C7 on the 2A03
        let half_period = fs / (2.0 * f0);
        let n = 1 << 16;
        let mut out = vec![0.0_f32; n + 64];
        let mut next = 0.37_f64;
        let mut sign = 1.0_f32;
        for chunk in 0..(n / 64 + 1) {
            let start = (chunk * 64) as f64;
            while next < start + 64.0 {
                buffer.step(&kernel, (next - start) as f32, sign);
                sign = -sign;
                next += half_period;
            }
            buffer.render(&mut out[chunk * 64..chunk * 64 + 64]);
        }
        let x = &out[1024..1024 + 32768];
        // A Blackman-Harris-windowed DFT at one frequency (sidelobes under −92 dB).
        let level = |f: f64| {
            let (mut re, mut im) = (0.0_f64, 0.0_f64);
            let len = x.len() as f64;
            for (i, &v) in x.iter().enumerate() {
                let p = 2.0 * std::f64::consts::PI * i as f64 / len;
                let w = 0.35875 - 0.48829 * p.cos() + 0.14128 * (2.0 * p).cos()
                    - 0.01168 * (3.0 * p).cos();
                let a = 2.0 * std::f64::consts::PI * f * i as f64 / fs;
                re += w * v as f64 * a.cos();
                im += w * v as f64 * a.sin();
            }
            (re * re + im * im).sqrt()
        };
        let fundamental = level(f0);
        let mut worst = f64::MIN;
        for k in (1..400).step_by(2) {
            let f = k as f64 * f0;
            if f < 0.69 * fs {
                continue;
            }
            let folded = (f - (f / fs).round() * fs).abs();
            // Away from the square's own harmonics (else we'd measure those).
            let near_harmonic = ((folded / f0).round() * f0 - folded).abs() < 60.0;
            if folded < 0.3 * fs && !near_harmonic {
                worst = worst.max(20.0 * (level(folded) / fundamental).log10());
            }
        }
        assert!(worst < -90.0, "aliases at {worst:.1} dB");
    }

    #[test]
    fn the_residual_is_continuous_and_zero_away_from_the_jump() {
        let dt = 0.05;
        // At the jump itself the corrected step passes through zero from both sides.
        assert!((poly_blep(0.0, dt) + 1.0).abs() < 1e-6);
        assert!((poly_blep(1.0 - 1e-7, dt) - 1.0).abs() < 1e-4);
        assert_eq!(poly_blep(0.5, dt), 0.0);
        assert!(poly_blep(dt - 1e-6, dt).abs() < 1e-4);
    }

    #[test]
    fn saw_and_pulse_have_no_dc_and_the_right_range() {
        for width in [0.5, 0.25, 0.1] {
            let mut p = BlepPhase::default();
            p.set_frequency(441.0, 44100.0);
            let (mut saw_sum, mut pulse_sum, mut peak) = (0.0, 0.0, 0.0_f32);
            for _ in 0..44100 {
                saw_sum += p.saw() as f64;
                pulse_sum += p.pulse(width) as f64;
                peak = peak.max(p.saw().abs());
                p.advance();
            }
            assert!((saw_sum / 44100.0).abs() < 1e-3, "saw DC");
            assert!(
                (pulse_sum / 44100.0).abs() < 1e-3,
                "pulse {width} DC {}",
                pulse_sum / 44100.0
            );
            assert!(peak <= 1.0 + 1e-6);
        }
    }

    #[test]
    fn the_sub_runs_at_half_the_frequency() {
        let mut p = BlepPhase::default();
        p.set_frequency(1000.0, 48000.0);
        let mut rises = 0;
        let mut previous = p.sub();
        for _ in 0..48000 {
            p.advance();
            let s = p.sub();
            if previous < 0.0 && s >= 0.0 {
                rises += 1;
            }
            previous = s;
        }
        assert!((499..=501).contains(&rises), "{rises}");
    }
}
