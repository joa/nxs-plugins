//! A lookahead limiter that holds the true peak (not just the samples) under a
//! ceiling.
//!
//! ```text
//!  in ─┬────────────────────────── delay D ────────────────── × ── out
//!      └─ true peak (4×) ─ needed gain ─ min over W+2K+1 ─ release ─ mean over W ─┘
//! ```
//!
//! For every stretch between two samples the 4× detector (`true_peak`) reports the
//! highest point of the reconstructed wave; the gain that stretch needs is
//! ceiling/peak. Taking the minimum over W+2K+1 reports and then averaging over W
//! gives a gain curve that starts falling ahead of a peak, sits at or below the
//! needed gain for K samples either side of it, and never ramps faster than a
//! straight line over W samples. The minimum first and the mean after is what makes
//! it safe: every value the mean takes is already at or below what the peak needs.
//!
//! Why K: the wave between two samples is reconstructed from the samples around
//! them. If the gain were only low enough at the peak itself, the samples just
//! before it (still on the way down) would carry more level into the
//! reconstruction, and the output's true peak would overshoot: 0.17 dB on 0 dBFS
//! white noise with K = 0. Holding the gain flat for K samples around the peak
//! makes the neighbourhood that matters scale as one.
//!
//! The detector is two: the meter's own (`TruePeak::new`, BS.1770's plain 4× maximum)
//! and `TruePeak::precise` (a longer kernel, crests refined between the 4× points),
//! and the needed gain follows the larger reading. With the meter's alone, a 16×
//! measurement found overs of up to 0.4 dB: the crest fell between its points. With
//! the precise one alone, the meter found overs of 0.3 dB on full-band noise: near
//! Nyquist, kernels of different lengths disagree about where the wave goes, and
//! there the output has to satisfy both.
//!
//! Timing: the detector reports the stretch after sample n − 32 when sample n
//! arrives (`true_peak::PRECISE_DELAY`). The gain for sample a covers every stretch within K
//! of it once the detector has seen a + 32 + K and the mean has run W more samples,
//! so audio is delayed by D = W + K + PRECISE_DELAY − 1. That delay is the latency.

use crate::true_peak::{self, TruePeak};

/// Lookahead (attack) time.
pub const LOOKAHEAD_SECONDS: f64 = 0.0015;
/// Samples either side of a peak held at its gain (see the module notes).
const GUARD: usize = 8;
/// Release time constant.
const RELEASE_SECONDS: f64 = 0.1;

pub struct Limiter {
    /// Per channel: the meter's detector and the precise one (see the notes).
    detectors: [TruePeak; 2],
    precise: [TruePeak; 2],
    /// The meter reads `PRECISE_DELAY − DELAY` samples sooner; its readings wait here.
    meter_delay: Vec<f32>,
    meter_pos: usize,
    window: usize,
    delay: usize,
    /// Delayed audio, ring of `delay + 1` frames per channel.
    audio: [Vec<f32>; 2],
    audio_pos: usize,
    /// Sliding minimum of the needed gain over W+2K+1 reports: a monotonic deque of
    /// (index, gain), stored in a ring.
    deque: Vec<(u64, f32)>,
    deque_head: usize,
    deque_len: usize,
    index: u64,
    released: f32,
    release: f32,
    /// The last W released gains and their sum, for the moving average.
    ring: Vec<f32>,
    ring_pos: usize,
    sum: f64,
    /// Corrects the running sum's drift every W samples.
    since_resum: usize,
    ceiling: f32,
    /// Lowest gain applied since the last `take_reduction`.
    lowest: f32,
}

impl Limiter {
    /// The lookahead window W, samples.
    fn window_at(sample_rate: f32) -> usize {
        ((LOOKAHEAD_SECONDS * sample_rate as f64).round() as usize).max(8)
    }

    /// Latency at `sample_rate`, samples, without building a limiter:
    /// D = W + K + PRECISE_DELAY − 1 (see the module notes).
    pub fn latency_at(sample_rate: f32) -> usize {
        Self::window_at(sample_rate) + GUARD + true_peak::PRECISE_DELAY - 1
    }

    pub fn new(sample_rate: f32) -> Self {
        let window = Self::window_at(sample_rate);
        let delay = Self::latency_at(sample_rate);
        Self {
            detectors: [TruePeak::new(), TruePeak::new()],
            precise: [TruePeak::precise(), TruePeak::precise()],
            meter_delay: vec![0.0; true_peak::PRECISE_DELAY - true_peak::DELAY],
            meter_pos: 0,
            window,
            delay,
            audio: [vec![0.0; delay + 1], vec![0.0; delay + 1]],
            audio_pos: 0,
            deque: vec![(0, 1.0); window + 2 * GUARD + 2],
            deque_head: 0,
            deque_len: 0,
            index: 0,
            released: 1.0,
            release: (1.0 - (-1.0 / (RELEASE_SECONDS * sample_rate as f64)).exp()) as f32,
            ring: vec![1.0; window],
            ring_pos: 0,
            sum: window as f64,
            since_resum: 0,
            ceiling: 1.0,
            lowest: 1.0,
        }
    }

    /// Latency in samples: the audio delay.
    pub fn latency(&self) -> usize {
        self.delay
    }

    /// Ceiling as a linear amplitude (true peak).
    pub fn set_ceiling(&mut self, ceiling: f32) {
        self.ceiling = ceiling.max(1e-4);
    }

    /// Takes the next stereo frame, returns the limited frame `latency()` samples
    /// later.
    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> (f32, f32) {
        // Both estimates of the same stretch: the meter's, delayed to line up with
        // the precise one, and the precise one. The larger wins.
        let meter = self.detectors[0]
            .tick(left)
            .max(self.detectors[1].tick(right));
        let late = core::mem::replace(&mut self.meter_delay[self.meter_pos], meter);
        self.meter_pos = (self.meter_pos + 1) % self.meter_delay.len();
        let peak = late
            .max(self.precise[0].tick(left))
            .max(self.precise[1].tick(right));
        let needed = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };

        // Sliding minimum over the last W+2K+1 reports (monotonic deque).
        let cap = self.deque.len();
        while self.deque_len > 0 {
            let last = (self.deque_head + self.deque_len - 1) % cap;
            if self.deque[last].1 >= needed {
                self.deque_len -= 1;
            } else {
                break;
            }
        }
        self.deque[(self.deque_head + self.deque_len) % cap] = (self.index, needed);
        self.deque_len += 1;
        let oldest_allowed = self.index.saturating_sub((self.window + 2 * GUARD) as u64);
        while self.deque[self.deque_head].0 < oldest_allowed {
            self.deque_head = (self.deque_head + 1) % cap;
            self.deque_len -= 1;
        }
        let held = self.deque[self.deque_head].1;
        self.index += 1;

        // Instant to go down (the mean does the ramp), exponential to come back.
        self.released = (self.released + (1.0 - self.released) * self.release).min(held);

        // Mean over the last W.
        self.sum += (self.released - self.ring[self.ring_pos]) as f64;
        self.ring[self.ring_pos] = self.released;
        self.ring_pos = (self.ring_pos + 1) % self.window;
        self.since_resum += 1;
        if self.since_resum >= 4096 {
            self.sum = self.ring.iter().map(|&g| g as f64).sum();
            self.since_resum = 0;
        }
        let gain = (self.sum / self.window as f64) as f32;
        self.lowest = self.lowest.min(gain);

        // Delay line: write the new frame, read the one D samples back.
        let len = self.audio[0].len();
        self.audio[0][self.audio_pos] = left;
        self.audio[1][self.audio_pos] = right;
        self.audio_pos = (self.audio_pos + 1) % len;
        // After the write, audio_pos holds the oldest frame: D samples back.
        let (l, r) = (self.audio[0][self.audio_pos], self.audio[1][self.audio_pos]);
        (l * gain, r * gain)
    }

    /// The deepest gain reduction since the last call, dB (0 or negative).
    pub fn take_reduction_db(&mut self) -> f32 {
        let db = 20.0 * self.lowest.max(1e-6).log10();
        self.lowest = 1.0;
        db
    }

    pub fn reset(&mut self) {
        for d in self.detectors.iter_mut().chain(self.precise.iter_mut()) {
            d.reset();
        }
        self.meter_delay.fill(0.0);
        for a in &mut self.audio {
            a.fill(0.0);
        }
        self.audio_pos = 0;
        self.deque_len = 0;
        self.deque_head = 0;
        self.index = 0;
        self.released = 1.0;
        self.ring.fill(1.0);
        self.ring_pos = 0;
        self.sum = self.window as f64;
        self.lowest = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(limiter: &mut Limiter, x: &[f32]) -> Vec<f32> {
        x.iter().map(|&v| limiter.tick(v, v).0).collect()
    }

    #[test]
    fn quiet_audio_passes_unchanged_after_the_latency() {
        let mut l = Limiter::new(48000.0);
        let x: Vec<f32> = (0..4800).map(|n| 0.5 * (n as f32 * 0.05).sin()).collect();
        let y = run(&mut l, &x);
        let d = l.latency();
        for n in d..x.len() {
            assert_eq!(y[n], x[n - d]);
        }
    }

    #[test]
    fn full_scale_white_noise_stays_under_the_ceiling() {
        let mut l = Limiter::new(48000.0);
        l.set_ceiling(10f32.powf(-1.0 / 20.0));
        let mut state = 7u32;
        let x: Vec<f32> = (0..96000)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 8) as f32 / (1 << 23) as f32 - 1.0
            })
            .collect();
        let y = run(&mut l, &x);
        let mut tp = TruePeak::new();
        let peak = y
            .iter()
            .chain([0.0; 64].iter())
            .fold(0.0_f32, |m, &v| m.max(tp.tick(v)));
        let over = 20.0 * peak.log10() + 1.0;
        assert!(over < 0.01, "over the ceiling by {over} dB");
    }

    #[test]
    fn a_full_scale_square_burst_stays_under_the_ceiling() {
        let mut l = Limiter::new(48000.0);
        l.set_ceiling(10f32.powf(-1.0 / 20.0));
        let mut x = vec![0.0_f32; 24000];
        for (n, v) in x.iter_mut().enumerate().skip(4000).take(8000) {
            *v = if (n / 3) % 2 == 0 { 1.0 } else { -1.0 };
        }
        let y = run(&mut l, &x);
        let mut tp = TruePeak::new();
        let peak = y
            .iter()
            .chain([0.0; 64].iter())
            .fold(0.0_f32, |m, &v| m.max(tp.tick(v)));
        let over = 20.0 * peak.log10() + 1.0;
        assert!(over < 0.05, "over the ceiling by {over} dB");
    }
}
