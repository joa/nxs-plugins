//! A bank of modal resonators: each mode is one exponentially decaying sinusoid,
//! computed four at a time.
//!
//! A mode is a complex one-pole, the "phasor filter" of Mathews and Smith (2003,
//! "Methods for synthesizing very high Q parametrically well behaved two pole
//! filters", SMAC 03):
//!
//! ```text
//!   z[n] = p·z[n−1] + g·x[n],   p = r·e^{iω},   y[n] = Im z[n]
//!
//!            Im ▲    z[n]
//!               │   ╱       each sample z turns by ω and shrinks by r
//!               │  ╱ ω
//!               └──────▶ Re
//! ```
//!
//! Why this form and not a biquad: the state is a point in the plane, and changing ω
//! only changes how far it turns next. Its distance from the origin (the mode's
//! amplitude) stays where it was, so retuning a ringing mode never makes a jump, a
//! burst or a level change. A direct-form biquad keeps its two past outputs instead,
//! and a new coefficient reinterprets them as a different amplitude and phase: a
//! click. `|z|²` is also the mode's energy, exactly and for free, which the display
//! and the plugin's limiter read.
//!
//! - An impulse gives `y[n] = g·rⁿ·sin(ωn)`: it starts at zero, so a pluck has no
//!   step, and it holds no DC.
//! - The decay: `r = 10^(−3 / (T60 · rate))`, so the mode falls 60 dB in T60 seconds.
//! - Modes at or above [`MAX_FREQUENCY`] of the sample rate are muted (r = 0, no
//!   output), so nothing aliases.
//!
//! **Lanes.** Four modes share an [`F4`]: one lane. All four take the same input
//! sample (they belong to one resonator: one string, one glass), each with its own
//! input gain, and each has its own left and right output weight.

use crate::simd::F4;

/// Modes per lane.
pub const LANE: usize = 4;
/// The highest mode frequency that sounds, as a share of the sample rate.
pub const MAX_FREQUENCY: f32 = 0.45;
/// A mode whose energy (|z|²) falls below this is set to exactly zero: −140 dB, far
/// under hearing, and well above f32 denormals.
pub const SILENT_ENERGY: f32 = 1e-14;

/// Four modes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lane {
    re: F4,
    im: F4,
    /// `r·cos ω` and `r·sin ω`.
    a: F4,
    b: F4,
    /// Input gain per mode.
    input: F4,
    /// Output weights per mode.
    left: F4,
    right: F4,
    /// A glide of the output weights: per-sample steps, the weights it lands on, and
    /// samples left (0: none).
    step_left: F4,
    step_right: F4,
    to_left: F4,
    to_right: F4,
    glide: u32,
}

impl Lane {
    /// One sample: turn and shrink, add the input, and return the weighted outputs.
    #[inline(always)]
    fn tick(&mut self, x: f32, out_left: &mut F4, out_right: &mut F4) {
        let re = self.a * self.re - self.b * self.im + self.input * F4::splat(x);
        let im = self.b * self.re + self.a * self.im;
        self.re = re;
        self.im = im;
        *out_left = *out_left + self.left * im;
        *out_right = *out_right + self.right * im;
        if self.glide > 0 {
            self.glide -= 1;
            if self.glide == 0 {
                (self.left, self.right) = (self.to_left, self.to_right);
            } else {
                self.left = self.left + self.step_left;
                self.right = self.right + self.step_right;
            }
        }
    }

    /// Each mode's energy, |z|².
    #[inline]
    pub fn energy(&self) -> [f32; 4] {
        (self.re * self.re + self.im * self.im).to_array()
    }

    /// Tunes mode `i` (0..4) of a lane used on its own (a drum voice that owns its few
    /// modes, rather than a [`ModalBank`]): its pole, input gain and one output weight.
    pub fn tune(&mut self, i: usize, (a, b): (f32, f32), input: f32, output: f32) {
        set(&mut self.a, i, a);
        set(&mut self.b, i, b);
        set(&mut self.input, i, input);
        set(&mut self.left, i, output);
        set(&mut self.right, i, output);
        self.glide = 0;
    }

    /// One sample of a lane used on its own: the four modes' weighted sum (mono).
    #[inline]
    pub fn ring(&mut self, x: f32) -> f32 {
        let mut out = F4::default();
        let mut unused = F4::default();
        self.tick(x, &mut out, &mut unused);
        sum(out)
    }

    /// Silences the four modes, keeping the tuning.
    pub fn silence(&mut self) {
        self.re = F4::default();
        self.im = F4::default();
    }
}

/// The pole of a mode: (r·cos ω, r·sin ω). Muted modes get (0, 0).
pub fn pole(hz: f32, t60_seconds: f32, sample_rate: f32) -> (f32, f32) {
    let audible = hz > 0.0 && hz < MAX_FREQUENCY * sample_rate;
    let decays = t60_seconds > 0.0; // false for NaN too
    if !audible || !decays {
        return (0.0, 0.0);
    }
    // In f64: r is within 1e-5 of 1 for long decays, and ω is small for low modes.
    let r = radius(t60_seconds, sample_rate) as f64;
    let w = core::f64::consts::TAU * hz as f64 / sample_rate as f64;
    ((r * w.cos()) as f32, (r * w.sin()) as f32)
}

/// `r` for a decay of 60 dB in `t60_seconds`.
pub fn radius(t60_seconds: f32, sample_rate: f32) -> f32 {
    // 10^(−3/(T60·rate)) = e^(−3·ln 10/(T60·rate))
    let k = 3.0 * core::f64::consts::LN_10 / (t60_seconds as f64 * sample_rate as f64);
    (-k).exp() as f32
}

/// The input gain that gives a mode of radius `r` an impulse response of unit
/// energy, Σ y² = 1, whatever its decay: `y = g·rⁿ·sin(ωn)` has energy
/// `g²/(2(1 − r²))` (the sine's mean square is ½).
pub fn unit_energy_gain(r: f32) -> f32 {
    let r = r as f64;
    (2.0 * (1.0 - r * r)).max(0.0).sqrt() as f32
}

/// A bank of `lanes × 4` modes.
pub struct ModalBank {
    lanes: Box<[Lane]>,
}

impl ModalBank {
    /// A silent bank with every mode muted. Allocates; call it outside `process`.
    pub fn new(lanes: usize) -> Self {
        Self {
            lanes: vec![Lane::default(); lanes].into_boxed_slice(),
        }
    }

    pub fn lanes(&self) -> usize {
        self.lanes.len()
    }

    pub fn modes(&self) -> usize {
        LANE * self.lanes.len()
    }

    pub fn lane(&self, lane: usize) -> &Lane {
        &self.lanes[lane]
    }

    /// Tunes a mode. The ringing state is kept: its amplitude carries on unchanged.
    pub fn set_pole(&mut self, mode: usize, (a, b): (f32, f32)) {
        let lane = &mut self.lanes[mode / LANE];
        set(&mut lane.a, mode % LANE, a);
        set(&mut lane.b, mode % LANE, b);
    }

    pub fn set_input(&mut self, mode: usize, gain: f32) {
        set(&mut self.lanes[mode / LANE].input, mode % LANE, gain);
    }

    /// Sets a mode's output weights at once (for a silent mode: a ringing one would
    /// step in level, which clicks; glide it with [`ModalBank::glide_outputs`]).
    pub fn set_output(&mut self, mode: usize, left: f32, right: f32) {
        let lane = &mut self.lanes[mode / LANE];
        set(&mut lane.left, mode % LANE, left);
        set(&mut lane.right, mode % LANE, right);
        lane.glide = 0;
    }

    /// Glides all four output weights of `lane` to (`left`, `right`) in a straight
    /// line over `samples` samples, one small step per sample.
    pub fn glide_outputs(&mut self, lane: usize, left: f32, right: f32, samples: u32) {
        let l = &mut self.lanes[lane];
        let n = samples.max(1);
        let (to_l, to_r) = (F4::splat(left), F4::splat(right));
        l.step_left = (to_l - l.left) * F4::splat(1.0 / n as f32);
        l.step_right = (to_r - l.right) * F4::splat(1.0 / n as f32);
        (l.to_left, l.to_right) = (to_l, to_r);
        l.glide = n;
    }

    /// Runs `lanes` for one sample, each lane fed `input[lane]`. Returns the summed
    /// (left, right) output of those lanes.
    #[inline]
    pub fn tick(&mut self, lanes: core::ops::Range<usize>, input: &[f32]) -> (f32, f32) {
        let mut left = F4::default();
        let mut right = F4::default();
        for (lane, &x) in self.lanes[lanes.clone()].iter_mut().zip(&input[lanes]) {
            lane.tick(x, &mut left, &mut right);
        }
        (sum(left), sum(right))
    }

    /// Gives lane `to` the tuning (poles, input and output gains) of lane `from`,
    /// keeping its own state: a second resonator for the same sound.
    pub fn copy_tuning(&mut self, from: usize, to: usize) {
        let f = self.lanes[from];
        let t = &mut self.lanes[to];
        (t.a, t.b, t.input, t.left, t.right) = (f.a, f.b, f.input, f.left, f.right);
        (t.step_left, t.step_right, t.to_left, t.to_right, t.glide) =
            (f.step_left, f.step_right, f.to_left, f.to_right, f.glide);
    }

    /// Scales the state of `lanes` by `factor` (a fade: 0 silences them at once).
    pub fn scale(&mut self, lanes: core::ops::Range<usize>, factor: f32) {
        let f = F4::splat(factor);
        for lane in &mut self.lanes[lanes] {
            lane.re = lane.re * f;
            lane.im = lane.im * f;
        }
    }

    /// The summed energy of `lanes`, after setting every lane whose four modes are
    /// all below [`SILENT_ENERGY`] to exactly zero (no denormals, and a display that
    /// can tell silence from very quiet).
    pub fn settle(&mut self, lanes: core::ops::Range<usize>) -> f32 {
        let mut total = 0.0;
        for lane in &mut self.lanes[lanes] {
            let e = lane.energy();
            if e.iter().all(|&v| v < SILENT_ENERGY) {
                lane.re = F4::default();
                lane.im = F4::default();
            } else if e.iter().all(|v| v.is_finite()) {
                total += e.iter().sum::<f32>();
            } else {
                // Never let a broken state spread: start the lane over.
                lane.re = F4::default();
                lane.im = F4::default();
            }
        }
        total
    }

    /// Silences every mode, keeping the tuning.
    pub fn clear(&mut self) {
        for lane in self.lanes.iter_mut() {
            lane.re = F4::default();
            lane.im = F4::default();
        }
    }
}

#[inline(always)]
fn sum(x: F4) -> f32 {
    let [a, b, c, d] = x.to_array();
    (a + b) + (c + d)
}

fn set(x: &mut F4, i: usize, v: f32) {
    let mut a = x.to_array();
    a[i] = v;
    *x = F4::from(a);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_on_its_own_rings_like_the_bank() {
        let rate = 48000.0;
        let mut bank = ModalBank::new(1);
        let mut lane = Lane::default();
        for (i, hz) in [440.0, 1234.5, 3000.0, 7777.0].into_iter().enumerate() {
            let p = pole(hz, 0.3, rate);
            bank.set_pole(i, p);
            bank.set_input(i, 0.5);
            bank.set_output(i, 1.0, 1.0);
            lane.tune(i, p, 0.5, 1.0);
        }
        for n in 0..4800 {
            let x = if n == 0 { 1.0 } else { 0.0 };
            let (l, _) = bank.tick(0..1, &[x]);
            assert_eq!(lane.ring(x), l);
        }
        lane.silence();
        assert_eq!(lane.energy(), [0.0; 4]);
    }

    const RATE: f32 = 48000.0;

    fn one_mode(hz: f32, t60: f32) -> ModalBank {
        let mut bank = ModalBank::new(1);
        bank.set_pole(0, pole(hz, t60, RATE));
        bank.set_input(0, 1.0);
        bank.set_output(0, 1.0, 1.0);
        bank
    }

    #[test]
    fn impulse_rings_at_its_frequency_and_decays_by_its_t60() {
        let (hz, t60) = (440.0, 0.5);
        let mut bank = one_mode(hz, t60);
        let n = (t60 * RATE) as usize;
        let mut out = vec![0.0f32; n + 1];
        out[0] = bank.tick(0..1, &[1.0]).0;
        for y in &mut out[1..] {
            *y = bank.tick(0..1, &[0.0]).0;
        }
        assert_eq!(out[0], 0.0, "starts at zero: no step");
        // The analytic response g·rⁿ·sin(ωn), to f32 rounding.
        let r = radius(t60, RATE) as f64;
        let w = core::f64::consts::TAU * hz as f64 / RATE as f64;
        for (i, &y) in out.iter().enumerate().step_by(997) {
            let want = r.powi(i as i32) * (w * i as f64).sin();
            assert!((y as f64 - want).abs() < 1e-4, "sample {i}: {y} vs {want}");
        }
        // After T60 the envelope is 60 dB down.
        let e = bank.lane(0).energy()[0].sqrt();
        assert!(
            (20.0 * e.log10() + 60.0).abs() < 0.1,
            "{} dB",
            20.0 * e.log10()
        );
    }

    #[test]
    fn retuning_keeps_the_amplitude() {
        let mut bank = one_mode(300.0, 100.0);
        bank.tick(0..1, &[1.0]);
        for _ in 0..1000 {
            bank.tick(0..1, &[0.0]);
        }
        let before = bank.lane(0).energy()[0];
        bank.set_pole(0, pole(3000.0, 100.0, RATE));
        bank.tick(0..1, &[0.0]);
        let after = bank.lane(0).energy()[0];
        // One sample of a 100 s decay: r² ≈ 1 − 3e-6.
        assert!((after / before - 1.0).abs() < 1e-5, "{before} → {after}");
    }

    #[test]
    fn unit_energy_gain_gives_unit_energy() {
        for t60 in [0.05, 0.5, 4.0] {
            let r = radius(t60, RATE);
            let mut bank = one_mode(1000.0, t60);
            bank.set_input(0, unit_energy_gain(r));
            let mut energy = bank.tick(0..1, &[1.0]).0.powi(2) as f64;
            for _ in 0..(t60 * RATE * 2.0) as usize {
                energy += (bank.tick(0..1, &[0.0]).0 as f64).powi(2);
            }
            assert!((energy - 1.0).abs() < 0.01, "T60 {t60}: energy {energy}");
        }
    }

    #[test]
    fn outputs_glide_in_a_straight_line_and_land_exactly() {
        let mut bank = one_mode(1000.0, 100.0);
        bank.set_output(1, 0.0, 0.0);
        bank.tick(0..1, &[1.0]);
        bank.glide_outputs(0, 0.0, 0.5, 100);
        let mut last = 1.0f32;
        for _ in 0..99 {
            bank.tick(0..1, &[0.0]);
            let l = bank.lane(0).left.to_array()[0];
            assert!(l < last && l > 0.0, "{l}");
            last = l;
        }
        bank.tick(0..1, &[0.0]);
        assert_eq!(bank.lane(0).left.to_array()[0], 0.0);
        assert_eq!(bank.lane(0).right.to_array()[0], 0.5);
    }

    #[test]
    fn modes_near_nyquist_are_muted() {
        assert_eq!(pole(0.46 * RATE, 1.0, RATE), (0.0, 0.0));
        assert_eq!(pole(0.0, 1.0, RATE), (0.0, 0.0));
        assert_eq!(pole(100.0, 0.0, RATE), (0.0, 0.0));
    }

    #[test]
    fn settle_snaps_silence_to_zero() {
        let mut bank = one_mode(1000.0, 0.01);
        bank.tick(0..1, &[1.0]);
        for _ in 0..48000 {
            bank.tick(0..1, &[0.0]);
        }
        assert_eq!(bank.settle(0..1), 0.0);
        assert_eq!(bank.lane(0).energy(), [0.0; 4]);
    }
}
