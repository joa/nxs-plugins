//! Schrödinger: glitch that runs on energy instead of dice.
//!
//! The cat charges while the music is calm. When the music jumps (a drop), a charged
//! cat bursts on the next downbeat: stutters, tape stops and spin-ups, a sprint across
//! the stereo field. Then it naps. Treats (sidechain hits) shorten the nap. Every
//! choice is a function of the last few bars and the Seed, so a project glitches the
//! same way every time it plays or renders (docs/schroedinger.md).
//!
//! ```text
//!   transport ─► clock ─► beat lines ─────────────┐
//!   in ─► mid ─► detector (per beat) ─► verdict ─► landing on the next downbeat
//!    │                                                   │
//!    └─► capture ─────────────────────────────► burst ─► Mix ─► Output ─► Bypass ─► out
//! ```
//!
//! - **Zero latency.** The detector only looks back; bursts read what was captured.
//! - **Bypass** crossfades to the input over 20 ms. While bypassed the cat still
//!   listens to the input, so switching back finds it in the state a render would.
//! - **Stopped**, the input passes through and the cat neither listens nor bursts.

pub mod burst;
pub mod clock;
pub mod detector;

use burst::{Engine, Palette};
use clock::{Clock, Start};
use detector::{Detector, Settings};
use nxs::{Audio, Host, Plugin, SharedBuffer};
use nxs_dsp::{Smoothed, db_to_gain};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const APPETITE: u32 = 0;
    pub const MEMORY: u32 = 1;
    pub const ON_JUMP: u32 = 2;
    pub const BEATS_PER_BAR: u32 = 3;
    pub const TREATS: u32 = 4;
    pub const SEED: u32 = 5;
    pub const STUTTER: u32 = 6;
    pub const TAPE: u32 = 7;
    pub const SPRINT: u32 = 8;
    pub const MIX: u32 = 9;
    pub const OUTPUT: u32 = 10;
    pub const PRESET: u32 = 11;
    /// On: the input (AGENTS.md, "Effects have a bypass").
    pub const BYPASS: u32 = 12;
    pub const CRUSH: u32 = 13;
    pub const FLANGER: u32 = 14;
    pub const CHORUS: u32 = 15;
    pub const GATE: u32 = 16;
}

/// Memory's choices, bars.
pub const MEMORY_BARS: [usize; 3] = [4, 8, 16];
const BYPASS_FADE_SECONDS: f32 = 0.02;

/// The display: the cat's state, then a strip of the last beats' scores.
///
/// `cat`: [mood (0 asleep, 1 charging, 2 full, 3 bursting), energy 0–1, burst kind
/// (−1 none, else `burst::Kind`), beats in the strip, beats per bar, landing pending
/// (0/1)]. `strip`: one score per beat, oldest first, NaN-free (−99 = no score).
pub const CAT_LEN: usize = 6;
pub const STRIP_LEN: usize = 128;

pub struct Schroedinger {
    clock: Clock,
    detector: Detector,
    engine: Engine,
    settings: Settings,
    palette: Palette,
    seed: u32,
    /// The downbeat (song beat index) a burst will land on.
    landing: Option<i64>,
    mix: Smoothed,
    output: Smoothed,
    bypass: Smoothed,
    // Display.
    cat: SharedBuffer,
    strip: SharedBuffer,
    scores: [f32; STRIP_LEN],
    scores_len: usize,
    energy: f32,
    asleep: bool,
    /// Tests and tools: every landing so far (song beat), newest last.
    landings: Landings,
}

/// A fixed log of landings, for tools and tests (no allocation in `process`).
#[derive(Clone, Debug)]
pub struct Landings {
    beats: [i64; 256],
    len: usize,
}

impl Landings {
    fn push(&mut self, beat: i64) {
        if self.len < self.beats.len() {
            self.beats[self.len] = beat;
            self.len += 1;
        }
    }
    pub fn as_slice(&self) -> &[i64] {
        &self.beats[..self.len]
    }
}

fn settings(host: &Host) -> Settings {
    let memory = (host.param(params::MEMORY).round().max(0.0) as usize).min(MEMORY_BARS.len() - 1);
    Settings {
        threshold_db: host.param(params::APPETITE).clamp(2.0, 8.0),
        window_bars: MEMORY_BARS[memory],
        beats_per_bar: (host.param(params::BEATS_PER_BAR).round() as usize)
            .clamp(2, detector::MAX_BEATS_PER_BAR),
        keep_on_jump: host.param(params::ON_JUMP) < 0.5,
        treats: host.param(params::TREATS) >= 0.5,
    }
}

fn palette(host: &Host) -> Palette {
    Palette {
        stutter: host.param(params::STUTTER) >= 0.5,
        tape: host.param(params::TAPE) >= 0.5,
        sprint: host.param(params::SPRINT) >= 0.5,
        crush: host.param(params::CRUSH) >= 0.5,
        flanger: host.param(params::FLANGER) >= 0.5,
        chorus: host.param(params::CHORUS) >= 0.5,
        gate: host.param(params::GATE) >= 0.5,
    }
}

fn on(x: f32) -> f32 {
    if x >= 0.5 { 1.0 } else { 0.0 }
}

impl Plugin for Schroedinger {
    const NUM_PARAMS: i32 = params::GATE as i32 + 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        Self {
            clock: Clock::new(),
            detector: Detector::new(sample_rate),
            engine: Engine::new(sample_rate),
            settings: settings(host),
            palette: palette(host),
            seed: host.param(params::SEED).round().max(0.0) as u32,
            landing: None,
            mix: Smoothed::new(host.param(params::MIX).clamp(0.0, 1.0), 0.02, sample_rate),
            output: Smoothed::new(db_to_gain(host.param(params::OUTPUT)), 0.02, sample_rate),
            bypass: Smoothed::new(
                on(host.param(params::BYPASS)),
                BYPASS_FADE_SECONDS / 3.0,
                sample_rate,
            ),
            cat: SharedBuffer::expose("cat", CAT_LEN).0,
            strip: SharedBuffer::expose("strip", STRIP_LEN).0,
            scores: [0.0; STRIP_LEN],
            scores_len: 0,
            energy: 0.0,
            asleep: true,
            landings: Landings {
                beats: [0; 256],
                len: 0,
            },
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        // Window settings change only between beats; reading them per block is enough.
        self.settings = settings(host);
        self.palette = palette(host);
        self.seed = host.param(params::SEED).round().max(0.0) as u32;
        self.mix.set_target(host.param(params::MIX).clamp(0.0, 1.0));
        self.output
            .set_target(db_to_gain(host.param(params::OUTPUT)));
        self.bypass.set_target(on(host.param(params::BYPASS)));

        let frames = audio.frames();
        let line_due = self.clock.line_due();
        let start = self.clock.begin_block(&host.transport());
        if start == Start::Jumped {
            if line_due && let Some(v) = self.detector.end(&self.settings) {
                self.heard(v, None);
            }
            self.detector.jumped(&self.settings);
            // The song moved: a planned landing and a running burst are off.
            self.landing = None;
            self.engine.cut();
        }
        let playing = start != Start::Stopped;
        let sidechain = if playing {
            host.sidechain(frames)
        } else {
            None
        };
        let spq = self.clock.samples_per_quarter();
        let mut changed = false;

        for i in 0..frames {
            let dry = [audio.in_left[i], audio.in_right[i]];
            let now = self.clock.now();
            if playing {
                if let Some(beat) = self.clock.tick() {
                    // A burst ending here ends before a new one can land here.
                    self.engine.beat(beat, now);
                    let length = self.clock.next_line() - now;
                    if let Some(v) = self.detector.line(beat, length, &self.settings) {
                        self.heard(v, Some(beat));
                        changed = true;
                    }
                    if self.landing == Some(beat) {
                        self.landing = None;
                        self.engine.land(
                            beat,
                            now,
                            spq,
                            self.settings.beats_per_bar,
                            self.seed,
                            self.palette,
                        );
                        changed = true;
                    }
                }
                let mid = 0.5 * (dry[0] + dry[1]);
                let side = sidechain.map(|(l, r)| 0.5 * (l[i] + r[i]));
                // Never let a non-finite input into the cat's memory.
                let mid = if mid.is_finite() { mid } else { 0.0 };
                self.detector.push(mid, side.filter(|s| s.is_finite()));
            } else {
                self.clock.skip(1);
            }
            let wet = self.engine.tick(dry, now);
            let mix = self.mix.tick();
            let output = self.output.tick();
            let bypass = self.bypass.tick();
            for (c, out) in [&mut *audio.out_left, &mut *audio.out_right]
                .into_iter()
                .enumerate()
            {
                let processed = (dry[c] + mix * (wet[c] - dry[c])) * output;
                let y = if bypass >= 1.0 {
                    dry[c]
                } else {
                    processed + bypass * (dry[c] - processed)
                };
                out[i] = if y.is_finite() { y } else { 0.0 };
            }
        }
        if changed || self.engine.take_changed() {
            self.show();
        }
    }

    /// Back to what `new` builds: the cat asleep, nothing planned, nothing captured.
    fn reset(&mut self) {
        self.clock.reset();
        self.detector.reset();
        self.engine.reset();
        self.landing = None;
        for s in [&mut self.mix, &mut self.output, &mut self.bypass] {
            s.settle();
        }
        self.scores_len = 0;
        self.energy = 0.0;
        self.asleep = true;
        self.landings.len = 0;
        self.show();
    }
}

impl Schroedinger {
    /// Every landing so far (song beat indices). Tools and tests only.
    #[doc(hidden)]
    pub fn landings(&self) -> &[i64] {
        self.landings.as_slice()
    }

    /// A beat ended. `line` is the beat now starting (None at a jump).
    fn heard(&mut self, v: detector::Verdict, line: Option<i64>) {
        if self.scores_len == STRIP_LEN {
            self.scores.copy_within(1.., 0);
            self.scores_len -= 1;
        }
        self.scores[self.scores_len] = v.score.map_or(-99.0, |s| s.clamp(-60.0, 60.0));
        self.scores_len += 1;
        self.energy = v.energy;
        self.asleep = v.score.is_none();
        if v.burst && line.is_some() {
            let bpb = self.settings.beats_per_bar as i64;
            let landing = (v.beat.div_euclid(bpb) + 1) * bpb;
            if self.engine.busy_at(landing) {
                return; // the cat is still running its last burst
            }
            self.landing = Some(landing);
            self.landings.push(landing);
        }
    }

    fn show(&mut self) {
        let mood = if self.engine.kind().is_some() {
            3.0
        } else if self.asleep {
            0.0
        } else if self.energy >= 1.0 {
            2.0
        } else {
            1.0
        };
        let beats = ((detector::NAP_BARS + self.settings.window_bars)
            * self.settings.beats_per_bar)
            .min(self.scores_len)
            .min(STRIP_LEN);
        let cat = self.cat.as_mut_slice();
        cat[0] = mood;
        cat[1] = self.energy;
        cat[2] = self.engine.kind().map_or(-1.0, |k| k as u8 as f32);
        cat[3] = beats as f32;
        cat[4] = self.settings.beats_per_bar as f32;
        cat[5] = if self.landing.is_some() { 1.0 } else { 0.0 };
        let strip = self.strip.as_mut_slice();
        strip.fill(-99.0);
        strip[..beats].copy_from_slice(&self.scores[self.scores_len - beats..self.scores_len]);
    }
}

nxs::export_effect!(Schroedinger);
