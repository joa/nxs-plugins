//! The particles' oscillators: one voice's soft squares, four at a time.
//!
//! The sky moves at the control rate (every [`CONTROL`] samples); everything a particle
//! sounds like is computed there as a *target* (pitch, pulse shift, rounding, the two
//! pan gains, grit). Inside a chunk the bank ramps linearly from the last targets to the
//! new ones, so nothing steps audibly:
//!
//! ```text
//!   control step ─┬─ targets ─► ramps ─► soft square ─► × (1 + grit·noise) ─┬─► L
//!                 │                                                         └─► R
//!                 └─ every CONTROL samples, counted from the voice's note-on
//! ```
//!
//! Loops run group by group (four particles in one [`F4`]) and sample by sample inside a
//! group, so the ramps stay in registers; the lanes are summed once per sample at the
//! end. A chunk may be rendered in several pieces (host blocks of any size): the
//! arithmetic per sample is the same either way, so the sound is too.

use nxs_dsp::simd::F4;
use nxs_dsp::soft_square::soft_square;

/// Samples per control step.
pub const CONTROL: usize = 64;

/// What a particle should sound like at the end of the current chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Target {
    /// Frequency as a fraction of the sample rate (phase increment per sample).
    pub increment: f32,
    /// Pulse shift c (0 = square, ±0.8 = narrow pulses).
    pub shift: f32,
    /// Rounding δ² (large = sine).
    pub round2: f32,
    /// Left and right gains, including the waveform's normalisation.
    pub left: f32,
    pub right: f32,
    /// Grit: how much the voice's noise modulates the amplitude (0..1).
    pub grit: f32,
}

/// Per-lane state of one group of four.
#[derive(Clone, Copy, Debug, Default)]
struct Lanes {
    phase: F4,
    increment: F4,
    shift: F4,
    round2: F4,
    left: F4,
    right: F4,
    grit: F4,
}

/// One voice's oscillators. `N` is the number of groups of four.
pub struct Bank<const N: usize> {
    now: [Lanes; N],
    step: [Lanes; N],
    target: [[Target; 4]; N],
    /// Groups with at least one lane that may be audible.
    active: [bool; N],
    left: [F4; CONTROL],
    right: [F4; CONTROL],
}

impl<const N: usize> Bank<N> {
    pub const PARTICLES: usize = N * 4;

    pub fn new() -> Self {
        Self {
            now: [Lanes::default(); N],
            step: [Lanes::default(); N],
            target: [[Target::default(); 4]; N],
            active: [false; N],
            left: [F4::default(); CONTROL],
            right: [F4::default(); CONTROL],
        }
    }

    /// Silence and forget everything (phases back to 0).
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Restarts a slot's phase (a new particle). Its gains must already be 0.
    pub fn start(&mut self, slot: usize, phase: f32) {
        let (g, lane) = (slot / 4, slot % 4);
        let mut phases = self.now[g].phase.to_array();
        phases[lane] = phase;
        self.now[g].phase = phases.into();
    }

    /// A newborn particle starts at its target pitch and shape (only its gains ramp
    /// up from 0), so it never glides in from whatever the slot played before.
    pub fn prime(&mut self, slot: usize, target: Target) {
        let (g, lane) = (slot / 4, slot % 4);
        let now = &mut self.now[g];
        let put = |x: &mut F4, v: f32| {
            let mut a = x.to_array();
            a[lane] = v;
            *x = a.into();
        };
        put(&mut now.increment, target.increment);
        put(&mut now.shift, target.shift);
        put(&mut now.round2, target.round2);
        put(&mut now.grit, target.grit);
    }

    /// The slot's target for the end of the next chunk.
    pub fn set(&mut self, slot: usize, target: Target) {
        self.target[slot / 4][slot % 4] = target;
    }

    /// Starts a new chunk: the ramps go from where the lanes are to the targets.
    pub fn begin_chunk(&mut self) {
        let per_sample = F4::splat(1.0 / CONTROL as f32);
        for g in 0..N {
            let t = &self.target[g];
            let lanes = |f: fn(&Target) -> f32| F4::new(f(&t[0]), f(&t[1]), f(&t[2]), f(&t[3]));
            let goal = Lanes {
                phase: self.now[g].phase,
                increment: lanes(|t| t.increment),
                shift: lanes(|t| t.shift),
                round2: lanes(|t| t.round2),
                left: lanes(|t| t.left),
                right: lanes(|t| t.right),
                grit: lanes(|t| t.grit),
            };
            let now = &self.now[g];
            let ramp = |to: F4, from: F4| (to - from) * per_sample;
            self.step[g] = Lanes {
                phase: F4::default(),
                increment: ramp(goal.increment, now.increment),
                shift: ramp(goal.shift, now.shift),
                round2: ramp(goal.round2, now.round2),
                left: ramp(goal.left, now.left),
                right: ramp(goal.right, now.right),
                grit: ramp(goal.grit, now.grit),
            };
            let audible = |l: &[Target; 4]| l.iter().any(|t| t.left != 0.0 || t.right != 0.0);
            let was = self.now[g].left.to_array().iter().any(|&x| x != 0.0)
                || self.now[g].right.to_array().iter().any(|&x| x != 0.0);
            self.active[g] = was || audible(t);
        }
    }

    /// Ends a chunk: the lanes land exactly on their targets, so a gain ramped to 0
    /// is 0 and not a rounding error.
    pub fn end_chunk(&mut self) {
        for g in 0..N {
            let t = &self.target[g];
            let lanes = |f: fn(&Target) -> f32| F4::new(f(&t[0]), f(&t[1]), f(&t[2]), f(&t[3]));
            let now = &mut self.now[g];
            now.increment = lanes(|t| t.increment);
            now.shift = lanes(|t| t.shift);
            now.round2 = lanes(|t| t.round2);
            now.left = lanes(|t| t.left);
            now.right = lanes(|t| t.right);
            now.grit = lanes(|t| t.grit);
            // Phases stay in [0, 1) by construction; nothing to land.
        }
    }

    /// Renders `left.len()` samples of the current chunk (at most what is left of it),
    /// adding into `left` and `right`. `noise` is the voice's noise, one value per
    /// sample.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32], noise: &[f32]) {
        let n = left.len().min(right.len()).min(noise.len()).min(CONTROL);
        let (acc_l, acc_r) = (&mut self.left[..n], &mut self.right[..n]);
        acc_l.fill(F4::default());
        acc_r.fill(F4::default());
        let one = F4::splat(1.0);
        for g in 0..N {
            if !self.active[g] {
                continue;
            }
            let step = self.step[g];
            let mut s = self.now[g];
            for ((l, r), &x) in acc_l.iter_mut().zip(acc_r.iter_mut()).zip(noise) {
                s.increment = s.increment + step.increment;
                s.shift = s.shift + step.shift;
                s.round2 = s.round2 + step.round2;
                s.left = s.left + step.left;
                s.right = s.right + step.right;
                s.grit = s.grit + step.grit;
                let p = s.phase + s.increment;
                s.phase = p - p.floor();
                let y = soft_square(s.phase, s.shift, s.round2) * (one + s.grit * F4::splat(x));
                *l = *l + y * s.left;
                *r = *r + y * s.right;
            }
            self.now[g] = s;
        }
        for (out, acc) in left.iter_mut().zip(acc_l.iter()) {
            let [a, b, c, d] = acc.to_array();
            *out += (a + b) + (c + d);
        }
        for (out, acc) in right.iter_mut().zip(acc_r.iter()) {
            let [a, b, c, d] = acc.to_array();
            *out += (a + b) + (c + d);
        }
    }
}

impl<const N: usize> Default for Bank<N> {
    fn default() -> Self {
        Self::new()
    }
}
