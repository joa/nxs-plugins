//! Loudness as ITU-R BS.1770 defines it, in the "EBU Mode" of EBU Tech 3341.
//!
//! Loudness is the mean power of the signal after a "K" weighting filter, which
//! mimics how the head and ear colour sound: a high shelf (+4 dB above ~2 kHz) and a
//! high-pass (below ~40 Hz). Channels are summed in power, then
//!
//! ```text
//! L = −0.691 + 10·log10(Σ mean(K(x)²))      LUFS
//! ```
//!
//! The −0.691 cancels the filter's gain at 1 kHz, so a 1 kHz sine with peaks at
//! −23 dBFS in both channels reads −23 LUFS.
//!
//! Three time scales (Tech 3341 §2.2):
//!
//! ```text
//!   momentary   M   last 0.4 s, ungated
//!   short-term  S   last 3 s, ungated
//!   integrated  I   400 ms blocks every 100 ms, gated twice:
//!                   drop blocks below −70 LUFS, then below (their mean − 10 LU)
//! ```
//!
//! Everything advances in 100 ms steps: the meter sums K-weighted power per step and
//! keeps the last 30 steps, so M is the newest 4 and S all 30. The gate needs every
//! block's loudness since the measurement began; instead of a growing list, blocks go
//! into a fixed histogram (0.02 LU bins from −70 to +10 LUFS) that keeps both the
//! count and the summed power per bin. The integrated value then needs no
//! allocation, and its only error is where the relative gate cuts through a bin.

use std::f64::consts::PI;

/// The constant that makes a 1 kHz sine read its peak level (BS.1770, eq. 2).
const OFFSET: f64 = -0.691;
/// Below this a block is silence and never counts (BS.1770 §2.8).
pub const ABSOLUTE_GATE: f64 = -70.0;
/// Blocks this far below the absolute-gated loudness are dropped (Tech 3341 §2.3).
pub const RELATIVE_GATE: f64 = -10.0;
/// Steps of 100 ms in the short-term window.
const STEPS_SHORT: usize = 30;
/// Steps of 100 ms in the momentary window and in one gating block.
const STEPS_MOMENTARY: usize = 4;
const BIN_LU: f64 = 0.02;
const BIN_TOP: f64 = 10.0;
const BINS: usize = ((BIN_TOP - ABSOLUTE_GATE) / BIN_LU) as usize;

/// LUFS of a channel-summed mean square, or −∞ for silence.
pub fn power_to_lufs(power: f64) -> f64 {
    if power > 0.0 {
        OFFSET + 10.0 * power.log10()
    } else {
        f64::NEG_INFINITY
    }
}

/// The mean square that reads `lufs`.
pub fn lufs_to_power(lufs: f64) -> f64 {
    10f64.powf((lufs - OFFSET) / 10.0)
}

/// A biquad in double precision: the K filter's high-pass sits at 38 Hz, where
/// single-precision coefficients lose most of their digits.
#[derive(Clone, Copy, Debug, Default)]
struct Biquad64 {
    b: [f64; 3],
    a: [f64; 2],
    s: [f64; 2],
}

impl Biquad64 {
    #[inline]
    fn tick(&mut self, x: f64) -> f64 {
        // Transposed direct form II.
        let y = self.b[0] * x + self.s[0];
        self.s[0] = self.b[1] * x - self.a[0] * y + self.s[1];
        self.s[1] = self.b[2] * x - self.a[1] * y;
        // Snap a silent tail to zero before it reaches the slow denormal range.
        for s in &mut self.s {
            if s.abs() < 1e-20 {
                *s = 0.0;
            }
        }
        y
    }
}

/// The two K-weighting stages for one channel, for any sample rate.
///
/// BS.1770 lists the coefficients for 48 kHz only. These are the analog prototypes
/// they come from (as recovered in libebur128), mapped with the bilinear transform
/// and pre-warping. At 48 kHz they reproduce the published coefficients to about
/// 1e-8, which a test checks.
#[derive(Clone, Copy, Debug)]
pub struct KWeighting {
    shelf: Biquad64,
    high_pass: Biquad64,
}

impl KWeighting {
    pub fn new(sample_rate: f64) -> Self {
        // Stage 1: high shelf, +4 dB.
        let (f0, gain_db, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
        let k = (PI * f0 / sample_rate).tan();
        let vh = 10f64.powf(gain_db / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        let shelf = Biquad64 {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            s: [0.0; 2],
        };
        // Stage 2: second-order high-pass ("RLB" weighting).
        let (f0, q) = (38.13547087602444, 0.5003270373238773);
        let k = (PI * f0 / sample_rate).tan();
        let a0 = 1.0 + k / q + k * k;
        let high_pass = Biquad64 {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            s: [0.0; 2],
        };
        Self { shelf, high_pass }
    }

    #[inline]
    pub fn tick(&mut self, x: f64) -> f64 {
        self.high_pass.tick(self.shelf.tick(x))
    }

    /// Power gain |H|² at `hz`, for weighting a spectrum the way the meter weights
    /// a signal.
    pub fn power_gain(&self, hz: f64, sample_rate: f64) -> f64 {
        let w = 2.0 * PI * hz / sample_rate;
        let gain = |q: &Biquad64| {
            // |B(e^jw)|² / |A(e^jw)|²
            let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
            let br = q.b[0] + q.b[1] * c1 + q.b[2] * c2;
            let bi = -q.b[1] * s1 - q.b[2] * s2;
            let ar = 1.0 + q.a[0] * c1 + q.a[1] * c2;
            let ai = -q.a[0] * s1 - q.a[1] * s2;
            (br * br + bi * bi) / (ar * ar + ai * ai)
        };
        gain(&self.shelf) * gain(&self.high_pass)
    }

    pub fn reset(&mut self) {
        self.shelf.s = [0.0; 2];
        self.high_pass.s = [0.0; 2];
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bin {
    count: u32,
    power: f64,
}

/// A stereo loudness meter: momentary, short-term and gated integrated loudness.
///
/// Allocates once in `new` (the gating histogram); never after.
pub struct LoudnessMeter {
    weighting: [KWeighting; 2],
    step_len: usize,
    step_pos: usize,
    step_sum: f64,
    /// Mean square of each of the last 30 steps, newest at `ring_pos − 1`.
    ring: [f64; STEPS_SHORT],
    ring_pos: usize,
    histogram: Box<[Bin]>,
    /// Blocks counted into the integrated value since its last reset.
    blocks: u64,
    /// Steps since the integrated measurement started: a block needs 4 of them.
    integrating_steps: usize,
    running: bool,
}

impl LoudnessMeter {
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = sample_rate as f64;
        Self {
            weighting: [KWeighting::new(sample_rate); 2],
            step_len: ((sample_rate * 0.1).round() as usize).max(1),
            step_pos: 0,
            step_sum: 0.0,
            ring: [0.0; STEPS_SHORT],
            ring_pos: 0,
            histogram: vec![Bin::default(); BINS].into_boxed_slice(),
            blocks: 0,
            integrating_steps: 0,
            running: true,
        }
    }

    /// Feeds one stereo sample. Returns true when it completed a 100 ms step, which
    /// is when the readings change.
    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> bool {
        let l = self.weighting[0].tick(left as f64);
        let r = self.weighting[1].tick(right as f64);
        self.step_sum += l * l + r * r;
        self.step_pos += 1;
        if self.step_pos < self.step_len {
            return false;
        }
        let mean = self.step_sum / self.step_len as f64;
        self.step_sum = 0.0;
        self.step_pos = 0;
        self.ring[self.ring_pos] = mean;
        self.ring_pos = (self.ring_pos + 1) % STEPS_SHORT;
        if self.running {
            self.integrating_steps = (self.integrating_steps + 1).min(1 << 30);
            // A gating block is the last 4 steps: 400 ms, a new one every 100 ms (75%
            // overlap). Blocks that started before the measurement are incomplete.
            if self.integrating_steps >= STEPS_MOMENTARY {
                self.add_block(self.mean_of_last(STEPS_MOMENTARY));
            }
        }
        true
    }

    /// Feeds a block of stereo samples.
    pub fn process(&mut self, left: &[f32], right: &[f32]) {
        for (&l, &r) in left.iter().zip(right) {
            self.tick(l, r);
        }
    }

    /// Mean square of the last `steps` steps. Until that many have passed, the
    /// missing ones count as silence, like a sliding window over a silent past.
    fn mean_of_last(&self, steps: usize) -> f64 {
        let mut sum = 0.0;
        for i in 1..=steps {
            sum += self.ring[(self.ring_pos + STEPS_SHORT - i) % STEPS_SHORT];
        }
        sum / steps as f64
    }

    fn add_block(&mut self, power: f64) {
        let lufs = power_to_lufs(power);
        if lufs <= ABSOLUTE_GATE {
            return;
        }
        let index = (((lufs - ABSOLUTE_GATE) / BIN_LU) as usize).min(BINS - 1);
        let bin = &mut self.histogram[index];
        bin.count += 1;
        bin.power += power;
        self.blocks += 1;
    }

    /// Momentary loudness, LUFS: the last 400 ms.
    pub fn momentary(&self) -> f64 {
        power_to_lufs(self.mean_of_last(STEPS_MOMENTARY))
    }

    /// Short-term loudness, LUFS: the last 3 s.
    pub fn short_term(&self) -> f64 {
        power_to_lufs(self.mean_of_last(STEPS_SHORT))
    }

    /// Mean power of the blocks that pass both gates, or 0 before the first one.
    pub fn integrated_power(&self) -> f64 {
        if self.blocks == 0 {
            return 0.0;
        }
        let (count, power) = self
            .histogram
            .iter()
            .fold((0u64, 0.0), |(c, p), b| (c + b.count as u64, p + b.power));
        let relative = power_to_lufs(power / count as f64) + RELATIVE_GATE;
        // The bins at or above the relative gate. A bin counts when its centre does.
        let first = ((relative - ABSOLUTE_GATE) / BIN_LU - 0.5).ceil().max(0.0) as usize;
        let (count, power) = self.histogram[first.min(BINS)..]
            .iter()
            .fold((0u64, 0.0), |(c, p), b| (c + b.count as u64, p + b.power));
        if count == 0 {
            0.0
        } else {
            power / count as f64
        }
    }

    /// Integrated (programme) loudness, LUFS, gated as BS.1770 specifies. −∞ until a
    /// block above −70 LUFS has passed.
    pub fn integrated(&self) -> f64 {
        power_to_lufs(self.integrated_power())
    }

    /// Pauses or resumes the integrated measurement (Tech 3341 §2.2: "stand-by").
    /// Momentary and short-term keep running.
    pub fn set_running(&mut self, running: bool) {
        if running && !self.running {
            // Blocks straddling the pause would mix paused audio in.
            self.integrating_steps = 0;
        }
        self.running = running;
    }

    /// Starts the integrated measurement over.
    pub fn reset_integrated(&mut self) {
        self.histogram.fill(Bin::default());
        self.blocks = 0;
        self.integrating_steps = 0;
    }

    /// Clears everything: filters, windows and the integrated measurement.
    pub fn reset(&mut self) {
        for w in &mut self.weighting {
            w.reset();
        }
        self.step_pos = 0;
        self.step_sum = 0.0;
        self.ring = [0.0; STEPS_SHORT];
        self.ring_pos = 0;
        self.reset_integrated();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_weighting_matches_the_published_48_khz_coefficients() {
        // BS.1770-4, Annex 1, tables 1 and 2.
        let k = KWeighting::new(48000.0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-8;
        assert!(close(k.shelf.b[0], 1.53512485958697));
        assert!(close(k.shelf.b[1], -2.69169618940638));
        assert!(close(k.shelf.b[2], 1.19839281085285));
        assert!(close(k.shelf.a[0], -1.69065929318241));
        assert!(close(k.shelf.a[1], 0.73248077421585));
        assert!(close(k.high_pass.a[0], -1.99004745483398));
        assert!(close(k.high_pass.a[1], 0.99007225036621));
    }

    fn tone(sample_rate: f32, dbfs: f64, seconds: f64) -> Vec<f32> {
        let amplitude = 10f64.powf(dbfs / 20.0);
        let n = (seconds * sample_rate as f64).round() as usize;
        (0..n)
            .map(|i| (amplitude * (2.0 * PI * 1000.0 * i as f64 / sample_rate as f64).sin()) as f32)
            .collect()
    }

    #[test]
    fn a_minus_23_dbfs_tone_reads_minus_23_lufs_at_common_rates() {
        for rate in [44100.0, 48000.0, 88200.0, 96000.0] {
            let x = tone(rate, -23.0, 20.0);
            let mut meter = LoudnessMeter::new(rate);
            meter.process(&x, &x);
            for (name, value) in [
                ("M", meter.momentary()),
                ("S", meter.short_term()),
                ("I", meter.integrated()),
            ] {
                assert!((value + 23.0).abs() < 0.05, "{rate} Hz {name}: {value}");
            }
        }
    }

    #[test]
    fn silence_has_no_integrated_loudness() {
        let mut meter = LoudnessMeter::new(48000.0);
        let x = vec![0.0; 48000];
        meter.process(&x, &x);
        assert_eq!(meter.integrated(), f64::NEG_INFINITY);
    }
}
