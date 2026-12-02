//! Whiskers: drums pluck a tuned resonator bank.
//!
//! Every hit in the input plucks a "whisker", a modal resonator tuned to a note of a
//! chord, so a hat loop turns into an arpeggio that moves with the beat. The design
//! and its measurements are in `docs/whiskers.md`.
//!
//! ```text
//!            ┌─ crossover ─ low  ─ detector ─┐ hits ─▶ arp: which whisker ─┐ plucks
//!  exciter ──┤  (LR4)      mid  ─ detector ─┤                             ├──────▶ ┌──────────┐
//!  (main or  │             high ─ detector ─┤ held part × Sustain ────────┘ halo   │  modal   │ wet
//!  sidechain)└──────────── all  ─ detector ─┘                                      │  bank    ├─ trim ─ soft ─┐
//!                                                                                  │ 16 slots │  (match) limit │
//!                                     notes (Follow / Chord / Scale) ─▶ slots ───▶ │ × 10 modes│               │
//!                                                                                  └──────────┘               │
//!  in ─────────────────────────────────────────────────────────── dry ──────────────── Mix (equal power) ◀────┘
//!                                                                                         │
//!                                                                     Output ─ Bypass ─ out
//! ```
//!
//! - **Slots.** Sixteen resonators of up to ten modes ([`SLOTS`] × [`SLOT_MODES`]
//!   lanes for [`MAX_MODES`] modes). At most eight are the current notes; the rest
//!   let notes that left the chord ring out at their own pitch, and let a re-plucked
//!   note's old ringing fade while a fresh slot takes the pluck (the choke). A chord
//!   change reuses a slot that already rings the same note, then a silent one, and
//!   only then fades out the quietest ringing one (8 ms) before retuning it.
//! - **Control rate.** Every [`CHUNK`] samples, counted through block boundaries:
//!   slots, energies, the per-whisker limit and the loudness trim.
//! - **Latency**: none for the dry. A pluck lands 1 ms after its hit is detected,
//!   to catch the hit's peak.

/// Hit detection, shared with Nine Lives (it lives in `nxs-dsp`).
pub use nxs_dsp::excite;
/// The materials, shared with Nine Lives (they live in `nxs-dsp`).
pub use nxs_dsp::materials;
pub mod pitch;

use nxs::{Audio, Host, Instrument, Plugin, SharedBuffer};
use nxs_dsp::crossover::Crossover;
use nxs_dsp::modal::{self, LANE, ModalBank};
use nxs_dsp::{KWeighting, Smoothed, db_to_gain};

use excite::Detector;
use materials::Material;
use pitch::{Arp, Held, MAX_WHISKERS, Notes, Pattern};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const MIX: u32 = 0;
    pub const OUTPUT: u32 = 1;
    pub const SOURCE: u32 = 2;
    pub const ROOT: u32 = 3;
    pub const CHORD: u32 = 4;
    pub const SCALE: u32 = 5;
    pub const OCTAVE: u32 = 6;
    pub const WHISKERS: u32 = 7;
    pub const PATTERN: u32 = 8;
    pub const ROUTING: u32 = 9;
    pub const MATERIAL: u32 = 10;
    pub const DECAY: u32 = 11;
    pub const TONE: u32 = 12;
    pub const SENSITIVITY: u32 = 13;
    pub const SUSTAIN: u32 = 14;
    pub const EXCITER: u32 = 15;
    pub const WIDTH: u32 = 16;
    /// The factory preset last picked; the UI applies it, the DSP ignores it.
    pub const PRESET: u32 = 17;
    pub const BYPASS: u32 = 18;
}
const NUM_PARAMS: usize = params::BYPASS as usize + 1;

/// Resonator slots: eight notes, and eight more to ring out and choke in.
pub const SLOTS: usize = 16;
/// Mode places per slot (three lanes of four); the largest material fills ten.
pub const SLOT_MODES: usize = 12;
const SLOT_LANES: usize = SLOT_MODES / LANE;
/// The most modes that can ring at once: 16 slots × 10 = 160, in 48 lanes.
pub const MAX_MODES: usize = SLOTS * materials::MAX_MODES;
/// Samples per control step.
pub const CHUNK: usize = 32;
/// Crossover frequencies of the three detection bands (kick | snare, toms | hats).
pub const SPLITS: (f32, f32) = (250.0, 3000.0);
/// Longest T60 any mode gets (the Decay knob times a material's longest ratio).
pub const MAX_T60: f32 = 30.0;
/// A re-plucked whisker's old ringing fades with this time constant (seconds) while
/// a fresh slot takes the pluck (see `Whiskers::strike`): what a plectrum or a
/// mallet does to a string or bar that still rings.
pub const CHOKE_SECONDS: f32 = 0.008;
/// How long a ringing whisker takes to move to a new pan (seconds).
const PAN_GLIDE_SECONDS: f32 = 0.03;
/// Plucks of one whisker this close together (seconds) are one pluck: a hit that
/// several bands see, or a flam.
const MERGE_SECONDS: f32 = 0.005;
/// A choking slot is silenced and freed 60 dB under its energy when it was choked.
const CHOKED: f32 = 1e-6;
/// Slots kept free for re-plucks: ringing notes are choked to keep this many.
const FREE_FOR_CHOKE: usize = 2;
/// A band's hit plucks only if its peak is at least this share of the whole
/// signal's (−20 dB).
const BAND_SHARE: f32 = 0.1;
/// A stolen slot fades by this time constant before it is retuned (seconds).
const STEAL_FADE: f32 = 0.008;
/// A pluck's energy, in seconds of its hit's peak power: a hit at peak level p
/// rings with the energy of 40 ms of p². Calibrated so the loudness trim settles
/// near the middle of its range on drum loops, hats and vocals alike (`examples/
/// calibrate.rs`: hats about −10 dB, full kits and vocals 0 to +6 dB).
const PLUCK_SECONDS: f32 = 0.040;
/// The per-whisker limit: stored energy is held under about this many full-scale
/// plucks' worth.
const LIMIT_PLUCKS: f32 = 4.0;
/// Loudness trim: the dry and wet K-weighted power, each averaged over 3 s (gaps and
/// tails included), matched within ±12 dB. It moves at most 6 dB per second, and only
/// while the dry is above −50 dB, so a tail ringing in a gap doesn't make it climb.
const TRIM_SECONDS: f32 = 3.0;
const TRIM_RANGE_DB: f32 = 12.0;
const TRIM_SLEW_DB_PER_S: f32 = 6.0;
const TRIM_DRY_FLOOR: f64 = 1e-5;
/// The wet's soft limit: linear up to LIMIT_KNEE (−9 dBFS), then a tanh knee that
/// never passes LIMIT_CEILING (−6 dBFS). A pluck starts at once at its full
/// amplitude, so a wet matched to the dry's loudness peaks higher than the dry; this
/// keeps its peaks where Mix 50 % of a full-scale loop stays under 0 dBFS.
const LIMIT_KNEE: f32 = 0.355;
const LIMIT_CEILING: f32 = 0.5;
/// Bypass crossfade, seconds.
const BYPASS_FADE_SECONDS: f32 = 0.02;
/// Floats per whisker in the display buffer: its key, then its modes' amplitudes.
pub const DISPLAY_STRIDE: usize = 1 + materials::MAX_MODES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Follow,
    Chord,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    /// Silent and unassigned.
    Free,
    /// One of the current notes: hits pluck it.
    Active,
    /// Left the chord: rings out, never plucked.
    Ringing,
    /// Being faded out, to be retuned to the key it holds.
    Fading(u8),
    /// Re-plucked: a fresh slot took over its note, and it fades out.
    Choking,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    state: SlotState,
    key: u8,
    /// Remaining output energy (Σ |z|² / (2(1 − r²))), measured each chunk.
    energy: f32,
    /// While choking: the energy under which it is silenced and freed.
    choke_floor: f32,
    /// Samples since it was last plucked are fewer than this: a new pluck joins
    /// that one (one hit seen by several bands is one pluck).
    fresh: u32,
    /// Excitation gain from the per-whisker limit, this chunk.
    limit: f32,
    /// Sustain feed scale: √(1 − r) of the pitch mode, so a held tone rings the
    /// whisker at about the same level whatever the decay.
    halo: f32,
    /// Per-mode weights to turn |z|² into remaining energy, 1 / (2(1 − r²)).
    weights: [f32; SLOT_MODES],
    /// The slot needs ticking (sounding, or just plucked).
    awake: bool,
    /// Output gains (left, right) now, and where they glide to.
    pan: (f32, f32),
    pan_target: (f32, f32),
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            state: SlotState::Free,
            key: 0,
            energy: 0.0,
            choke_floor: 0.0,
            fresh: 0,
            limit: 1.0,
            halo: 0.0,
            weights: [0.0; SLOT_MODES],
            awake: false,
            pan: (0.0, 0.0),
            pan_target: (0.0, 0.0),
        }
    }
}

/// The params that shape the sound, turned into what the DSP uses.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    source: Source,
    root: i32,
    chord: usize,
    scale: usize,
    count: usize,
    pattern: Pattern,
    bands: bool,
    material: Material,
    decay: f32,
    tone: f32,
    ratio: f32,
    sustain: f32,
    sidechain: bool,
    width: f32,
    mix: f32,
    output: f32,
    bypass: f32,
}

impl Settings {
    fn read(raw: &[f32; NUM_PARAMS]) -> Self {
        let p = |id: u32| raw[id as usize];
        let choice = |id: u32, max: usize| (p(id).round().max(0.0) as usize).min(max);
        Self {
            source: [Source::Follow, Source::Chord, Source::Scale][choice(params::SOURCE, 2)],
            root: choice(params::ROOT, 11) as i32,
            chord: choice(params::CHORD, pitch::CHORDS.len() - 1),
            scale: choice(params::SCALE, pitch::SCALES.len() - 1),
            count: choice(params::WHISKERS, MAX_WHISKERS).max(1),
            pattern: Pattern::from_param(p(params::PATTERN)),
            bands: p(params::ROUTING) >= 0.5,
            material: Material::from_param(p(params::MATERIAL)),
            decay: p(params::DECAY).clamp(0.05, 8.0),
            tone: (p(params::TONE) / 100.0).clamp(-1.0, 1.0),
            ratio: excite::ratio(p(params::SENSITIVITY) / 100.0),
            sustain: (p(params::SUSTAIN) / 100.0).clamp(0.0, 1.0),
            sidechain: p(params::EXCITER) >= 0.5,
            width: (p(params::WIDTH) / 100.0).clamp(0.0, 1.0),
            mix: p(params::MIX).clamp(0.0, 1.0),
            output: db_to_gain(p(params::OUTPUT).clamp(-24.0, 12.0)),
            bypass: if p(params::BYPASS) >= 0.5 { 1.0 } else { 0.0 },
        }
    }

    /// The octave's root key: Octave 3 puts C on 48 (C3).
    fn root_key(raw: &[f32; NUM_PARAMS], root: i32) -> i32 {
        12 * (raw[params::OCTAVE as usize].round().clamp(1.0, 6.0) as i32 + 1) + root
    }

    /// Whatever changes the tuning of a slot (not which notes are wanted).
    fn tuning(&self) -> (Material, f32, f32, f32) {
        (self.material, self.decay, self.tone, self.width)
    }
}

pub struct Whiskers {
    rate: f32,
    raw: [f32; NUM_PARAMS],
    settings: Settings,
    octave_root: i32,
    held: Held,
    /// The notes the slots are set for, lowest first, and which slot plays each.
    notes: Notes,
    order: [usize; MAX_WHISKERS],
    slots: [Slot; SLOTS],
    bank: ModalBank,
    /// Tuning the slots were last set with.
    tuned: Option<(Material, f32, f32, f32)>,
    crossover: Crossover,
    /// Detectors: low, mid, high, and the whole signal.
    detectors: [Detector; 4],
    arps: [Arp; 4],
    /// Excitation per slot this sample, and per lane.
    excitation: [f32; SLOTS],
    lane_input: [f32; SLOTS * SLOT_LANES],
    steal_fade: f32,
    choke_fade: f32,
    merge_len: u32,
    pluck_gain: f32,
    limit_energy: f32,
    // Loudness trim.
    k_dry: KWeighting,
    k_wet: KWeighting,
    dry_power: f64,
    wet_power: f64,
    /// Slow averages of the two K-weighted powers.
    dry_avg: f64,
    wet_avg: f64,
    trim_coefficient: f64,
    trim_db: f32,
    trim: Smoothed,
    mix: Smoothed,
    output: Smoothed,
    bypass: Smoothed,
    chunk_pos: usize,
    /// Switches for the design doc's measurements (see [`Experiment`]).
    experiment: Experiment,
    display: SharedBuffer,
    status: SharedBuffer,
    /// Hits per band since the display last showed them (held for the UI).
    hit_hold: [f32; 4],
    /// How much a held hit fades per sample (to zero in 150 ms).
    hold_step: f32,
}

impl Plugin for Whiskers {
    const NUM_PARAMS: i32 = NUM_PARAMS as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let raw: [f32; NUM_PARAMS] = core::array::from_fn(|id| host.param(id as u32));
        let settings = Settings::read(&raw);
        let pluck_gain = (PLUCK_SECONDS * sample_rate).sqrt();
        let mut plugin = Self {
            rate: sample_rate,
            raw,
            settings,
            octave_root: Settings::root_key(&raw, settings.root),
            held: Held::default(),
            notes: Notes::default(),
            order: [0; MAX_WHISKERS],
            slots: [Slot::default(); SLOTS],
            bank: ModalBank::new(SLOTS * SLOT_LANES),
            tuned: None,
            crossover: Crossover::new(SPLITS.0, SPLITS.1, sample_rate),
            detectors: [Detector::new(sample_rate); 4],
            arps: [Arp::default(); 4],
            excitation: [0.0; SLOTS],
            lane_input: [0.0; SLOTS * SLOT_LANES],
            steal_fade: (-1.0 / (STEAL_FADE * sample_rate)).exp(),
            choke_fade: (-1.0 / (CHOKE_SECONDS * sample_rate)).exp(),
            merge_len: (MERGE_SECONDS * sample_rate).round() as u32,
            pluck_gain,
            limit_energy: LIMIT_PLUCKS * pluck_gain * pluck_gain,
            k_dry: KWeighting::new(sample_rate as f64),
            k_wet: KWeighting::new(sample_rate as f64),
            dry_power: 0.0,
            wet_power: 0.0,
            dry_avg: 0.0,
            wet_avg: 0.0,
            trim_coefficient: 1.0
                - (-(CHUNK as f64) / (TRIM_SECONDS as f64 * sample_rate as f64)).exp(),
            trim_db: 0.0,
            trim: Smoothed::new(1.0, 0.05, sample_rate),
            mix: Smoothed::new(settings.mix, 0.02, sample_rate),
            output: Smoothed::new(settings.output, 0.02, sample_rate),
            bypass: Smoothed::new(settings.bypass, BYPASS_FADE_SECONDS / 3.0, sample_rate),
            chunk_pos: 0,
            experiment: Experiment::default(),
            display: SharedBuffer::expose("whiskers", MAX_WHISKERS * DISPLAY_STRIDE).0,
            status: SharedBuffer::expose("status", 6).0,
            hit_hold: [0.0; 4],
            hold_step: 1.0 / (0.15 * sample_rate),
        };
        plugin.write_display(0);
        plugin
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let raw: [f32; NUM_PARAMS] = core::array::from_fn(|id| host.param(id as u32));
        if raw != self.raw {
            self.raw = raw;
            self.settings = Settings::read(&raw);
            self.octave_root = Settings::root_key(&raw, self.settings.root);
        }
        let s = self.settings;
        self.mix.set_target(s.mix);
        self.output.set_target(s.output);
        self.bypass.set_target(s.bypass);
        let frames = audio.frames();
        let sidechain = if s.sidechain {
            host.sidechain(frames)
        } else {
            None
        };

        let mut faulted = false;
        for i in 0..frames {
            if self.chunk_pos == 0 {
                self.control();
            }
            self.chunk_pos = (self.chunk_pos + 1) % CHUNK;

            let dry = [finite(audio.in_left[i]), finite(audio.in_right[i])];
            let mono = 0.5 * (dry[0] + dry[1]);
            let exciter = match sidechain {
                Some((l, r)) => 0.5 * (finite(l[i]) + finite(r[i])),
                None => mono,
            };
            self.excite(exciter);

            let (wet_l, wet_r) = self.ring();
            // Loudness trim: weigh both, apply the trim the control step set.
            let kd = self.k_dry.tick(mono as f64);
            let kw = self.k_wet.tick(0.5 * (wet_l + wet_r) as f64);
            self.dry_power += kd * kd;
            self.wet_power += kw * kw;
            let trim = self.trim.tick();
            let wet = [soft_limit(wet_l * trim), soft_limit(wet_r * trim)];

            let m = self.mix.tick();
            let (dry_gain, wet_gain) = equal_power(m);
            let output = self.output.tick();
            let bypass = self.bypass.tick();
            let mut out = [0.0f32; 2];
            for ch in 0..2 {
                let y = (dry_gain * dry[ch] + wet_gain * wet[ch]) * output;
                let y = if y.is_finite() {
                    y.clamp(-64.0, 64.0)
                } else {
                    faulted = true;
                    0.0
                };
                // No latency: bypassed, the output is the input itself.
                out[ch] = if bypass == 1.0 {
                    dry[ch]
                } else {
                    y + bypass * (dry[ch] - y)
                };
            }
            audio.out_left[i] = out[0];
            audio.out_right[i] = out[1];
        }
        if faulted {
            self.clear();
        }
        self.write_display(frames);
    }

    fn reset(&mut self) {
        self.clear();
    }
}

impl Instrument for Whiskers {
    fn note_on(&mut self, key: u8, _velocity: u8) {
        self.held.press(key);
    }

    fn note_off(&mut self, key: u8) {
        self.held.release(key);
    }
}

impl Whiskers {
    /// The notes the current settings ask for.
    fn wanted(&self) -> Notes {
        let s = &self.settings;
        match s.source {
            Source::Follow => self.held.notes(),
            Source::Chord => pitch::chord(self.octave_root, s.chord, s.count),
            Source::Scale => pitch::scale(self.octave_root, s.scale, s.count),
        }
    }

    /// The control step: notes to slots, tuning, energies, the limit and the trim.
    fn control(&mut self) {
        let wanted = self.wanted();
        if wanted != self.notes {
            self.assign(wanted);
        }
        if self.tuned != Some(self.settings.tuning()) {
            self.tuned = Some(self.settings.tuning());
            for slot in 0..SLOTS {
                self.tune(slot);
            }
        }
        for slot in 0..SLOTS {
            let lanes = slot * SLOT_LANES..(slot + 1) * SLOT_LANES;
            if !self.slots[slot].awake {
                continue;
            }
            self.bank.settle(lanes.clone());
            let mut energy = 0.0;
            for (l, lane) in lanes.clone().enumerate() {
                let e = self.bank.lane(lane).energy();
                for (k, v) in e.iter().enumerate() {
                    energy += v * self.slots[slot].weights[l * LANE + k];
                }
            }
            // A choked or stolen slot is done once it is 60 dB under where it started.
            let fading = matches!(
                self.slots[slot].state,
                SlotState::Choking | SlotState::Fading(_)
            );
            if fading && energy < self.slots[slot].choke_floor {
                self.bank.scale(lanes, 0.0);
                energy = 0.0;
            }
            let s = &mut self.slots[slot];
            s.energy = energy;
            s.limit = 1.0 / (1.0 + energy / self.limit_energy).sqrt();
            if energy == 0.0 {
                s.awake = false;
                match s.state {
                    SlotState::Ringing | SlotState::Choking => s.state = SlotState::Free,
                    SlotState::Fading(key) => {
                        s.key = key;
                        s.state = SlotState::Active;
                        self.tune(slot);
                    }
                    _ => {}
                }
            }
        }
        self.glide_pans();
        // Ring-out yields to the choke: keep FREE_FOR_CHOKE slots free for re-plucks
        // by choking the quietest notes that left the chord.
        let free = self
            .slots
            .iter()
            .filter(|s| s.state == SlotState::Free && !s.awake)
            .count();
        for _ in free..FREE_FOR_CHOKE {
            let quietest = (0..SLOTS)
                .filter(|&i| self.slots[i].state == SlotState::Ringing)
                .min_by(|&a, &b| self.slots[a].energy.total_cmp(&self.slots[b].energy));
            let Some(i) = quietest else { break };
            self.slots[i].state = SlotState::Choking;
            self.slots[i].choke_floor = self.slots[i].energy * CHOKED;
        }
        self.update_trim();
    }

    /// Glides every ringing slot's output gains to its new pan, one small step per
    /// sample over PAN_GLIDE_SECONDS, so a note that changes rank, or a Width change,
    /// never steps the level of a ringing mode. Stepped at once that clicked up to 9 dB
    /// over the steady sound, and stepped every 32 samples, 4 dB.
    fn glide_pans(&mut self) {
        let samples = (PAN_GLIDE_SECONDS * self.rate) as u32;
        for slot in 0..SLOTS {
            let s = &mut self.slots[slot];
            if s.pan == s.pan_target {
                continue;
            }
            s.pan = s.pan_target;
            let pan = s.pan;
            for l in 0..SLOT_LANES {
                self.bank
                    .glide_outputs(slot * SLOT_LANES + l, pan.0, pan.1, samples);
            }
        }
    }

    /// Gives each wanted note a slot (see the module docs for the order of choice).
    fn assign(&mut self, wanted: Notes) {
        // Current notes that left: ring out.
        for s in self.slots.iter_mut() {
            if s.state == SlotState::Active && !wanted.as_slice().contains(&s.key) {
                s.state = SlotState::Ringing;
            }
        }
        for (rank, &key) in wanted.as_slice().iter().enumerate() {
            let same = |s: &Slot| match s.state {
                SlotState::Active | SlotState::Ringing => s.key == key,
                SlotState::Fading(k) => k == key,
                SlotState::Free | SlotState::Choking => false,
            };
            let slot = if let Some(i) = self.slots.iter().position(same) {
                if self.slots[i].state == SlotState::Ringing {
                    self.slots[i].state = SlotState::Active;
                }
                i
            } else if let Some(i) = self.slots.iter().position(|s| s.state == SlotState::Free) {
                self.slots[i].state = SlotState::Active;
                self.slots[i].key = key;
                self.tune(i);
                i
            } else {
                // Every slot rings: steal the quietest that isn't wanted. With eight
                // notes and sixteen slots one always exists.
                let i = (0..SLOTS)
                    .filter(|&i| {
                        matches!(
                            self.slots[i].state,
                            SlotState::Ringing | SlotState::Choking | SlotState::Fading(_)
                        )
                    })
                    .min_by(|&a, &b| self.slots[a].energy.total_cmp(&self.slots[b].energy))
                    .unwrap_or(0);
                self.slots[i].state = SlotState::Fading(key);
                self.slots[i].choke_floor = self.slots[i].energy * CHOKED;
                i
            };
            self.order[rank] = slot;
        }
        self.notes = wanted;
        // Pans follow the rank, so retune the outputs of the current notes.
        for rank in 0..self.notes.len() {
            self.tune(self.order[rank]);
        }
    }

    /// Sets a slot's modes for its key, the material, the decay, the tone and its pan.
    fn tune(&mut self, slot: usize) {
        let s = self.settings;
        let key = self.slots[slot].key;
        let hz = 440.0 * 2f64.powf((key as f64 - 69.0) / 12.0);
        let table = s.material.modes_at(hz);
        let modes = table.as_slice();
        // Amplitudes (a design choice, not from the tables): each mode above the pitch
        // falls as ratio^−e, e = 1 − Tone (Tone −1 dark … +1 flat); normalised so a
        // pluck's energy is the same for every material and tone.
        let tilt = 1.0 - s.tone as f64;
        let mut amps = [0.0f64; materials::MAX_MODES];
        for (a, &(ratio, _)) in amps.iter_mut().zip(modes) {
            *a = ratio.max(1.0).powf(-tilt);
        }
        let norm = amps.iter().map(|a| a * a).sum::<f64>().sqrt();
        // Pan by rank across the current notes (ringing slots keep theirs).
        let n = self.notes.len();
        let rank = (0..n).find(|&r| self.order[r] == slot);
        let x = match rank {
            Some(r) if n > 1 => s.width * (2.0 * r as f32 / (n - 1) as f32 - 1.0),
            _ => 0.0,
        };
        let angle = (x + 1.0) * core::f32::consts::FRAC_PI_4;
        let (left, right) = (angle.cos(), angle.sin());
        // A note that left the chord keeps its pan. A slot that rings glides to its new
        // pan (see `glide_pans`); a silent one takes it at once.
        let keep_pan = rank.is_none() && self.slots[slot].state != SlotState::Free;
        if !keep_pan {
            self.slots[slot].pan_target = (left, right);
            if !self.slots[slot].awake {
                self.slots[slot].pan = (left, right);
            }
        }
        let pan = self.slots[slot].pan;

        let mut weights = [0.0f32; SLOT_MODES];
        for m in 0..SLOT_MODES {
            let mode = slot * SLOT_MODES + m;
            match modes.get(m).filter(|_| m < materials::MAX_MODES) {
                Some(&(ratio, decay)) => {
                    let t60 = (s.decay * decay as f32).clamp(0.01, MAX_T60);
                    let f = (hz * ratio) as f32;
                    let (a, b) = modal::pole(f, t60, self.rate);
                    let r = (a * a + b * b).sqrt();
                    let g = modal::unit_energy_gain(r);
                    self.bank.set_pole(mode, (a, b));
                    self.bank.set_input(mode, (amps[m] / norm) as f32 * g);
                    self.bank.set_output(mode, pan.0, pan.1);
                    weights[m] = if r > 0.0 {
                        1.0 / (2.0 * (1.0 - r * r)).max(1e-9)
                    } else {
                        0.0
                    };
                }
                None => {
                    self.bank.set_pole(mode, (0.0, 0.0));
                    self.bank.set_input(mode, 0.0);
                    self.bank.set_output(mode, 0.0, 0.0);
                }
            }
        }
        let pitch = s.material.pitch_mode();
        let r_pitch = modal::radius(
            (s.decay * modes[pitch].1 as f32).clamp(0.01, MAX_T60),
            self.rate,
        );
        self.slots[slot].halo = (1.0 - r_pitch).max(0.0).sqrt();
        self.slots[slot].weights = weights;
    }

    /// One sample of the exciter: hits become plucks, the held part feeds the halo.
    fn excite(&mut self, x: f32) {
        self.excitation = [0.0; SLOTS];
        let s = self.settings;
        let n = self.notes.len();
        if self.experiment.plain {
            for rank in 0..n {
                self.excitation[self.order[rank]] = x * self.pluck_gain;
            }
            self.detectors[3].tick(x, s.ratio);
            return;
        }
        let bands = self.crossover.tick(x);
        let all = self.detectors[3].tick(x, s.ratio);
        let ticks = [0, 1, 2].map(|b| self.detectors[b].tick(bands[b], s.ratio));
        if n == 0 {
            return;
        }
        if s.bands {
            for (b, tick) in ticks.iter().enumerate() {
                let (start, len) = group(b, n);
                // A band plucks only when it carries a real share of the hit: within
                // BAND_SHARE of the whole signal's peak. A hat's leak into the low band
                // through the crossover is far under that, and would otherwise pluck
                // the low whiskers quietly at every hat.
                let gate = if self.experiment.band_gate {
                    BAND_SHARE
                } else {
                    0.0
                };
                let share = tick
                    .pluck
                    .filter(|&p| p >= gate * self.detectors[3].level());
                if let Some(peak) = share {
                    self.hit_hold[b] = 1.0;
                    self.pluck(b, start, len, peak);
                }
                let held = tick.held * s.sustain;
                if held != 0.0 {
                    for rank in start..start + len {
                        let slot = self.order[rank];
                        self.excitation[slot] += held * self.slots[slot].halo;
                    }
                }
            }
        } else {
            if let Some(peak) = all.pluck {
                self.hit_hold[3] = 1.0;
                self.pluck(3, 0, n, peak);
            }
            let held = all.held * s.sustain;
            if held != 0.0 {
                for rank in 0..n {
                    let slot = self.order[rank];
                    self.excitation[slot] += held * self.slots[slot].halo;
                }
            }
        }
    }

    /// A hit of strength `peak` plucks the next whisker of the group `start..start+len`.
    fn pluck(&mut self, arp: usize, start: usize, len: usize, peak: f32) {
        let pattern = self.settings.pattern;
        let amplitude = peak * self.pluck_gain;
        if pattern == Pattern::Chord {
            // Every whisker of the group, sharing the pluck's energy.
            let share = amplitude / (len as f32).sqrt();
            for rank in start..start + len {
                self.strike(rank, share);
            }
        } else {
            let w = self.arps[arp].next(pattern, len);
            self.strike(start + w, amplitude);
        }
    }

    /// Plucks the whisker of rank `rank` with `amplitude`.
    ///
    /// If it still rings, the pluck goes to a fresh slot tuned to the same note, and
    /// the old one is choked: it fades with a time constant of [`CHOKE_SECONDS`], as a
    /// plectrum or mallet damps a string or bar it strikes again. Without the choke a
    /// dense loop tops the whiskers up into a drone; done in place, in a few ms, it
    /// smears the note across its neighbours (a thump). With no slot free the pluck
    /// lands on the ringing one, unchoked.
    fn strike(&mut self, rank: usize, amplitude: f32) {
        let old = self.order[rank];
        let mut slot = old;
        let ringing = self.slots[old].awake && self.slots[old].state == SlotState::Active;
        let fresh = self.slots[old].fresh > 0;
        if ringing && !fresh && self.experiment.choke {
            let free = (0..SLOTS)
                .find(|&i| self.slots[i].state == SlotState::Free && !self.slots[i].awake);
            if let Some(new) = free {
                // The fresh slot is the old one's twin: same note, same tuning.
                for l in 0..SLOT_LANES {
                    self.bank
                        .copy_tuning(old * SLOT_LANES + l, new * SLOT_LANES + l);
                }
                let o = self.slots[old];
                self.slots[new] = Slot {
                    state: SlotState::Active,
                    limit: 1.0,
                    energy: 0.0,
                    awake: false,
                    ..o
                };
                self.slots[old].state = SlotState::Choking;
                self.slots[old].choke_floor = o.energy.max(self.limit_energy) * CHOKED;
                self.order[rank] = new;
                slot = new;
            }
        }
        self.excitation[slot] += amplitude;
        self.slots[slot].fresh = self.merge_len;
    }

    /// One sample of the bank: excitation in (limited per whisker), stereo out.
    fn ring(&mut self) -> (f32, f32) {
        let (mut left, mut right) = (0.0, 0.0);
        for slot in 0..SLOTS {
            let s = &mut self.slots[slot];
            let mut x = self.excitation[slot];
            match s.state {
                // Fading and choking slots take no excitation: they are on their way
                // out.
                SlotState::Fading(_) | SlotState::Choking => x = 0.0,
                SlotState::Free if x == 0.0 && !s.awake => continue,
                _ => {}
            }
            if x != 0.0 {
                s.awake = true;
            }
            if !s.awake {
                continue;
            }
            s.fresh = s.fresh.saturating_sub(1);
            let lanes = slot * SLOT_LANES..(slot + 1) * SLOT_LANES;
            // Plain filtering is measured as plain filtering: no limit.
            let x = if self.experiment.plain {
                x
            } else {
                x * s.limit
            };
            for lane in lanes.clone() {
                self.lane_input[lane] = x;
            }
            let (l, r) = self.bank.tick(lanes.clone(), &self.lane_input);
            match s.state {
                SlotState::Fading(_) => self.bank.scale(lanes, self.steal_fade),
                SlotState::Choking => self.bank.scale(lanes, self.choke_fade),
                _ => {}
            }
            left += l;
            right += r;
        }
        (left, right)
    }

    /// The loudness trim's control step (see [`TRIM_SECONDS`]).
    fn update_trim(&mut self) {
        let k = self.trim_coefficient;
        let n = CHUNK as f64;
        // Powers summed over the last chunk, as means, into slow averages.
        let (dry, wet) = (self.dry_power / n, self.wet_power / n);
        self.dry_power = 0.0;
        self.wet_power = 0.0;
        // Both averages run all the time, tails and gaps included, so their ratio is
        // the loudness of the whole stretch; the trim only moves while the dry plays.
        self.dry_avg += k * (dry - self.dry_avg);
        self.wet_avg += k * (wet - self.wet_avg);
        if dry > TRIM_DRY_FLOOR && self.wet_avg > 1e-12 {
            let target = (10.0 * (self.dry_avg / self.wet_avg).log10()) as f32;
            let target = target.clamp(-TRIM_RANGE_DB, TRIM_RANGE_DB);
            let step = TRIM_SLEW_DB_PER_S * CHUNK as f32 / self.rate;
            self.trim_db += (target - self.trim_db).clamp(-step, step);
        }
        self.trim.set_target(db_to_gain(self.trim_db));
    }

    /// Back to exactly what `new` builds for the params last read.
    fn clear(&mut self) {
        self.held.clear();
        self.notes = Notes::default();
        self.slots = [Slot::default(); SLOTS];
        self.bank.clear();
        self.tuned = None;
        self.crossover.reset();
        for d in &mut self.detectors {
            d.reset();
        }
        self.arps = [Arp::default(); 4];
        self.excitation = [0.0; SLOTS];
        self.k_dry.reset();
        self.k_wet.reset();
        self.dry_power = 0.0;
        self.wet_power = 0.0;
        self.dry_avg = 0.0;
        self.wet_avg = 0.0;
        self.trim_db = 0.0;
        self.trim.set_immediate(1.0);
        self.mix.settle();
        self.output.settle();
        self.bypass.settle();
        self.chunk_pos = 0;
        self.hit_hold = [0.0; 4];
    }

    /// The display: per current note, its key and each mode's amplitude; and the
    /// status: trim in dB, held hits per band (low, mid, high, all), slots ringing.
    fn write_display(&mut self, frames: usize) {
        let n = self.notes.len();
        let d = self.display.as_mut_slice();
        for w in 0..MAX_WHISKERS {
            let row = &mut d[w * DISPLAY_STRIDE..(w + 1) * DISPLAY_STRIDE];
            if w < n {
                let slot = self.order[w];
                row[0] = self.notes.as_slice()[w] as f32;
                for m in 0..materials::MAX_MODES {
                    let mode = slot * SLOT_MODES + m;
                    let e = self.bank.lane(mode / LANE).energy()[mode % LANE];
                    row[1 + m] = e.sqrt();
                }
            } else {
                row.fill(0.0);
                row[0] = -1.0;
            }
        }
        let st = self.status.as_mut_slice();
        st[0] = self.trim_db;
        for b in 0..4 {
            st[1 + b] = self.hit_hold[b];
            // Held for 150 ms, so the UI (about 30 buffers a second) sees every hit.
            self.hit_hold[b] = (self.hit_hold[b] - self.hold_step * frames as f32).max(0.0);
        }
        // How many slots ring (the CPU test checks its worst case really is one).
        st[5] = self.slots.iter().filter(|s| s.awake).count() as f32;
    }

    /// Switches parts of the design on and off, for the design doc's measurements.
    #[doc(hidden)]
    pub fn set_experiment(&mut self, experiment: Experiment) {
        self.experiment = experiment;
    }

    /// The current loudness trim, dB.
    pub fn trim_db(&self) -> f32 {
        self.trim_db
    }

    /// The display buffer.
    pub fn display(&self) -> &[f32] {
        self.display.as_slice()
    }
}

/// Parts of the design that the design doc measures by switching them off. Plugins
/// always run the default.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Experiment {
    /// Plain filtering: the whole input feeds every whisker, without hits, arp or the
    /// per-whisker limit.
    pub plain: bool,
    /// Re-plucks hand over to a fresh slot and choke the old one.
    pub choke: bool,
    /// A band plucks only with a real share of the hit ([`BAND_SHARE`]).
    pub band_gate: bool,
}

impl Default for Experiment {
    fn default() -> Self {
        Self {
            plain: false,
            choke: true,
            band_gate: true,
        }
    }
}

/// The ranks of `n` notes that band `b` plucks: low the lower half, high the upper
/// half, mid the middle half, so a hats-only loop still walks half the whiskers.
pub fn group(b: usize, n: usize) -> (usize, usize) {
    let half = n.div_ceil(2);
    match b {
        0 => (0, half),
        1 => ((n - half) / 2, half),
        _ => (n - half, half),
    }
}

/// Dry and wet gains for Mix, equal power: the wet is matched to the dry's
/// loudness, and the two are uncorrelated, so their powers add.
fn equal_power(mix: f32) -> (f32, f32) {
    // Exact at the ends: in f32, cos(π/2) is −4.4e-8, not 0, and the dry would leak.
    if mix <= 0.0 {
        return (1.0, 0.0);
    }
    if mix >= 1.0 {
        return (0.0, 1.0);
    }
    let a = mix * core::f32::consts::FRAC_PI_2;
    (a.cos(), a.sin())
}

/// Linear to [`LIMIT_KNEE`], then a tanh knee that never passes [`LIMIT_CEILING`].
#[inline]
fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= LIMIT_KNEE {
        x
    } else {
        let room = LIMIT_CEILING - LIMIT_KNEE;
        (LIMIT_KNEE + room * ((a - LIMIT_KNEE) / room).tanh()).copysign(x)
    }
}

#[inline]
fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

nxs::export_instrument!(Whiskers);
