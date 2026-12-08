//! Hot Tin Roof: a rhythm machine that plays itself, for hard, metallic, ever-changing
//! beats: drill'n'bass rolls, lopsided loops of different lengths, hits that never
//! sound quite the same twice.
//!
//! ```text
//!  song position ─▶ sequencer (4 lanes: own Steps, Rate, Euclid or drawn; hashed
//!                    Mutate / Chance / Roll per bar; rolls in closed form)
//!                        │ hits, timed to the sample
//!                        ▼
//!   KICK  (Boots & Cats' machine kick) ─ × Shape ─ Level ─┐
//!   SNARE (Boots & Cats' machine snare) ─ × Shape ─ Level ─┤
//!   METAL (modal: bell, triangle, splash, tube) ─ × Shape ─ Level ─┼─ Level ─ ceiling ─ out
//!   BLIP  (sine ↔ square pulse) ─ × Shape ─ Level ─────────┘
//! ```
//!
//! The host gives notes at block start only, with no sample offsets (contract §4),
//! so the plugin runs its own sequencer: every hit, ratchet and roll is placed on its
//! sample from the song position. Notes are performance switches (see [`Instrument`]).
//! The design and its measurements: `docs/rhythm-machine/phase0.md`, `docs/hot-tin-roof.md`.

pub mod blip;
pub mod metal;
pub mod sequencer;

use nxs::{Audio, EnvelopeParams, EnvelopeView, Host, Instrument, Plugin, SharedBuffer, State};
use nxs_dsp::drums::boots::{Boots, BootsSettings};
use nxs_dsp::drums::cats::{Cats, CatsSettings};
use nxs_dsp::drums::parts::{Drum, SLOTS};
use nxs_dsp::{Adsr, Smoothed, db_to_gain};

use blip::{Blip, BlipSettings};
use metal::{Kind, Metal, MetalSettings};
use sequencer::{Event, Globals, LANES, LaneSettings, MAX_STEPS, RATES, Sequencer, StepValue};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const LEVEL: u32 = 0;
    pub const SEED: u32 = 1;
    pub const MUTATE: u32 = 2;
    pub const LOCK: u32 = 3;
    /// The bar Lock freezes: the UI writes the bar playing when Lock is pressed.
    pub const LOCK_BAR: u32 = 4;
    /// Bar length in beats (quarters).
    pub const BAR: u32 = 5;
    /// The factory preset last picked (the UI applies it; the DSP ignores it).
    pub const PRESET: u32 = 6;
    /// The shared ADSR ("Shape") takes ids 10..=17.
    pub const SHAPE: u32 = 10;
    /// Lane `l`'s params start at `LANE + l·LANE_STRIDE`; offsets below.
    pub const LANE: u32 = 20;
    pub const LANE_STRIDE: u32 = 24;

    pub const STEPS: u32 = 0;
    pub const HITS: u32 = 1;
    pub const ROTATE: u32 = 2;
    pub const RATE: u32 = 3;
    pub const CHANCE: u32 = 4;
    pub const SWING: u32 = 5;
    pub const PUSH: u32 = 6;
    pub const LANE_LEVEL: u32 = 7;
    pub const ROLL_CHANCE: u32 = 8;
    pub const REPEATS: u32 = 9;
    pub const ROLL_SYNC: u32 = 10;
    pub const ROLL_RATE: u32 = 11;
    pub const ROLL_NOTE: u32 = 12;
    pub const CURVE: u32 = 13;
    pub const ROLL_PITCH: u32 = 14;
    pub const ROLL_DECAY: u32 = 15;
    pub const MODE: u32 = 16;
    pub const TUNE: u32 = 17;
    pub const DECAY: u32 = 18;
    /// Kick Punch, Snare Snap, Metal Material, Blip Shape.
    pub const CHARACTER: u32 = 19;
    /// Metal only.
    pub const VARY: u32 = 20;

    pub const fn lane(lane: usize, offset: u32) -> u32 {
        LANE + lane as u32 * LANE_STRIDE + offset
    }
}

const SHAPE: EnvelopeParams = EnvelopeParams::at(params::SHAPE);
/// Lane order everywhere: Kick, Snare, Metal, Blip.
pub const KICK: usize = 0;
pub const SNARE: usize = 1;
pub const METAL: usize = 2;
pub const BLIP: usize = 3;
/// Custom-state keys of the drawn steps, one per lane.
pub const DRAWN_KEYS: [&str; LANES] = ["kick", "snare", "metal", "blip"];
/// Drawn steps a lane plays until the user draws its own (the state has no value for
/// its key). The UI shows the same text as the editor's fallback; test.mjs checks that
/// the two agree.
pub const DRAWN_DEFAULTS: [&str; LANES] = [
    "2 0 0 0 1 0 0 1 0 0 1 0 0 0 1 0 2 0 0 0 1 0 0 1 0 0 1 0 1 0 1 0",
    "0 0 0 0 2 0 0 0 0 0 0 1 2 0 0 0 0 0 0 0 2 0 0 1 0 0 0 0 2 0 1 1",
    "1 0 1 1 0 1 0 1 0 1 1 0 1 0 2 0 1 0 1 1 0 1 0 1 0 1 1 0 1 0 2 1",
    "0 1 0 0 1 0 0 0 1 0 2 0 0 1 0 0 1 0 0 0 1 0 2 0 0 1 0 1 0 0 1 0",
];
/// MIDI keys (General MIDI drum map, as Boots & Cats): held while playing, they force
/// fills; pressed while stopped, they play the lane's sound once.
pub const FILL_KEYS: [u8; LANES] = [36, 38, 42, 46];
/// One octave up (C2, D2, F#2, A#2): held, they mute the lane.
pub const MUTE_KEYS: [u8; LANES] = [48, 50, 54, 58];

/// The output never goes above −0.5 dBFS: a soft clip that is a wire below its knee.
pub const CEILING: f32 = 0.944_060_86; // 10^(−0.5/20), rounded down in f32
pub const KNEE: f32 = 0.5;
/// Headroom on the lanes' sum: the default pattern peaks under the knee, so the
/// ceiling is a safety, not part of the sound (Level's +6 dB drives into it).
pub const MIX: f32 = 0.5;
/// How long the display's hit lights take to fade.
const LIGHT_SECONDS: f32 = 0.12;
/// The display's pattern rows are recomputed at least this often (samples), so a
/// param change shows; and whenever a lane's loop starts over.
const PATTERN_REFRESH: u32 = 4096;

/// The ceiling: a wire up to `KNEE`, then a tanh curve that never passes `CEILING`.
/// Memoryless, so it adds no latency and hits stay on their samples.
#[inline]
pub fn ceiling(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        return x;
    }
    let room = CEILING - KNEE;
    // f32 rounding can land a hair above the ceiling: clamp the last step.
    x.signum() * (KNEE + room * ((a - KNEE) / room).tanh()).min(CEILING)
}

/// Display buffer `lanes`: [playing, bar], then per lane [playhead, steps, light,
/// roll progress, 32 step codes]. A step code is 0 rest, 1 hit, 2 accent, 3 ghost,
/// plus 4 if it rolls.
pub const DISPLAY_HEADER: usize = 2;
pub const DISPLAY_LANE: usize = 4 + MAX_STEPS;
pub const DISPLAY_LEN: usize = DISPLAY_HEADER + LANES * DISPLAY_LANE;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sounds {
    kick_hz: f32,
    kick_decay: f32,
    punch: f32,
    snare_tune: f32,
    snare_decay: f32,
    snap: f32,
    metal: Kind,
    metal_tune: f32,
    metal_decay: f32,
    vary: f32,
    blip_hz: f32,
    blip_decay: f32,
    blip_shape: f32,
}

struct Settings {
    lanes: [LaneSettings; LANES],
    globals: Globals,
    sounds: Sounds,
    levels: [f32; LANES],
}

fn db(value: f32) -> f32 {
    if value <= -60.0 {
        0.0
    } else {
        db_to_gain(value)
    }
}

/// What the sequencer plays, read from the params: each lane's pattern and rolls, and
/// the settings they share.
pub fn read_sequence(host: &Host) -> ([LaneSettings; LANES], Globals) {
    let p = |id: u32| host.param(id);
    let lp = |lane: usize, offset: u32| host.param(params::lane(lane, offset));
    let lanes = core::array::from_fn(|l| {
        let steps = (lp(l, params::STEPS).round() as u32).clamp(1, MAX_STEPS as u32);
        LaneSettings {
            steps,
            hits: (lp(l, params::HITS).round().max(0.0) as u32).min(steps),
            rotate: lp(l, params::ROTATE).round().max(0.0) as u32,
            rate: (lp(l, params::RATE).round().max(0.0) as usize).min(RATES.len() - 1),
            chance: lp(l, params::CHANCE),
            swing: (lp(l, params::SWING) as f64 / 100.0).clamp(0.5, 0.75),
            push_seconds: lp(l, params::PUSH) as f64 / 1000.0,
            roll_chance: lp(l, params::ROLL_CHANCE),
            repeats: lp(l, params::REPEATS).round().clamp(2.0, 16.0) as u32,
            roll_sync: (lp(l, params::ROLL_SYNC) >= 0.5)
                .then(|| lp(l, params::ROLL_NOTE).round().max(0.0) as usize),
            roll_seconds: lp(l, params::ROLL_RATE).clamp(6.0, 45.0) as f64 / 1000.0,
            curve: lp(l, params::CURVE).clamp(-1.0, 1.0) as f64,
            roll_pitch: lp(l, params::ROLL_PITCH),
            roll_decay: lp(l, params::ROLL_DECAY).clamp(0.05, 1.0),
            drawn: lp(l, params::MODE) >= 0.5,
        }
    });
    let globals = Globals {
        seed: p(params::SEED).round().max(0.0) as u32,
        mutate: p(params::MUTATE),
        lock: (p(params::LOCK) >= 0.5).then(|| p(params::LOCK_BAR).round().max(0.0) as i64),
        bar: p(params::BAR).round().clamp(1.0, 16.0) as i64,
    };
    (lanes, globals)
}

impl Settings {
    fn read(host: &Host) -> Self {
        let lp = |lane: usize, offset: u32| host.param(params::lane(lane, offset));
        let (lanes, globals) = read_sequence(host);
        Self {
            lanes,
            globals,
            sounds: Sounds {
                kick_hz: lp(KICK, params::TUNE),
                kick_decay: lp(KICK, params::DECAY),
                punch: lp(KICK, params::CHARACTER),
                snare_tune: lp(SNARE, params::TUNE),
                snare_decay: lp(SNARE, params::DECAY),
                snap: lp(SNARE, params::CHARACTER),
                metal: Kind::from_param(lp(METAL, params::CHARACTER)),
                metal_tune: lp(METAL, params::TUNE),
                metal_decay: lp(METAL, params::DECAY),
                vary: lp(METAL, params::VARY),
                blip_hz: lp(BLIP, params::TUNE),
                blip_decay: lp(BLIP, params::DECAY),
                blip_shape: lp(BLIP, params::CHARACTER),
            },
            levels: core::array::from_fn(|l| db(lp(l, params::LANE_LEVEL))),
        }
    }
}

/// A note waiting for the next block: (key, velocity or 0 for a release).
type Note = (u8, u8);
const MAX_NOTES: usize = 32;

/// What the newest hit of a lane did to its sound, for the knobs' modulation arcs.
#[derive(Clone, Copy, Default)]
struct Shown {
    tune: f32,
    decay: f32,
}

pub struct HotTinRoof {
    rate: f32,
    sequencer: Sequencer,
    drawn: [[StepValue; MAX_STEPS]; LANES],
    state_bytes: [u8; 512],
    adsr: Adsr,
    kick: Drum<Boots>,
    snare: Drum<Cats>,
    metal: Drum<Metal>,
    blip: Drum<Blip>,
    notes: [Note; MAX_NOTES],
    note_count: usize,
    muted: [bool; LANES],
    lane_levels: [Smoothed; LANES],
    level: Smoothed,
    // UI.
    shape_view: EnvelopeView,
    display: SharedBuffer,
    modulation: SharedBuffer,
    lights: [f32; LANES],
    rolls: [f32; LANES],
    shown: [Option<Shown>; LANES],
    /// Per lane: the loop start (step) the display's row was computed for.
    rows_for: [i64; LANES],
    since_rows: u32,
}

impl Plugin for HotTinRoof {
    const NUM_PARAMS: i32 = (params::LANE + 3 * params::LANE_STRIDE + params::VARY + 1) as i32;

    fn new(rate: f32, host: &Host) -> Self {
        // Blip's MinBLEP table: built here, once, so the audio thread only reads it.
        nxs_dsp::minblep::MinBlep::shared();
        let settings = Settings::read(host);
        let smooth = |value: f32| Smoothed::new(value, 0.02, rate);
        Self {
            rate,
            sequencer: Sequencer::new(),
            drawn: core::array::from_fn(|lane| {
                let mut steps = [0; MAX_STEPS];
                parse_steps(DRAWN_DEFAULTS[lane].as_bytes(), &mut steps);
                steps
            }),
            state_bytes: [0; 512],
            adsr: Adsr::new(SHAPE.read(host, rate), rate),
            kick: Drum::new(rate),
            snare: Drum::new(rate),
            metal: Drum::new(rate),
            blip: Drum::new(rate),
            notes: [(0, 0); MAX_NOTES],
            note_count: 0,
            muted: [false; LANES],
            lane_levels: settings.levels.map(smooth),
            level: smooth(db(host.param(params::LEVEL))),
            shape_view: EnvelopeView::new(SHAPE, LANES * SLOTS),
            display: SharedBuffer::expose("lanes", DISPLAY_LEN).0,
            modulation: SharedBuffer::expose("modulation", 4 * LANES).0,
            lights: [0.0; LANES],
            rolls: [0.0; LANES],
            shown: [None; LANES],
            rows_for: [i64::MIN; LANES],
            since_rows: 0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.frames();
        let settings = Settings::read(host);
        self.adsr.set(SHAPE.read(host, self.rate), self.rate);
        for (smoothed, &level) in self.lane_levels.iter_mut().zip(&settings.levels) {
            smoothed.set_target(level);
        }
        self.level.set_target(db(host.param(params::LEVEL)));

        let transport = host.transport();
        let position = transport.position_quarters;
        self.take_notes(position, &settings);

        self.sequencer.advance(
            position,
            transport.samples_per_quarter,
            self.rate as f64,
            frames,
            &settings.lanes,
            &settings.globals,
            &self.drawn,
        );

        // Render up to each hit, fire it, carry on.
        let mut start = 0;
        for i in 0..self.sequencer.events().len() {
            let event = self.sequencer.events()[i];
            self.render(audio.out_left, audio.out_right, start, event.offset);
            if !self.muted[event.lane] {
                self.trigger(&event, &settings.sounds);
            }
            start = event.offset;
        }
        self.render(audio.out_left, audio.out_right, start, frames);

        self.update_ui(frames, position, transport.samples_per_quarter, &settings);
    }

    /// The transport stopped, or an offline render starts or ends: from here on it
    /// must play exactly as a fresh instance would with these params (contract §4).
    fn reset(&mut self) {
        for smoothed in self.lane_levels.iter_mut().chain([&mut self.level]) {
            smoothed.settle();
        }
        self.kick.reset();
        self.snare.reset();
        self.metal.reset();
        self.blip.reset();
        self.sequencer.stop();
        self.note_count = 0;
        self.muted = [false; LANES];
        self.lights = [0.0; LANES];
        self.rolls = [0.0; LANES];
        self.shown = [None; LANES];
        self.rows_for = [i64::MIN; LANES];
    }

    fn state_changed(&mut self, state: &State) {
        for (lane, key) in DRAWN_KEYS.iter().enumerate() {
            self.drawn[lane] = [0; MAX_STEPS];
            match state.string(key, &mut self.state_bytes) {
                Some(text) => parse_steps(text, &mut self.drawn[lane]),
                None => parse_steps(DRAWN_DEFAULTS[lane].as_bytes(), &mut self.drawn[lane]),
            }
        }
        self.rows_for = [i64::MIN; LANES];
    }
}

/// Reads drawn steps ("1 0 0 2 0 1 …", the kit's sequence text): up to 32 values,
/// each 0 (rest), 1 (hit) or 2 (accent). Loop and release marks mean nothing here.
pub fn parse_steps(text: &[u8], out: &mut [StepValue; MAX_STEPS]) {
    let mut n = 0;
    let mut i = 0;
    while i < text.len() && n < MAX_STEPS {
        let c = text[i];
        if c.is_ascii_digit() || c == b'-' {
            let negative = c == b'-';
            if negative {
                i += 1;
            }
            let mut value: u32 = 0;
            while i < text.len() && text[i].is_ascii_digit() {
                value = value
                    .saturating_mul(10)
                    .saturating_add((text[i] - b'0') as u32);
                i += 1;
            }
            out[n] = if negative { 0 } else { value.min(2) as u8 };
            n += 1;
        } else {
            i += 1;
        }
    }
}

impl Instrument for HotTinRoof {
    /// Notes act at the next block (contract §4), so they queue here.
    ///
    /// - C1, D1, F#1, A#1 (36, 38, 42, 46), held while playing: a fill on Kick,
    ///   Snare, Metal or Blip. Every step whose roll starts from the next block on plays
    ///   and rolls, at the key's velocity, until the key is let go.
    /// - The same keys while stopped: the lane's sound once (audition).
    /// - C2, D2, F#2, A#2 (48, 50, 54, 58), held: the lane is muted from its next hit.
    fn note_on(&mut self, key: u8, velocity: u8) {
        if self.note_count < MAX_NOTES {
            self.notes[self.note_count] = (key, velocity.max(1));
            self.note_count += 1;
        }
    }

    fn note_off(&mut self, key: u8) {
        if self.note_count < MAX_NOTES {
            self.notes[self.note_count] = (key, 0);
            self.note_count += 1;
        }
    }
}

impl HotTinRoof {
    fn take_notes(&mut self, position: Option<f64>, settings: &Settings) {
        for i in 0..self.note_count {
            let (key, velocity) = self.notes[i];
            let gain = velocity as f32 / 127.0;
            if let Some(lane) = MUTE_KEYS.iter().position(|&k| k == key) {
                self.muted[lane] = velocity > 0;
            } else if let Some(lane) = FILL_KEYS.iter().position(|&k| k == key) {
                match (position, velocity) {
                    (Some(at), 0) => self.sequencer.fill(lane, None, at),
                    (Some(at), _) => self.sequencer.fill(lane, Some(gain), at),
                    (None, 0) => {}
                    (None, _) => {
                        // Stopped: play the sound once, as the lane's plain hit would.
                        let event = Event {
                            lane,
                            gain,
                            pitch: 0.0,
                            decay: 1.0,
                            key: nxs_dsp::hash::key(&[
                                settings.globals.seed as u64,
                                lane as u64,
                                0xA0D1,
                            ]),
                            index: 0,
                            of: 1,
                            offset: 0,
                        };
                        self.trigger(&event, &settings.sounds);
                    }
                }
            }
        }
        self.note_count = 0;
    }

    fn trigger(&mut self, e: &Event, s: &Sounds) {
        let rate = self.rate;
        let seed = ((e.key >> 32) as u32) | 1;
        let factor = 2f32.powf(e.pitch / 12.0);
        let shown = match e.lane {
            KICK => {
                let kick = BootsSettings {
                    morph: 1.0,
                    pitch: (s.kick_hz * factor).min(0.2 * rate),
                    boom: s.kick_decay * e.decay,
                    punch: s.punch,
                };
                self.kick
                    .hit_with(&kick, e.gain, None, rate, |v| v.reseed(seed));
                Shown {
                    tune: kick.pitch,
                    decay: kick.boom,
                }
            }
            SNARE => {
                let snare = CatsSettings {
                    morph: 1.0,
                    tone: 0.5,
                    snap: s.snap,
                    decay: s.snare_decay * e.decay,
                };
                let pitch = 2f32.powf((s.snare_tune + e.pitch) / 12.0);
                self.snare.hit_with(&snare, e.gain, None, rate, |v| {
                    v.reseed(seed);
                    v.scale_pitch(pitch);
                });
                Shown {
                    tune: s.snare_tune + e.pitch,
                    decay: snare.decay,
                }
            }
            METAL => {
                let metal = MetalSettings {
                    kind: s.metal,
                    tune: s.metal_tune + e.pitch,
                    decay: s.metal_decay * e.decay,
                    vary: s.vary,
                    key: e.key,
                };
                self.metal.hit(&metal, e.gain, None, rate);
                Shown {
                    tune: metal.tune,
                    decay: metal.decay,
                }
            }
            _ => {
                let blip = BlipSettings {
                    hz: s.blip_hz * factor,
                    decay: s.blip_decay * e.decay,
                    shape: s.blip_shape,
                };
                self.blip.hit(&blip, e.gain, None, rate);
                Shown {
                    tune: blip.hz,
                    decay: blip.decay,
                }
            }
        };
        let lane = e.lane;
        self.lights[lane] = e.gain.max(0.3);
        self.rolls[lane] = if e.of > 1 {
            (e.index + 1) as f32 / e.of as f32
        } else {
            0.0
        };
        self.shown[lane] = (e.of > 1 && (e.pitch != 0.0 || e.decay != 1.0)).then_some(shown);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32], from: usize, to: usize) {
        for i in from..to {
            let kick = self.kick.tick(&self.adsr) * self.lane_levels[KICK].tick();
            let snare = self.snare.tick(&self.adsr) * self.lane_levels[SNARE].tick();
            let metal = self.metal.tick(&self.adsr) * self.lane_levels[METAL].tick();
            let blip = self.blip.tick(&self.adsr) * self.lane_levels[BLIP].tick();
            let mixed = ((kick + snare) + (metal + blip)) * (MIX * self.level.tick());
            let out = ceiling(mixed);
            left[i] = out;
            right[i] = out;
        }
    }

    fn update_ui(&mut self, frames: usize, position: Option<f64>, spq: f64, settings: &Settings) {
        let fall = (-(frames as f32) / (LIGHT_SECONDS * self.rate)).exp();
        for lane in 0..LANES {
            self.lights[lane] *= fall;
            if self.lights[lane] < 0.02 {
                self.lights[lane] = 0.0;
                self.rolls[lane] = 0.0;
            }
        }
        self.since_rows = self.since_rows.saturating_add(frames as u32);
        let refresh = self.since_rows >= PATTERN_REFRESH;
        if refresh {
            self.since_rows = 0;
        }

        let display = self.display.as_mut_slice();
        display[0] = position.is_some() as u8 as f32;
        display[1] = position.map_or(-1.0, |p| (p / settings.globals.bar as f64).floor() as f32);
        for lane in 0..LANES {
            let s = &settings.lanes[lane];
            let at = DISPLAY_HEADER + lane * DISPLAY_LANE;
            let timing = sequencer::Timing::new(s, spq.max(1.0), self.rate as f64);
            // The step playing now, from the song position (rest: the first step).
            let now = position.map(|p| ((p - timing.push) / timing.step).floor() as i64);
            let steps = s.steps as i64;
            let cycle = now.unwrap_or(0).div_euclid(steps) * steps;
            display[at] = now.map_or(-1.0, |k| k.rem_euclid(steps) as f32);
            display[at + 1] = steps as f32;
            display[at + 2] = self.lights[lane];
            display[at + 3] = self.rolls[lane];
            if refresh || self.rows_for[lane] != cycle {
                self.rows_for[lane] = cycle;
                for i in 0..MAX_STEPS {
                    display[at + 4 + i] = if (i as i64) < steps {
                        let d = self.sequencer.decide(
                            lane,
                            cycle + i as i64,
                            s,
                            &settings.globals,
                            &self.drawn[lane],
                        );
                        if d.plays {
                            (d.kind + if d.rolls { 4 } else { 0 }) as f32
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                }
            }
        }

        // Roll Pitch and Roll Decay move Tune and Decay: the knobs show it while a
        // roll's hit sounds.
        let modulation = self.modulation.as_mut_slice();
        let sounding = [
            self.kick.sounding().is_some(),
            self.snare.sounding().is_some(),
            self.metal.sounding().is_some(),
            self.blip.sounding().is_some(),
        ];
        for lane in 0..LANES {
            let at = 4 * lane;
            match self.shown[lane].filter(|_| sounding[lane]) {
                Some(shown) => {
                    modulation[at] = params::lane(lane, params::TUNE) as f32;
                    modulation[at + 1] = shown.tune;
                    modulation[at + 2] = params::lane(lane, params::DECAY) as f32;
                    modulation[at + 3] = shown.decay;
                }
                None => {
                    modulation[at] = -1.0;
                    modulation[at + 1] = 0.0;
                    modulation[at + 2] = -1.0;
                    modulation[at + 3] = 0.0;
                }
            }
        }

        for (slot, shape) in self.kick.shapes().iter().enumerate() {
            self.shape_view.show(slot, shape, &self.adsr);
        }
        for (slot, shape) in self.snare.shapes().iter().enumerate() {
            self.shape_view.show(SLOTS + slot, shape, &self.adsr);
        }
        for (slot, shape) in self.metal.shapes().iter().enumerate() {
            self.shape_view.show(2 * SLOTS + slot, shape, &self.adsr);
        }
        for (slot, shape) in self.blip.shapes().iter().enumerate() {
            self.shape_view.show(3 * SLOTS + slot, shape, &self.adsr);
        }
    }
}

nxs::export_instrument!(HotTinRoof);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ceiling_is_a_wire_below_the_knee_and_never_reached() {
        for x in [-0.5, -0.2, 0.0, 0.3, 0.5] {
            assert_eq!(ceiling(x), x);
        }
        let mut previous = f32::NEG_INFINITY;
        for i in -2000..=2000 {
            let y = ceiling(i as f32 / 100.0);
            assert!(y >= previous && y.abs() <= CEILING);
            previous = y;
        }
        assert!(ceiling(1e30).abs() <= CEILING && ceiling(f32::MAX).is_finite());
    }

    #[test]
    fn drawn_steps_parse_from_the_kit_text() {
        let mut out = [9; MAX_STEPS];
        parse_steps(b"1 0 2 | 0 7 / -1", &mut out);
        assert_eq!(&out[..6], &[1, 0, 2, 0, 2, 0]);
    }
}
