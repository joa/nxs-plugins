//! Nine Lives: a delay where every echo is reborn as something else.
//!
//! Nine taps read one delay line. Tap n plays the input from n echo times ago through
//! its own life (`lives.rs`), so echo 1 can be clean, echo 2 crushed, echo 3 sung on
//! a vowel, and so on. Nothing feeds back: each echo is one life on the dry sound
//! (architecture A in `docs/nine-lives.md`, the one the listening test chose).
//!
//! ```text
//!               ┌─► read n·T ───────────────────────────┐ clean
//!  in ─► line ──┤                                       ├─ Rebirth ─► × Feedbackⁿ ─┐
//!               └─► read n·T − latency ─► life n ─► match┘ reborn                  │
//!   │                                                     (n = 1 … 9)             Σ wet
//!   └──────────────────────────────── dry ────────────────────── Mix ─► Output ─► out
//! ```
//!
//! - **Time** is free (seconds) or synced (a note length at the song tempo), between
//!   50 ms and 2 s. A change of time crossfades from the old read positions to the
//!   new ones over 50 ms (equal power): a jump clicks and a glide bends the pitch.
//! - **Feedback** is the level from one echo to the next: echo n plays at Feedbackⁿ.
//!   Since nothing loops, no setting can run away.
//! - **The match** keeps each life as loud as the echo it was given
//!   ([`LevelMatch`]), so Feedback alone sets how the echoes fall.
//! - **Rebirth** blends each echo between its clean copy (0) and its life (1).
//! - **Restart**: a new hit starts the journey over. While a hit newer than what a
//!   tap is reading has arrived, that tap plays clean; so the fresh hit's echoes go
//!   through the lives in order and older echoes still sounding go plain.
//! - **Changing an echo's life** clears the incoming life and crossfades to it over
//!   50 ms; the outgoing one plays on under the fade.
//! - **Bypass** crossfades to the input over 20 ms. The plugin has no latency (each
//!   tap reads early by its life's own delay instead), so nothing needs delaying.
//! - `reset()` (transport stop) empties the line and every life: stop silences the
//!   echoes, as the host's contract implies.

pub mod lives;

use lives::{Kind, Lives};
use nxs::{Audio, Host, Plugin, SharedBuffer};
use nxs_dsp::delay::DelayLine;
use nxs_dsp::excite::{self, Detector};
use nxs_dsp::level_match::LevelMatch;
use nxs_dsp::{Smoothed, db_to_gain, midi_to_hz};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const TIME: u32 = 0;
    pub const SYNC: u32 = 1;
    pub const TIME_SYNC: u32 = 2;
    pub const FEEDBACK: u32 = 3;
    pub const REBIRTH: u32 = 4;
    pub const RESTART: u32 = 5;
    pub const MIX: u32 = 6;
    pub const OUTPUT: u32 = 7;
    /// Echo 1's life; echo n's is ECHO + n − 1.
    pub const ECHO: u32 = 8;
    pub const VOWEL: u32 = 17;
    pub const WHISKER_NOTE: u32 = 18;
    pub const PRESET: u32 = 19;
    /// On: the input (AGENTS.md, "Effects have a bypass").
    pub const BYPASS: u32 = 20;
}

pub const ECHOES: usize = 9;
/// Echo time range, seconds.
pub const MIN_TIME: f32 = 0.05;
pub const MAX_TIME: f32 = 2.0;
/// The Time (sync) param's choices, as labels of `nxs::envelope::DIVISIONS`.
pub const SYNC_CHOICES: [&str; 13] = [
    "1/32", "1/16T", "1/16", "1/16D", "1/8T", "1/8", "1/8D", "1/4T", "1/4", "1/4D", "1/2", "1/2D",
    "1/1",
];
/// Crossfades: a new time or a new life (equal power), and Bypass.
const FADE_SECONDS: f32 = 0.05;
const BYPASS_FADE_SECONDS: f32 = 0.02;
/// Restart's switch to clean and back: a linear ramp, so it arrives exactly.
const DUCK_SECONDS: f32 = 0.005;
/// How much newer than what a tap reads a hit must be to send it clean, seconds.
/// Twice the ramp, so a tap has turned back to its life before the hit's own echo.
const HIT_MARGIN: f32 = 2.0 * DUCK_SECONDS;
/// Restart's hit detector sensitivity (Whiskers' default).
const RESTART_SENSITIVITY: f32 = 0.6;
/// The whisker's octave: Whisker Note picks the note in the octave from A2 up.
const WHISKER_LOWEST_MIDI: f32 = 45.0;
/// Floats in the display buffer: each echo's peak over the last block.
pub const DISPLAY_LEN: usize = ECHOES;

struct Tap {
    kind: Kind,
    /// The life fading out after a change, and how far the fade has gone (0 → 1).
    leaving: Option<Kind>,
    fade: f32,
    lives: Lives,
    /// One match per life, so a life keeps what it learnt while another plays.
    matches: [LevelMatch; ECHOES],
    /// The trim gain of each life, recomputed only when its dB value moves.
    trim_db: [f32; ECHOES],
    trim: [f32; ECHOES],
    /// Restart: 1 plays the life, 0 plays clean; ramps by `duck_step` per sample.
    duck: f32,
    peak: f32,
}

impl Tap {
    fn life(&mut self, kind: Kind, input: [f32; 2]) -> [f32; 2] {
        // Clean is the echo itself, already as loud as its input: nothing to match.
        if kind == Kind::Clean {
            return input;
        }
        let k = kind as usize;
        let y = self.lives.tick(kind, input);
        let db = self.matches[k].tick(input, y);
        if db != self.trim_db[k] {
            self.trim_db[k] = db;
            self.trim[k] = db_to_gain(db);
        }
        let g = self.trim[k];
        [y[0] * g, y[1] * g]
    }
}

pub struct NineLives {
    rate: f32,
    lines: [DelayLine; 2],
    /// On the heap, built one at a time: nine taps of nine lives each are far more
    /// than the 64 KiB wasm stack could hold while `new` builds them.
    taps: Box<[Tap]>,
    /// The echo time in samples, a new one waiting, and the crossfade between them.
    time: f32,
    next_time: f32,
    pending: Option<f32>,
    time_fade: f32,
    fade_step: f32,
    feedback: Smoothed,
    rebirth: Smoothed,
    mix: Smoothed,
    output: Smoothed,
    bypass: Smoothed,
    vowel: usize,
    whisker_note: i32,
    detector: Detector,
    ratio: f32,
    /// Samples since the start, and the newest hit (for Restart).
    now: u64,
    last_hit: Option<u64>,
    /// The detector's report delay, and Restart's margin, in samples.
    hit_delay: u64,
    hit_margin: u64,
    duck_step: f32,
    display: SharedBuffer,
    quarters: [f64; SYNC_CHOICES.len()],
    /// Each life's read-ahead, samples (`lives::latency`).
    latencies: [usize; ECHOES],
    /// Tests only: play one tap alone (every tap still runs).
    solo: Option<usize>,
}

/// Each Time (sync) choice's length in quarter notes, from the shared table, looked
/// up once (not by label on every block).
fn sync_quarters() -> [f64; SYNC_CHOICES.len()] {
    SYNC_CHOICES.map(|choice| {
        nxs::envelope::DIVISIONS
            .iter()
            .find(|(label, _)| *label == choice)
            .map_or(1.0, |&(_, q)| q)
    })
}

/// Echo time in samples for the current params and tempo.
fn time_samples(host: &Host, sample_rate: f32, quarters: &[f64; SYNC_CHOICES.len()]) -> f32 {
    let seconds = if host.param(params::SYNC) >= 0.5 {
        let i =
            (host.param(params::TIME_SYNC).round().max(0.0) as usize).min(SYNC_CHOICES.len() - 1);
        let t = host.transport();
        (quarters[i] * t.samples_per_quarter) as f32 / sample_rate
    } else {
        host.param(params::TIME)
    };
    (seconds.clamp(MIN_TIME, MAX_TIME) * sample_rate).round()
}

fn whisker_hz(note: i32) -> f32 {
    midi_to_hz(WHISKER_LOWEST_MIDI + note as f32)
}

/// Mix as two gains: the dry stays whole up to 50 %, the wet reaches full at 50 %.
fn mix_gains(mix: f32) -> (f32, f32) {
    ((2.0 * (1.0 - mix)).min(1.0), (2.0 * mix).min(1.0))
}

impl Plugin for NineLives {
    const NUM_PARAMS: i32 = params::BYPASS as i32 + 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let rate = sample_rate;
        let vowel = host.param(params::VOWEL).round().clamp(0.0, 4.0) as usize;
        let whisker_note = host.param(params::WHISKER_NOTE).round().clamp(0.0, 11.0) as i32;
        let longest = ECHOES * (MAX_TIME * rate) as usize
            + Kind::ALL
                .iter()
                .map(|&k| lives::latency(k, rate))
                .max()
                .unwrap_or(0)
            + 8;
        let mut taps = Vec::with_capacity(ECHOES);
        taps.extend((0..ECHOES).map(|n| {
            let kind = Kind::from_param(host.param(params::ECHO + n as u32));
            Tap {
                kind,
                leaving: None,
                fade: 1.0,
                lives: Lives::new(rate, vowel, whisker_hz(whisker_note)),
                matches: core::array::from_fn(|k| {
                    LevelMatch::new(rate, lives::static_trim_db(Kind::ALL[k], vowel))
                }),
                trim_db: core::array::from_fn(|k| lives::static_trim_db(Kind::ALL[k], vowel)),
                trim: core::array::from_fn(|k| {
                    db_to_gain(lives::static_trim_db(Kind::ALL[k], vowel))
                }),
                duck: 1.0,
                peak: 0.0,
            }
        }));
        let taps = taps.into_boxed_slice();
        let quarters = sync_quarters();
        let time = time_samples(host, rate, &quarters);
        let (feedback, rebirth, mix, output, bypass) = Self::targets(host);
        Self {
            rate,
            lines: [DelayLine::new(longest), DelayLine::new(longest)],
            taps,
            time,
            next_time: time,
            pending: None,
            time_fade: 1.0,
            fade_step: 1.0 / (FADE_SECONDS * rate),
            feedback: Smoothed::new(feedback, 0.02, rate),
            rebirth: Smoothed::new(rebirth, 0.02, rate),
            mix: Smoothed::new(mix, 0.02, rate),
            output: Smoothed::new(output, 0.02, rate),
            bypass: Smoothed::new(bypass, BYPASS_FADE_SECONDS / 3.0, rate),
            vowel,
            whisker_note,
            detector: Detector::new(rate),
            ratio: excite::ratio(RESTART_SENSITIVITY),
            now: 0,
            last_hit: None,
            hit_delay: (excite::PEAK_WINDOW * rate).round().max(1.0) as u64,
            hit_margin: (HIT_MARGIN * rate) as u64,
            duck_step: 1.0 / (DUCK_SECONDS * rate),
            display: SharedBuffer::expose("echoes", DISPLAY_LEN).0,
            solo: None,
            quarters,
            latencies: Kind::ALL.map(|k| lives::latency(k, rate)),
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.read_params(host);
        let restart = host.param(params::RESTART) >= 0.5;
        for tap in &mut self.taps {
            tap.peak = 0.0;
        }
        for i in 0..audio.frames() {
            let dry = [audio.in_left[i], audio.in_right[i]];
            for (line, x) in self.lines.iter_mut().zip(dry) {
                line.push(x);
            }
            if excite::Detector::tick(&mut self.detector, 0.5 * (dry[0] + dry[1]), self.ratio)
                .pluck
                .is_some()
            {
                // The detector reports a hit once its peak window has passed: the
                // hit started that long ago.
                self.last_hit = Some(self.now.saturating_sub(self.hit_delay));
            }
            let wet = self.echoes(restart);
            let (dry_gain, wet_gain) = mix_gains(self.mix.tick());
            let output = self.output.tick();
            let bypass = self.bypass.tick();
            for (c, out) in [&mut *audio.out_left, &mut *audio.out_right]
                .into_iter()
                .enumerate()
            {
                let processed = (dry[c] * dry_gain + wet[c] * wet_gain) * output;
                // Fully bypassed, the input itself, bit for bit.
                let y = if bypass >= 1.0 {
                    dry[c]
                } else {
                    processed + bypass * (dry[c] - processed)
                };
                // Never send the host a non-finite sample (it disables the device).
                out[i] = if y.is_finite() { y } else { 0.0 };
            }
            self.now += 1;
        }
        for tap in &mut self.taps {
            tap.lives.end_block(tap.kind);
            if let Some(k) = tap.leaving {
                tap.lives.end_block(k);
            }
        }
        let display = self.display.as_mut_slice();
        for (d, tap) in display.iter_mut().zip(&self.taps) {
            // Below −120 dBFS a tail is silence: the display goes to exact zeros, so a
            // quiet plugin stops sending changes.
            *d = if tap.peak > 1e-6 { tap.peak } else { 0.0 };
        }
    }

    /// Back to what `new` builds for the params last read.
    fn reset(&mut self) {
        for line in &mut self.lines {
            line.reset();
        }
        for tap in &mut self.taps {
            tap.leaving = None;
            tap.fade = 1.0;
            tap.lives.clear_all();
            for (k, m) in tap.matches.iter_mut().enumerate() {
                m.reset();
                tap.trim_db[k] = m.trim_db();
                tap.trim[k] = db_to_gain(m.trim_db());
            }
            tap.duck = 1.0;
            tap.peak = 0.0;
        }
        if let Some(t) = self.pending.take() {
            self.next_time = t;
        }
        self.time = self.next_time;
        self.time_fade = 1.0;
        for s in [
            &mut self.feedback,
            &mut self.rebirth,
            &mut self.mix,
            &mut self.output,
            &mut self.bypass,
        ] {
            s.settle();
        }
        self.detector.reset();
        self.now = 0;
        self.last_hit = None;
        self.display.as_mut_slice().fill(0.0);
    }
}

impl NineLives {
    /// Tests only: hear echo `tap` (0-based) alone, or all of them with `None`.
    /// Every tap still runs, so the sound of the soloed one is exactly its part of
    /// the whole.
    #[doc(hidden)]
    pub fn solo(&mut self, tap: Option<usize>) {
        self.solo = tap;
    }

    fn targets(host: &Host) -> (f32, f32, f32, f32, f32) {
        (
            host.param(params::FEEDBACK).clamp(0.0, 0.95),
            host.param(params::REBIRTH).clamp(0.0, 1.0),
            host.param(params::MIX).clamp(0.0, 1.0),
            db_to_gain(host.param(params::OUTPUT)),
            if host.param(params::BYPASS) >= 0.5 {
                1.0
            } else {
                0.0
            },
        )
    }

    fn read_params(&mut self, host: &Host) {
        let (feedback, rebirth, mix, output, bypass) = Self::targets(host);
        self.feedback.set_target(feedback);
        self.rebirth.set_target(rebirth);
        self.mix.set_target(mix);
        self.output.set_target(output);
        self.bypass.set_target(bypass);

        // A new time waits for the running crossfade, then fades in its own.
        let time = time_samples(host, self.rate, &self.quarters);
        let latest = self.pending.unwrap_or(self.next_time);
        if time != latest {
            self.pending = Some(time);
        }

        let vowel = host.param(params::VOWEL).round().clamp(0.0, 4.0) as usize;
        if vowel != self.vowel {
            self.vowel = vowel;
            for tap in &mut self.taps {
                tap.lives.set_vowel(vowel);
            }
        }
        let note = host.param(params::WHISKER_NOTE).round().clamp(0.0, 11.0) as i32;
        if note != self.whisker_note {
            self.whisker_note = note;
            for tap in &mut self.taps {
                tap.lives.tune_whisker(whisker_hz(note));
            }
        }

        for (n, tap) in self.taps.iter_mut().enumerate() {
            let kind = Kind::from_param(host.param(params::ECHO + n as u32));
            // A change waits for a running life crossfade to finish.
            if kind != tap.kind && tap.leaving.is_none() {
                tap.leaving = Some(tap.kind);
                tap.kind = kind;
                tap.fade = 0.0;
                tap.lives.clear(kind);
                tap.matches[kind as usize].reset();
            }
        }
    }

    /// One sample of every tap, summed.
    #[inline]
    fn echoes(&mut self, restart: bool) -> [f32; 2] {
        // Time crossfade: from `time` to `next_time`, equal power.
        if self.time_fade >= 1.0
            && let Some(t) = self.pending.take()
        {
            self.time = self.next_time;
            self.next_time = t;
            self.time_fade = 0.0;
        }
        let fading_time = self.time_fade < 1.0;
        let (old_gain, new_gain) = if fading_time {
            let a = self.time_fade * core::f32::consts::FRAC_PI_2;
            (a.cos(), a.sin())
        } else {
            (0.0, 1.0)
        };
        if fading_time {
            self.time_fade = (self.time_fade + self.fade_step).min(1.0);
        }
        // Echo times and latencies are whole samples, so reads need no interpolation.
        let read = |lines: &[DelayLine; 2], delay: usize| -> [f32; 2] {
            [lines[0].at(delay), lines[1].at(delay)]
        };
        let at = |lines: &[DelayLine; 2], n: usize, latency: usize, time: usize, next: usize| {
            let new = read(lines, (n * next).saturating_sub(latency).max(1));
            if fading_time {
                let old = read(lines, (n * time).saturating_sub(latency).max(1));
                [
                    old[0] * old_gain + new[0] * new_gain,
                    old[1] * old_gain + new[1] * new_gain,
                ]
            } else {
                new
            }
        };

        let feedback = self.feedback.tick();
        let rebirth = self.rebirth.tick();
        let (time, next) = (self.time as usize, self.next_time as usize);
        let mut level = 1.0;
        let mut wet = [0.0; 2];
        let solo = self.solo;
        for (index, tap) in self.taps.iter_mut().enumerate() {
            let n = index + 1;
            level *= feedback;
            // Restart: a hit newer than what this tap reads sends it clean. "Newer"
            // means more than HIT_MARGIN after the read point, so a hit's own echo
            // (read from the hit's start) never counts its own hit as newer.
            let newer = restart
                && self
                    .last_hit
                    .is_some_and(|h| h + (n * next) as u64 > self.now + self.hit_margin);
            let step = if newer {
                -self.duck_step
            } else {
                self.duck_step
            };
            tap.duck = (tap.duck + step).clamp(0.0, 1.0);
            let duck = tap.duck;

            let clean = at(&self.lines, n, 0, time, next);
            let kind = tap.kind;
            // Most lives have no latency: their input is the clean read itself.
            let latency = self.latencies[kind as usize];
            let life_input = if latency == 0 {
                clean
            } else {
                at(&self.lines, n, latency, time, next)
            };
            let mut reborn = tap.life(kind, life_input);
            if let Some(leaving) = tap.leaving {
                let input = at(&self.lines, n, self.latencies[leaving as usize], time, next);
                let old = tap.life(leaving, input);
                let a = tap.fade * core::f32::consts::FRAC_PI_2;
                let (o, w) = (a.cos(), a.sin());
                reborn = [old[0] * o + reborn[0] * w, old[1] * o + reborn[1] * w];
                tap.fade += self.fade_step;
                if tap.fade >= 1.0 {
                    tap.fade = 1.0;
                    tap.leaving = None;
                }
            }
            let r = rebirth * duck;
            for c in 0..2 {
                let echo = (clean[c] + r * (reborn[c] - clean[c])) * level;
                if solo.is_none_or(|s| s == index) {
                    wet[c] += echo;
                }
                tap.peak = tap.peak.max(echo.abs());
            }
        }
        wet
    }
}

nxs::export_effect!(NineLives);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sync_choice_is_a_shared_note_length_and_matches_plugin_json() {
        for choice in SYNC_CHOICES {
            assert!(
                nxs::envelope::DIVISIONS.iter().any(|(l, _)| *l == choice),
                "{choice}"
            );
        }
        let json = include_str!("../plugin.json");
        let line = json
            .lines()
            .find(|l| l.contains("\"Time (sync)\""))
            .unwrap();
        let listed = SYNC_CHOICES.map(|c| format!("\"{c}\"")).join(", ");
        assert!(
            line.contains(&listed),
            "plugin.json's choices differ from SYNC_CHOICES"
        );
    }
}
