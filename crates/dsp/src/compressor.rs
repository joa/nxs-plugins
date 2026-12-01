//! A gentle stereo-linked "glue" compressor for a mix bus.
//!
//! ```text
//!  L,R ─┬──────────────────────────────────────────── × gain ── out
//!       └─ high-pass ─ max(|L|,|R|) ─ dB ─ peak follower ─ curve ─┘
//! ```
//!
//! - **Linked**: one gain for both channels, from the louder one, so the stereo
//!   image never shifts.
//! - **Sidechain high-pass** (2nd order): sub-bass carries most of a mix's energy
//!   but little of its perceived level; without the filter, every kick would pull
//!   the whole mix down.
//! - **Feed-forward VCA**: the level is followed in dB with separate attack and
//!   release (a "decoupled" peak follower, Giannoulis, Massberg & Reiss, JAES 2012,
//!   §III), then a soft-knee curve turns it into gain.
//! - **Auto threshold**: the threshold sits a few dB above a slow average of the
//!   same level, so "Glue" means the same amount of compression whatever the mix
//!   level. The make-up gain is the slow average of the gain reduction, so the
//!   loudness stays where it was; the limiter after it takes care of peaks.

use crate::biquad::{Biquad, Coefficients, Shape};

const ATTACK_SECONDS: f32 = 0.010;
const RELEASE_SECONDS: f32 = 0.150;
const AVERAGE_SECONDS: f32 = 2.0;
const KNEE_DB: f32 = 6.0;
const SIDECHAIN_HZ: f64 = 90.0;

pub struct Compressor {
    sidechain: [Biquad; 2],
    attack: f32,
    release: f32,
    average_coefficient: f32,
    level_db: f32,
    average_db: f32,
    makeup_db: f32,
    ratio: f32,
    /// Threshold above the slow average level, dB.
    headroom_db: f32,
    lowest_gain_db: f32,
}

fn coefficient(seconds: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (seconds * sample_rate)).exp()
}

impl Compressor {
    pub fn new(sample_rate: f32) -> Self {
        let hp = Coefficients::matched(
            Shape::HighPass {
                hz: SIDECHAIN_HZ,
                q: std::f64::consts::FRAC_1_SQRT_2,
            },
            sample_rate as f64,
        );
        Self {
            sidechain: [Biquad::new(hp); 2],
            attack: coefficient(ATTACK_SECONDS, sample_rate),
            release: coefficient(RELEASE_SECONDS, sample_rate),
            average_coefficient: coefficient(AVERAGE_SECONDS, sample_rate),
            level_db: -120.0,
            average_db: -120.0,
            makeup_db: 0.0,
            ratio: 1.0,
            headroom_db: 6.0,
            lowest_gain_db: 0.0,
        }
    }

    /// Amount 0..1: ratio 1:1 to 4:1, threshold from 6 dB down to 2 dB above the
    /// average level.
    pub fn set_amount(&mut self, amount: f32) {
        let amount = amount.clamp(0.0, 1.0);
        self.ratio = 1.0 + 3.0 * amount;
        self.headroom_db = 6.0 - 4.0 * amount;
    }

    /// Static curve: gain change in dB for a level in dB, soft knee.
    fn curve(&self, level_db: f32, threshold_db: f32) -> f32 {
        let over = level_db - threshold_db;
        let slope = 1.0 / self.ratio - 1.0;
        if over <= -KNEE_DB / 2.0 {
            0.0
        } else if over >= KNEE_DB / 2.0 {
            slope * over
        } else {
            let x = over + KNEE_DB / 2.0;
            slope * x * x / (2.0 * KNEE_DB)
        }
    }

    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> (f32, f32) {
        let sl = self.sidechain[0].tick(left);
        let sr = self.sidechain[1].tick(right);
        let peak = sl.abs().max(sr.abs());
        let db = 20.0 * peak.max(1e-6).log10();
        let k = if db > self.level_db {
            self.attack
        } else {
            self.release
        };
        self.level_db += k * (db - self.level_db);
        // The slow average follows the level, ignoring near-silence.
        if self.level_db > -70.0 {
            self.average_db += self.average_coefficient * (self.level_db - self.average_db);
        }
        let reduction = self.curve(self.level_db, self.average_db + self.headroom_db);
        self.makeup_db += self.average_coefficient * (-reduction - self.makeup_db);
        // Without reduction the make-up decays towards 0 dB: land there instead of
        // idling on denormals.
        if self.makeup_db.abs() < 1e-15 {
            self.makeup_db = 0.0;
        }
        let gain_db = reduction + self.makeup_db;
        self.lowest_gain_db = self.lowest_gain_db.min(reduction);
        let gain = 10f32.powf(gain_db / 20.0);
        (left * gain, right * gain)
    }

    /// Deepest gain reduction since the last call, dB (≤ 0, before make-up).
    pub fn take_reduction_db(&mut self) -> f32 {
        let db = self.lowest_gain_db;
        self.lowest_gain_db = 0.0;
        db
    }

    pub fn reset(&mut self) {
        for s in &mut self.sidechain {
            s.reset();
        }
        self.level_db = -120.0;
        self.average_db = -120.0;
        self.makeup_db = 0.0;
        self.lowest_gain_db = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_zero_leaves_the_signal_alone() {
        let mut c = Compressor::new(48000.0);
        c.set_amount(0.0);
        for n in 0..48000 {
            let x = (n as f32 * 0.01).sin();
            let (l, r) = c.tick(x, x);
            assert_eq!((l, r), (x, x));
        }
    }

    #[test]
    fn linked_gain_keeps_the_balance() {
        let mut c = Compressor::new(48000.0);
        c.set_amount(1.0);
        for n in 0..96000 {
            let burst = if (n / 6000) % 2 == 0 { 1.0 } else { 0.1 };
            let x = burst * (n as f32 * 0.05).sin();
            let (l, r) = c.tick(x, 0.5 * x);
            if x.abs() > 1e-3 {
                assert!((r / l - 0.5).abs() < 1e-4);
            }
        }
        assert!(c.take_reduction_db() < -1.0, "it compressed");
    }
}
