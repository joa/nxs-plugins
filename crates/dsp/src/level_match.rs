//! Keeps a process as loud as its input: an adaptive loudness trim.
//!
//! Some processes change loudness in ways no fixed trim can follow: a resonance
//! gains 40 dB on a tone that lands on it and nothing on one that misses it, and a
//! band-pass loses more on a bass than on a voice. [`LevelMatch`] measures both
//! sides and trims the output toward the input's loudness:
//!
//! ```text
//!   input  ─► K-weight ─► power ─┐ averaged over TAU, tails and gaps included
//!                                ├─► target = 10·log10(in / out) dB
//!   output ─► K-weight ─► power ─┘   kept within start + [−48, +18] dB
//!
//!   trim ── moves toward the target at 240 dB/s down, 6 dB/s up,
//!           and only while the input is above −60 dB
//! ```
//!
//! - **K-weighted, both channels summed in power,** as loudness is measured. A mono
//!   sum would read a decorrelated stereo output (a reverb's) 3 dB low.
//! - **It starts at a static trim,** the process's trim on pink noise, so it begins
//!   close and only has to correct.
//! - **Down fast, up slowly:** a tone that suddenly rings a resonance is pulled down
//!   within tens of milliseconds, and gaps and decays never make the trim climb
//!   quickly. While the input is quiet the trim holds.
//!
//! The numbers were chosen in Nine Lives' lab (`docs/nine-lives.md`, "The loudness
//! match"): echoes land within ±1.5 LU on bursts, drum loops and vocals, and the
//! trim's spread under drums and vocals is under 3 dB. A single click can't be
//! matched: the input clears the gate for one chunk only, so the start trim stands.

use crate::KWeighting;

/// Samples per control step.
pub const CHUNK: usize = 64;
/// Averaging time of both powers, seconds.
pub const TAU: f64 = 2.0;
/// Trim limits around the start trim, dB.
pub const RANGE_UP: f32 = 18.0;
pub const RANGE_DOWN: f32 = 48.0;
/// Slew limits, dB per second.
pub const DOWN_DB_PER_S: f32 = 240.0;
pub const UP_DB_PER_S: f32 = 6.0;
/// The trim moves only while the input chunk's K-weighted power is above this
/// (−60 dB).
pub const GATE: f64 = 1e-6;

#[derive(Clone, Debug)]
pub struct LevelMatch {
    k_in: [KWeighting; 2],
    k_out: [KWeighting; 2],
    p_in: f64,
    p_out: f64,
    avg_in: f64,
    avg_out: f64,
    coefficient: f64,
    count: usize,
    start_db: f32,
    trim_db: f32,
    step_down: f32,
    step_up: f32,
}

impl LevelMatch {
    pub fn new(sample_rate: f32, start_db: f32) -> Self {
        let rate = sample_rate as f64;
        let dt = CHUNK as f32 / sample_rate;
        Self {
            k_in: [KWeighting::new(rate), KWeighting::new(rate)],
            k_out: [KWeighting::new(rate), KWeighting::new(rate)],
            p_in: 0.0,
            p_out: 0.0,
            avg_in: 0.0,
            avg_out: 0.0,
            coefficient: 1.0 - (-(CHUNK as f64) / (TAU * rate)).exp(),
            count: 0,
            start_db,
            trim_db: start_db,
            step_down: DOWN_DB_PER_S * dt,
            step_up: UP_DB_PER_S * dt,
        }
    }

    /// The trim in dB, for the output sample just measured.
    pub fn trim_db(&self) -> f32 {
        self.trim_db
    }

    /// Measures one stereo sample of the input and of the (untrimmed) output.
    /// Returns the trim, in dB, to apply to this output sample.
    #[inline]
    pub fn tick(&mut self, input: [f32; 2], output: [f32; 2]) -> f32 {
        for c in 0..2 {
            let a = self.k_in[c].tick(input[c] as f64);
            let b = self.k_out[c].tick(output[c] as f64);
            self.p_in += a * a;
            self.p_out += b * b;
        }
        self.count += 1;
        if self.count == CHUNK {
            self.step();
        }
        self.trim_db
    }

    fn step(&mut self) {
        let n = CHUNK as f64;
        let (input, output) = (self.p_in / n, self.p_out / n);
        self.p_in = 0.0;
        self.p_out = 0.0;
        self.count = 0;
        let k = self.coefficient;
        self.avg_in += k * (input - self.avg_in);
        self.avg_out += k * (output - self.avg_out);
        // A long silence would take the averages into the slow subnormal range (and
        // a one-pole there can stick at the smallest subnormal): snap them to zero.
        for avg in [&mut self.avg_in, &mut self.avg_out] {
            if *avg < 1e-30 {
                *avg = 0.0;
            }
        }
        // Channels are summed, so the gate compares with twice a channel's power.
        if input > 2.0 * GATE && self.avg_out > 1e-15 {
            let target = (10.0 * (self.avg_in / self.avg_out).log10()) as f32;
            let target = target.clamp(self.start_db - RANGE_DOWN, self.start_db + RANGE_UP);
            self.trim_db += (target - self.trim_db).clamp(-self.step_down, self.step_up);
        }
    }

    /// Back to what `new` built.
    pub fn reset(&mut self) {
        for k in self.k_in.iter_mut().chain(&mut self.k_out) {
            k.reset();
        }
        self.p_in = 0.0;
        self.p_out = 0.0;
        self.avg_in = 0.0;
        self.avg_out = 0.0;
        self.count = 0;
        self.trim_db = self.start_db;
    }

    /// A new start trim (another process): the trim starts over from it.
    pub fn restart(&mut self, start_db: f32) {
        self.start_db = start_db;
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise::Noise;

    const RATE: f32 = 48_000.0;

    fn noise(seconds: f32, seed: u32) -> Vec<f32> {
        let mut n = Noise::new(seed);
        (0..(seconds * RATE) as usize)
            .map(|_| 0.3 * n.white())
            .collect()
    }

    /// Runs `x` through a fixed gain `g` and the match; returns the trim at the end.
    fn settle(x: &[f32], g: f32, start: f32) -> f32 {
        let mut m = LevelMatch::new(RATE, start);
        for &v in x {
            m.tick([v, v], [g * v, g * v]);
        }
        m.trim_db()
    }

    #[test]
    fn a_fixed_gain_is_undone() {
        let x = noise(12.0, 1);
        for (g_db, start) in [(-6.0f32, 0.0f32), (10.0, 0.0), (-20.0, 5.0)] {
            let trim = settle(&x, 10f32.powf(g_db / 20.0), start);
            assert!((trim + g_db).abs() < 0.3, "gain {g_db} dB: trim {trim}");
        }
    }

    #[test]
    fn the_trim_stays_in_its_range() {
        let x = noise(30.0, 2);
        assert!((settle(&x, 1e-3, 0.0) - RANGE_UP).abs() < 1e-3);
        assert!((settle(&x, 1e4, 0.0) + RANGE_DOWN).abs() < 1e-3);
    }

    #[test]
    fn it_turns_down_fast_and_up_slowly() {
        let x = noise(4.0, 3);
        // +30 dB: down at 240 dB/s, with the average still catching up; the trim is
        // at least 12 dB down within 0.25 s.
        let mut m = LevelMatch::new(RATE, 0.0);
        for &v in &x[..(0.25 * RATE) as usize] {
            m.tick([v, v], [31.6 * v, 31.6 * v]);
        }
        assert!(m.trim_db() < -12.0, "{}", m.trim_db());
        // −30 dB: up at no more than 6 dB/s.
        let mut m = LevelMatch::new(RATE, 0.0);
        for &v in &x[..RATE as usize] {
            m.tick([v, v], [0.0316 * v, 0.0316 * v]);
        }
        assert!(m.trim_db() <= 6.0 + 0.1, "{}", m.trim_db());
    }

    #[test]
    fn silence_holds_the_trim_and_reset_restores_the_start() {
        let mut m = LevelMatch::new(RATE, -4.0);
        for _ in 0..RATE as usize {
            assert_eq!(m.tick([0.0; 2], [0.0; 2]), -4.0);
        }
        for &v in &noise(2.0, 4) {
            m.tick([v, v], [0.1 * v, 0.1 * v]);
        }
        assert!(m.trim_db() > -4.0);
        m.reset();
        assert_eq!(m.trim_db(), -4.0);
    }
}
