//! How the input plucks: finding hits, and splitting a sound into its hits and the
//! part that is held.
//!
//! Each band (and the whole signal) has one [`Detector`]. It follows the signal with
//! two envelopes:
//!
//! ```text
//!  |x|  ▲  fast: jumps up at once, falls in 8 ms        hit: fast > ratio × slow
//!       │ ╭╮                                            │
//!       │ │╰╮   ╭╮                                      ▼ 1 ms later: pluck, as loud
//!       │─┴─┴───┴┴──── slow: the mean over 25 ms           as the hit's peak
//!       └──────────────────▶ t
//! ```
//!
//! - A **hit** is the fast envelope rising above `ratio` times the slow one (Sensitivity
//!   sets the ratio) while the signal rises, above a floor of −60 dBFS. The detector then waits 1 ms, keeps the
//!   hit's peak, and reports it as the pluck's strength. After a hit it stays deaf for
//!   40 ms, so a snare's rattle or a flam is one hit.
//! - The **held part** of the sound is the signal times `min(1, slow / (⅔·fast))²`: about
//!   1 on a sustained tone (where the mean of |x| is ⅔ of its peak), near 0 while a hit
//!   rises. That is what a vowel or a pad feeds the whiskers with (Sustain); a drum
//!   hit gives almost none.

/// Waiting after a hit before plucking, to catch its peak (seconds).
pub const PEAK_WINDOW: f32 = 0.001;
/// Deaf time after a hit (seconds).
pub const REFRACTORY: f32 = 0.040;
/// Hits quieter than this (peak, linear) are ignored: −60 dBFS.
pub const FLOOR: f32 = 0.001;
/// The mean of |sin| over its peak, 2/π: a steady tone's slow/fast ratio.
const STEADY: f32 = 2.0 / core::f32::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Detector {
    fast: f32,
    slow: f32,
    fast_release: f32,
    slow_coefficient: f32,
    /// Samples until the pluck is reported (0: not waiting).
    window: u32,
    peak: f32,
    /// Samples of deafness left.
    deaf: u32,
    window_len: u32,
    deaf_len: u32,
}

/// What one sample of a band gives.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    /// A pluck's strength (the hit's peak, linear), on the sample it fires.
    pub pluck: Option<f32>,
    /// The held part of this sample.
    pub held: f32,
}

impl Detector {
    pub fn new(sample_rate: f32) -> Self {
        let pole = |seconds: f32| 1.0 - (-1.0 / (seconds * sample_rate)).exp();
        Self {
            fast: 0.0,
            slow: 0.0,
            fast_release: pole(0.008),
            slow_coefficient: pole(0.025),
            window: 0,
            peak: 0.0,
            deaf: 0,
            window_len: (PEAK_WINDOW * sample_rate).round().max(1.0) as u32,
            deaf_len: (REFRACTORY * sample_rate).round() as u32,
        }
    }

    /// `ratio`: how far the fast envelope must rise over the slow one to be a hit.
    #[inline]
    pub fn tick(&mut self, x: f32, ratio: f32) -> Tick {
        let a = x.abs();
        // Only a rising signal can start a hit: a decaying one may still stand above
        // the slow mean (a lone click does, for tens of ms) but is no new hit.
        let rising = a > self.fast;
        self.fast = if a > self.fast {
            a
        } else {
            self.fast + self.fast_release * (a - self.fast)
        };
        self.slow += self.slow_coefficient * (a - self.slow);
        // Flush: both settle to exact zero in silence.
        if self.fast < 1e-12 {
            self.fast = 0.0;
        }
        if self.slow < 1e-12 {
            self.slow = 0.0;
        }

        let mut pluck = None;
        if self.window > 0 {
            self.peak = self.peak.max(self.fast);
            self.window -= 1;
            if self.window == 0 {
                pluck = Some(self.peak);
            }
        } else if self.deaf > 0 {
            self.deaf -= 1;
        } else if rising && self.fast > FLOOR && self.fast > ratio * self.slow {
            self.window = self.window_len;
            self.peak = self.fast;
            self.deaf = self.deaf_len;
        }

        let steadiness = if self.fast > 0.0 {
            (self.slow / (STEADY * self.fast)).min(1.0)
        } else {
            0.0
        };
        Tick {
            pluck,
            held: x * steadiness * steadiness,
        }
    }

    /// The fast envelope: the signal's recent peak.
    pub fn level(&self) -> f32 {
        self.fast
    }

    pub fn reset(&mut self) {
        self.fast = 0.0;
        self.slow = 0.0;
        self.window = 0;
        self.peak = 0.0;
        self.deaf = 0;
    }
}

/// Sensitivity (0..1) to the hit ratio: 0 needs an 18 dB jump (8×), 1 only 2.3 dB
/// (1.3×). Geometric in between.
pub fn ratio(sensitivity: f32) -> f32 {
    let s = sensitivity.clamp(0.0, 1.0);
    8f32.powf(1.0 - s) * 1.3f32.powf(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn run(x: &[f32], sensitivity: f32) -> (Vec<(usize, f32)>, Vec<f32>) {
        let mut d = Detector::new(RATE);
        let mut plucks = Vec::new();
        let mut held = Vec::new();
        for (i, &s) in x.iter().enumerate() {
            let t = d.tick(s, ratio(sensitivity));
            if let Some(p) = t.pluck {
                plucks.push((i, p));
            }
            held.push(t.held);
        }
        (plucks, held)
    }

    #[test]
    fn clicks_pluck_once_each_one_millisecond_late_with_their_peak() {
        let mut x = vec![0.0f32; 48000];
        for k in 0..8 {
            x[1000 + k * 6000] = 0.5;
        }
        let (plucks, _) = run(&x, 0.6);
        assert_eq!(plucks.len(), 8);
        for (k, &(i, p)) in plucks.iter().enumerate() {
            assert_eq!(i, 1000 + k * 6000 + 48);
            assert_eq!(p, 0.5);
        }
    }

    #[test]
    fn a_steady_tone_is_held_and_never_hits_after_its_start() {
        let x: Vec<f32> = (0..48000).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
        let (plucks, held) = run(&x, 0.6);
        assert!(plucks.len() <= 1, "{plucks:?}");
        let tail = &held[24000..];
        let gain =
            tail.iter().map(|v| v * v).sum::<f32>() / x[24000..].iter().map(|v| v * v).sum::<f32>();
        assert!(gain > 0.8, "held share {gain}");
    }

    #[test]
    fn silence_settles_to_exact_zero() {
        let mut d = Detector::new(RATE);
        d.tick(1.0, 2.0);
        for _ in 0..48000 * 2 {
            d.tick(0.0, 2.0);
        }
        assert_eq!((d.fast, d.slow), (0.0, 0.0));
    }
}
