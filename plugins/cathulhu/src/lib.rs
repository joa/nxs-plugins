//! Cathulhu: an instrument that learns a sound and plays it as a synth.
//!
//! The producer drops a sound into the UI. `learn.js` analyses it there, on their
//! machine, into a small parametric model (sinusoids, a noise band envelope, sparse
//! breakpoints; docs/cathulhu/design.md) and saves only that model in the custom
//! state. This crate decodes the model ([`model`]) and plays it ([`synth`]): eight
//! voices, each reading the model at its own model time, transposed with formants that
//! partly stay in place, through the shared ADSR and LFO.

pub mod model;
pub mod synth;

use nxs::{
    Audio, EnvelopeParams, EnvelopeView, Host, Instrument, LfoParams, LfoView, Plugin,
    SharedBuffer, State,
};
use nxs_dsp::lfo::{Lfo, Onset};
use nxs_dsp::{Adsr, Smoothed, db_to_gain};

use model::{MAX_BYTES, MAX_TEXT, Model};
use synth::{Settings, Tables, VELOCITY_GAIN_EXPONENT, Voice, Wobble};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const VOLUME: u32 = 0;
    pub const TONE: u32 = 1;
    pub const BRIGHT: u32 = 2;
    pub const FOLLOW: u32 = 3;
    pub const SHIFT: u32 = 4;
    pub const STRETCH: u32 = 5;
    pub const ATTACK: u32 = 6;
    pub const SPEED: u32 = 7;
    pub const SPEED_SYNC: u32 = 8;
    pub const LENGTH: u32 = 9;
    pub const POSITION: u32 = 10;
    pub const HOLD: u32 = 11;
    pub const BLUR: u32 = 12;
    pub const VELOCITY_BRIGHT: u32 = 13;
    pub const TRANSPOSE: u32 = 14;
    pub const LFO_PITCH: u32 = 15;
    pub const LFO_POSITION: u32 = 16;
    pub const LFO_BRIGHT: u32 = 17;
    /// The shared ADSR (with Loop) takes 18..=26.
    pub const ENVELOPE: u32 = 18;
    /// The shared LFO block takes 27..=36.
    pub const LFO: u32 = 27;
}

const ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::ENVELOPE).looping();
const LFO: LfoParams = LfoParams::at(params::LFO);
const VOICES: usize = 8;
/// How far the noise colour follows the note (design §3, E3c).
const NOISE_FOLLOW: f32 = 0.0;
/// Params the LFO moves, shown on their knobs: (id, value now) pairs.
const MODULATED: [u32; 2] = [params::POSITION, params::BRIGHT];

pub struct Cathulhu {
    rate: f32,
    tables: Tables,
    model: Model,
    /// A decoded model waiting for the voices to fade before it replaces `model`.
    spare: Model,
    pending: bool,
    text: Box<[u8]>,
    bytes: Box<[u8]>,
    voices: Box<[Voice]>,
    notes: u64,
    adsr: Adsr,
    settings: Settings,
    /// Semitones added to every key.
    transpose: f32,
    volume: Smoothed,
    lfo: Lfo,
    onsets: [Onset; VOICES],
    voice_lfos: [Lfo; VOICES],
    lfo_now: [f32; VOICES],
    scratch: Box<[f32]>,
    envelope_view: EnvelopeView,
    lfo_view: LfoView,
    /// Per voice: model position (0..1) and level, for the playheads (−1 when silent).
    playheads: SharedBuffer,
    modulation: SharedBuffer,
}

impl Cathulhu {
    fn read_settings(&mut self, host: &Host) {
        let p = |id| host.param(id);
        let transport = host.transport();
        let speed = if p(params::SPEED_SYNC) >= 0.5 {
            // Synced: the whole sound lasts the chosen note length at the song tempo.
            let index =
                (p(params::LENGTH).max(0.0) as usize).min(nxs::envelope::DIVISIONS.len() - 1);
            let quarters = nxs::envelope::DIVISIONS[index].1.max(1.0 / 16.0);
            let seconds = quarters * transport.samples_per_quarter / self.rate as f64;
            (self.model.duration as f64 / seconds.max(1e-3)) as f32
        } else {
            p(params::SPEED).clamp(0.0, 400.0) / 100.0
        };
        self.settings = Settings {
            tone: p(params::TONE).clamp(-1.0, 1.0),
            bright: p(params::BRIGHT).clamp(-12.0, 12.0),
            follow: p(params::FOLLOW).clamp(0.0, 1.0),
            shift: p(params::SHIFT).clamp(-1.0, 1.0),
            stretch: p(params::STRETCH).clamp(-1.0, 1.0),
            attack: p(params::ATTACK).clamp(-1.0, 1.0),
            speed: speed.clamp(0.0, 64.0),
            position: p(params::POSITION).clamp(0.0, 1.0),
            hold: p(params::HOLD) >= 0.5,
            blur: p(params::BLUR).clamp(0.0, 1.0),
            velocity_bright: p(params::VELOCITY_BRIGHT).clamp(0.0, 2.0),
            noise_follow: NOISE_FOLLOW,
        };
        self.transpose = p(params::TRANSPOSE).clamp(-24.0, 24.0).round();
    }

    fn pick_voice(&self, key: u8) -> usize {
        let voices = &self.voices;
        voices
            .iter()
            .position(|v| v.is_active() && v.key == key)
            .or_else(|| voices.iter().position(|v| !v.is_active()))
            .unwrap_or_else(|| {
                voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.started)
                    .map_or(0, |(i, _)| i)
            })
    }
}

impl Plugin for Cathulhu {
    const NUM_PARAMS: i32 = (params::LFO + nxs::lfo::COUNT) as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let mut plugin = Self {
            rate: sample_rate,
            tables: Tables::new(sample_rate),
            model: Model::new(),
            spare: Model::new(),
            pending: false,
            text: vec![0; MAX_TEXT].into_boxed_slice(),
            bytes: vec![0; MAX_BYTES].into_boxed_slice(),
            voices: (0..VOICES).map(|_| Voice::default()).collect(),
            notes: 0,
            adsr: Adsr::new(ENVELOPE.read(host, sample_rate), sample_rate),
            settings: Settings::default(),
            transpose: 0.0,
            volume: Smoothed::new(db_to_gain(host.param(params::VOLUME)), 0.02, sample_rate),
            lfo: Lfo::default(),
            onsets: [Onset::default(); VOICES],
            voice_lfos: core::array::from_fn(|i| Lfo::seeded(0x5EED + i as u32)),
            lfo_now: [0.0; VOICES],
            scratch: vec![0.0; 4096].into_boxed_slice(),
            envelope_view: EnvelopeView::new(ENVELOPE, VOICES),
            lfo_view: LfoView::new(LFO, VOICES),
            playheads: SharedBuffer::expose("voices", 2 * VOICES).0,
            modulation: SharedBuffer::expose("modulation", 2 * MODULATED.len()).0,
        };
        plugin.read_settings(host);
        plugin
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.out_left.len();
        self.read_settings(host);
        self.adsr.set(ENVELOPE.read(host, self.rate), self.rate);
        self.volume
            .set_target(db_to_gain(host.param(params::VOLUME)));

        // A new model replaces the old one once every voice has faded out.
        if self.pending {
            if self.voices.iter().any(|v| v.is_active()) {
                for voice in &mut self.voices {
                    if voice.kill >= 1.0 && voice.is_active() {
                        voice.kill(self.rate);
                    }
                }
            } else {
                core::mem::swap(&mut self.model, &mut self.spare);
                self.pending = false;
                for voice in &mut self.voices {
                    voice.reset();
                }
            }
        }

        // The shared LFO: locked to the song while synced and playing, else free. It
        // steps every SUB samples, not once a block: at block 4096 a vibrato would
        // otherwise move 12 times a second.
        const SUB: usize = 128;
        let lfo = LFO.read(host);
        let depth_cents = host.param(params::LFO_PITCH).clamp(0.0, 100.0);
        let depth_position = host.param(params::LFO_POSITION).clamp(0.0, 1.0);
        let depth_bright = host.param(params::LFO_BRIGHT).clamp(0.0, 12.0);

        let out = &mut self.scratch[..frames];
        out.fill(0.0);
        let mut newest: Option<(usize, u64)> = None;
        let mut start = 0;
        while start < frames {
            let end = (start + SUB).min(frames);
            let step = (end - start) as f32 / self.rate;
            match lfo.song_phase(&host.transport()) {
                Some(phase) if !lfo.retrigger && start == 0 => self.lfo.set_phase(phase),
                _ => self.lfo.advance(lfo.hz, step),
            }
            let smoothing = lfo.smoothing(step);
            for (i, voice) in self.voices.iter_mut().enumerate() {
                if !voice.is_active() {
                    continue;
                }
                let phase_lfo = if lfo.retrigger {
                    self.voice_lfos[i].advance(lfo.hz, step);
                    &self.voice_lfos[i]
                } else {
                    &self.lfo
                };
                self.onsets[i].advance(step);
                let raw = lfo.polarise(phase_lfo.value(lfo.shape, lfo.phase_offset))
                    * self.onsets[i].depth(lfo.delay, lfo.fade);
                self.lfo_now[i] += (raw - self.lfo_now[i]) * smoothing;
                let value = self.lfo_now[i];
                let wobble = Wobble {
                    cents: value * depth_cents,
                    position: value * depth_position,
                    bright: value * depth_bright,
                };
                let velocity_db = 20.0
                    * VELOCITY_GAIN_EXPONENT
                    * (voice.velocity.max(1) as f32 / self.model.ref_velocity).log10();
                voice.render(
                    &mut out[start..end],
                    &self.model,
                    &self.settings,
                    &self.tables,
                    &self.adsr,
                    velocity_db,
                    wobble,
                );
                if newest.is_none_or(|(_, started)| started < voice.started) {
                    newest = Some((i, voice.started));
                }
            }
            start = end;
        }
        for (i, sample) in out.iter_mut().enumerate() {
            let y = *sample * self.volume.tick();
            // The model never makes NaN, but the host disables a device that does once.
            let y = if y.is_finite() {
                y.clamp(-8.0, 8.0)
            } else {
                0.0
            };
            audio.out_left[i] = y;
            audio.out_right[i] = y;
        }

        // The UI's live views.
        let duration = self.model.duration.max(1e-6);
        let heads = self.playheads.as_mut_slice();
        for (slot, voice) in self.voices.iter().enumerate() {
            self.envelope_view.show(slot, &voice.envelope, &self.adsr);
            let active = voice.is_active();
            let phase = if lfo.retrigger {
                self.voice_lfos[slot].phase()
            } else {
                self.lfo.phase()
            };
            self.lfo_view
                .show(slot, active.then_some((phase, self.lfo_now[slot])));
            heads[2 * slot] = if active {
                (voice.tau / duration).clamp(0.0, 1.0)
            } else {
                -1.0
            };
            heads[2 * slot + 1] = if active { voice.level } else { 0.0 };
        }
        let m = self.modulation.as_mut_slice();
        match newest {
            Some((i, _)) => {
                let value = self.lfo_now[i];
                m[0] = MODULATED[0] as f32;
                m[1] = (self.settings.position + value * depth_position).clamp(0.0, 1.0);
                m[2] = MODULATED[1] as f32;
                m[3] = (self.settings.bright + value * depth_bright).clamp(-12.0, 12.0);
            }
            None => m.copy_from_slice(&[-1.0, 0.0, -1.0, 0.0]),
        }
    }

    fn reset(&mut self) {
        for voice in &mut self.voices {
            voice.reset();
        }
    }

    fn state_changed(&mut self, state: &State) {
        // Only `model` matters to the DSP. Anything unreadable keeps the current model.
        let Some(text) = state.string("model", &mut self.text) else {
            return;
        };
        let len = text.len();
        if self
            .spare
            .decode_text(&self.text[..len], &mut self.bytes)
            .is_ok()
        {
            if self.voices.iter().any(|v| v.is_active()) {
                // Sounding voices fade out first (process does the swap).
                self.pending = true;
            } else {
                core::mem::swap(&mut self.model, &mut self.spare);
                self.pending = false;
            }
        } else {
            // The spare is half-overwritten now: a model waiting in it is gone, so the
            // swap is off and the current model stays.
            self.pending = false;
        }
    }
}

impl Instrument for Cathulhu {
    fn note_on(&mut self, key: u8, velocity: u8) {
        self.notes += 1;
        let index = self.pick_voice(key);
        let hz = 440.0 * 2f64.powf((key as f64 + self.transpose as f64 - 69.0) / 12.0);
        let ratio = hz / self.model.root_hz.max(1.0);
        let seed = self.notes as u32;
        let voice = &mut self.voices[index];
        voice.key = key;
        voice.velocity = velocity;
        voice.started = self.notes;
        voice.start(&self.model, &self.settings, &self.tables, ratio, seed);
        self.onsets[index].reset();
        self.voice_lfos[index].reset();
    }

    fn note_off(&mut self, key: u8) {
        for voice in &mut self.voices {
            if voice.key == key && voice.envelope.is_gated() {
                voice.release();
            }
        }
    }
}

nxs::export_instrument!(Cathulhu);
