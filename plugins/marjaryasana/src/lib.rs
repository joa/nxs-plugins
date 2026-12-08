//! Marjaryasana: a delay that does nothing else, for lining tracks up by hand.
//!
//! NXS can't report a plugin's latency, and Audiotool doesn't compensate it
//! (measured in Studio, docs/marjaryasana.md), and a track through Floof plays 53 ms after its dry copy. Marjaryasana delays the dry copy by
//! the same amount, to the sample:
//!
//! ```text
//!  in ─► line ─┬─ tap at the old delay ─┐
//!              └─ tap at the new delay ─┴─ 20 ms crossfade ─► Bypass ─► out
//! ```
//!
//! - **The delay** is what the user meant: a time (ms) or a number of samples, by the
//!   Unit switch, or a Match setting, which is one of our plugins' latency at the
//!   current sample rate (`nxs_dsp::latency`, the code those plugins run).
//! - **At rest the output is the input, `delay` samples later, bit for bit**: the
//!   stored sample itself, through no arithmetic.
//! - **Changes crossfade** over 20 ms between a tap at the old delay and one at the
//!   new. Linear, so the output never exceeds the louder of the two taps. A change
//!   that arrives during a fade waits for it to end (the latest one wins), so taps
//!   never jump under a fade.
//! - **Bypass** plays the input undelayed, crossfaded over 20 ms. The plugin's own
//!   latency is 0: the delay is what it does, not a side effect, so Bypass removes it.
//! - Integer delays only: docs/marjaryasana.md has the reasoning and the numbers.

pub mod line;

use line::FadingDelay;
use nxs::{Audio, Host, Plugin, SharedBuffer};
use nxs_dsp::latency;

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const BYPASS: u32 = 0;
    /// 0: Time (the Time param, ms), 1: Samples (the Samples param).
    pub const UNIT: u32 = 1;
    pub const TIME: u32 = 2;
    pub const SAMPLES: u32 = 3;
    /// 0: Off (the typed delay), else one of [`Match`](super::Match).
    pub const MATCH: u32 = 4;
}

/// The longest delay, ms: plugin.json's Time maximum.
pub const MAX_MS: f32 = 2000.0;
/// The longest delay, samples: 2 s at 192 kHz, plugin.json's Samples maximum. The
/// line holds this many at every rate (4 MiB), so a stored sample count plays as
/// stored whatever the rate.
pub const MAX_SAMPLES: usize = 384_000;
/// Crossfade on a change of delay, and on Bypass, seconds.
pub const FADE_SECONDS: f32 = 0.02;

/// Floats in the `delay` buffer the UI reads (indices in [`view`]).
pub mod view {
    pub const SAMPLE_RATE: usize = 0;
    /// The delay in effect once any fade ends, samples.
    pub const DELAY: usize = 1;
    /// Each Match setting's latency at this rate, samples (Match 1, 2, 3).
    pub const MATCHES: usize = 2;
    pub const LEN: usize = 5;
}

/// The plugins Marjaryasana can match, in the Match param's order (after Off).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Floof = 1,
    FinalCatPro = 2,
    CatAPult = 3,
}

impl Match {
    pub const ALL: [Match; 3] = [Match::Floof, Match::FinalCatPro, Match::CatAPult];

    /// The Match param's plain value as a setting; `None` for Off.
    pub fn from_param(value: f32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|m| (value - *m as u8 as f32).abs() < 0.5)
    }

    /// The plugin's latency at `sample_rate`, samples: the same code it runs.
    pub fn latency(self, sample_rate: f32) -> usize {
        match self {
            Match::Floof => latency::floof::latency(sample_rate),
            Match::FinalCatPro => latency::final_cat_pro::latency(sample_rate),
            Match::CatAPult => latency::cat_a_pult::LATENCY,
        }
    }
}

/// The delay the params ask for at `sample_rate`, samples, within the line.
///
/// Time is rounded to the nearest sample. Samples is a whole number already (the
/// param is stepped); it is rounded anyway, so a value a hair off a step still lands
/// on the sample it means.
pub fn delay_samples(host: &Host, sample_rate: f32) -> usize {
    let wanted = if let Some(m) = Match::from_param(host.param(params::MATCH)) {
        m.latency(sample_rate) as f64
    } else if host.param(params::UNIT) >= 0.5 {
        host.param(params::SAMPLES) as f64
    } else {
        host.param(params::TIME) as f64 * sample_rate as f64 / 1000.0
    };
    // A NaN (never sent by a host, but cheap to rule out) becomes 0.
    let wanted = if wanted.is_finite() { wanted } else { 0.0 };
    (wanted.round().max(0.0) as usize).min(MAX_SAMPLES)
}

pub struct Marjaryasana {
    rate: f32,
    delay: [FadingDelay; 2],
    /// Bypass: how far towards the undelayed input, 0..=1, moving linearly.
    bypass: f32,
    bypass_target: f32,
    bypass_step: f32,
    view: SharedBuffer,
}

impl Marjaryasana {
    fn bypass_target(host: &Host) -> f32 {
        if host.param(params::BYPASS) >= 0.5 {
            1.0
        } else {
            0.0
        }
    }

    /// The delay in effect once any fade has ended, samples.
    pub fn delay(&self) -> usize {
        self.delay[0].target()
    }
}

impl Plugin for Marjaryasana {
    const NUM_PARAMS: i32 = params::MATCH as i32 + 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let delay = delay_samples(host, sample_rate);
        let fade = ((FADE_SECONDS * sample_rate).round() as usize).max(1);
        let bypass = Self::bypass_target(host);
        let mut view = SharedBuffer::expose("delay", view::LEN).0;
        let v = view.as_mut_slice();
        v[view::SAMPLE_RATE] = sample_rate;
        v[view::DELAY] = delay as f32;
        for (i, m) in Match::ALL.into_iter().enumerate() {
            v[view::MATCHES + i] = m.latency(sample_rate) as f32;
        }
        Self {
            rate: sample_rate,
            delay: [
                FadingDelay::new(MAX_SAMPLES, fade, delay),
                FadingDelay::new(MAX_SAMPLES, fade, delay),
            ],
            bypass,
            bypass_target: bypass,
            bypass_step: 1.0 / fade as f32,
            view,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let target = delay_samples(host, self.rate);
        for line in &mut self.delay {
            line.set(target);
        }
        self.bypass_target = Self::bypass_target(host);

        for i in 0..audio.frames() {
            let input = [audio.in_left[i], audio.in_right[i]];
            // A linear glide that lands exactly on 0 or 1.
            if self.bypass != self.bypass_target {
                self.bypass = if self.bypass < self.bypass_target {
                    (self.bypass + self.bypass_step).min(self.bypass_target)
                } else {
                    (self.bypass - self.bypass_step).max(self.bypass_target)
                };
            }
            for (c, out) in [&mut *audio.out_left, &mut *audio.out_right]
                .into_iter()
                .enumerate()
            {
                let delayed = self.delay[c].tick(input[c]);
                // At rest, either signal itself: no arithmetic, so no rounding.
                let y = if self.bypass == 0.0 {
                    delayed
                } else if self.bypass == 1.0 {
                    input[c]
                } else {
                    delayed + self.bypass * (input[c] - delayed)
                };
                // Never send the host a non-finite sample (it disables the device).
                out[i] = if y.is_finite() { y } else { 0.0 };
            }
        }
        self.view.as_mut_slice()[view::DELAY] = target as f32;
    }

    /// Back to what `new` builds for the params last read: an empty line at the
    /// current delay, no fade, Bypass where it was headed.
    fn reset(&mut self) {
        for line in &mut self.delay {
            line.reset();
        }
        self.bypass = self.bypass_target;
    }
}

nxs::export_effect!(Marjaryasana);
