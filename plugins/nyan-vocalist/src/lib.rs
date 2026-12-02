//! Nyan Vocalist: an instrument that sings.
//!
//! A source-filter voice (see `docs/design.md` for why not a waveguide):
//!
//! ```text
//!  notes ─► voice allocation ─► per voice:  LF glottal source ─► Klatt cascade tract ─┐
//!  (mono legato / retrigger / 4-voice poly)  (Rd, jitter, shimmer,  (formants, nasal     │
//!                                             vibrato, breath)       pole–zero, frication)│
//!                                                                                        ▼
//!  phrase (custom state) ─► step per note ─► articulation                  sum ─► level ─► soft clip ─► out
//! ```
//!
//! Modules:
//! - [`phonemes`]: the phoneme set and the target table (`crates/dsp/data/vocal/targets.csv`).
//! - [`source`]: glottal pulses (band-limited LF wavetables), perturbations, breath.
//! - [`tract`]: the filters.
//! - [`voice`]: one voice's articulation timeline, glide and envelope.
//! - [`phrase`]: the phrase in custom state.

/// The phoneme table, shared with Nine Lives (it lives in `nxs-dsp`).
pub use nxs_dsp::vocal::phonemes;
pub mod phrase;
pub mod source;
/// The vocal tract, shared with Nine Lives (it lives in `nxs-dsp`).
pub use nxs_dsp::vocal::tract;
pub mod voice;

use nxs::{
    Audio, EnvelopeParams, EnvelopeView, Host, Instrument, Plugin, Scope, SharedBuffer, State,
};
use nxs_dsp::glottal::GlottalTables;
use nxs_dsp::{Adsr, AdsrSettings, Saturator, Smoothed, db_to_gain};
use phonemes::{Phoneme, Targets};
use phrase::{MAX_STEPS, Phrase, STATE_BYTES, Step};
use source::SourceSettings;
use tract::CONTROL_BLOCK;
use voice::{Rates, Voice, VoiceSettings};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const LEVEL: u32 = 0;
    pub const PHONEME: u32 = 1;
    pub const TENSENESS: u32 = 2;
    pub const BREATH: u32 = 3;
    pub const JITTER: u32 = 4;
    pub const SHIMMER: u32 = 5;
    pub const VIBRATO_RATE: u32 = 6;
    pub const VIBRATO_DEPTH: u32 = 7;
    pub const MORPH: u32 = 8;
    pub const TRACT: u32 = 9;
    pub const MODE: u32 = 10;
    pub const GLIDE: u32 = 11;
    pub const LEAD: u32 = 12;
    pub const DRIVE: u32 = 13;
    pub const PHRASE: u32 = 14;
    pub const STEP: u32 = 15;
    /// The shared ADSR block takes ids 16..=23.
    pub const ENVELOPE: u32 = 16;
}

const ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::ENVELOPE);
/// Voices in Poly mode. Mono modes use the first.
pub const VOICES: usize = 4;
/// Notes remembered for mono legato (returning to a held note on release).
const HELD: usize = 16;
/// Note events waiting for their Lead time.
const QUEUE: usize = 64;
const SMOOTHING_SECONDS: f32 = 0.02;
/// How long Tenseness and Breath take to follow their knobs (95 %).
const PARAM_GLIDE_SECONDS: f32 = 0.03;
/// Voices are normalised to equal loudness (see `voice::LOUDNESS_REFERENCE`); this
/// puts one voice at full velocity near −18 dBFS RMS (peaks near −12 dBFS) at Level
/// 0 dB. That leaves room for four voices and for Drive before the soft clip bends
/// anything; Level goes to +12 dB for a hotter signal.
const OUTPUT_TRIM: f32 = 0.05;

/// Samples in the waveform buffer (the rainbow).
pub const WAVE_LEN: usize = 256;
/// Floats in the telemetry buffer. Layout (all for the most recent sounding voice):
///
/// | index | meaning                                   |
/// |-------|-------------------------------------------|
/// | 0     | output level (RMS, held and decaying)      |
/// | 1     | sung f0, Hz                               |
/// | 2..6  | F1..F4, Hz                                |
/// | 6..10 | B1..B4, Hz                                |
/// | 10    | jaw opening 0..1                          |
/// | 11    | lip rounding 0..1                         |
/// | 12    | lips closed 0..1                          |
/// | 13    | nasality 0..1                             |
/// | 14    | frication 0..1                            |
/// | 15    | phoneme index sounding                    |
/// | 16    | phrase step sounding (−1 if none)         |
/// | 17    | 1 while any voice sounds, else 0           |
/// | 18    | seconds rendered while sounding (moves the stars) |
/// | 19    | phrase length                             |
/// | 20    | phrase step the next note will sing (−1 if the phrase is off) |
pub const TELEMETRY_LEN: usize = 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Legato,
    Retrigger,
    Poly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhraseMode {
    Off,
    Step,
    Auto,
}

#[derive(Clone, Copy, Debug)]
enum EventKind {
    On {
        key: u8,
        velocity: u8,
        step: Option<Step>,
        step_index: i32,
    },
    Off {
        key: u8,
    },
}

#[derive(Clone, Copy, Debug)]
struct Event {
    /// Samples until it fires.
    due: i64,
    kind: EventKind,
}

pub struct NyanVocalist {
    sample_rate: f32,
    tables: GlottalTables,
    targets: Targets,
    voices: [Voice; VOICES],
    note_counter: u64,
    held: [u8; HELD],
    held_len: usize,
    queue: [Option<Event>; QUEUE],
    arrivals: [Arrival; ARRIVALS],
    arrivals_len: usize,
    adsr: Adsr,
    /// What `adsr` was last set from: setting it costs a few `powf`.
    adsr_settings: AdsrSettings,
    level: Smoothed,
    drive: Smoothed,
    saturator: Saturator,
    /// Gain into the soft clip and the make-up gain after it (1/√pre), as (value,
    /// per-sample step) ramps across each control block.
    drive_gain: (f32, f32),
    makeup: (f32, f32),
    settings: VoiceSettings,
    mode: Mode,
    phrase_mode: PhraseMode,
    lead_seconds: f32,
    control_counter: usize,

    phrase: Phrase,
    state_text: Box<[u8]>,
    /// The Step param, and in Auto the notes sung since the last reset. In Auto a
    /// note sings step (Step + notes) mod length: ◀/▶ move Step by one, which always
    /// changes the param, and the UI can aim any step by moving Step by the distance
    /// from the next one. Resetting starts again at Step.
    step_param: i32,
    auto_notes: usize,
    /// Tenseness (as ln Rd) and Breath, smoothed at control rate so turning them never
    /// steps.
    rd_smooth: (f32, f32),
    breath_smooth: (f32, f32),
    sounding_step: i32,
    /// Set by `reset`: the next block starts every glide on its knob, as `new` does.
    /// `reset` itself can't: it has no params, and they may have moved since the last
    /// block.
    settle: bool,

    scope: Scope,
    telemetry: SharedBuffer,
    /// Where each voice is on the envelope, for the UI's curve.
    envelope_view: EnvelopeView,
    meter: f32,
    sounding_seconds: f32,
}

impl Plugin for NyanVocalist {
    const NUM_PARAMS: i32 = (params::ENVELOPE + nxs::envelope::COUNT) as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let settings = read_settings(host, sample_rate);
        let step_param = host.param(params::STEP).round() as i32;
        let mut voices = [Voice::new(1); VOICES];
        for (i, v) in voices.iter_mut().enumerate() {
            *v = Voice::new(0x9E37_79B9_u32.wrapping_mul(i as u32 + 1));
        }
        let tables = GlottalTables::new(sample_rate);
        let mut targets = Targets::builtin();
        targets.calibrate(&tables, sample_rate, voice::LOUDNESS_REFERENCE);
        Self {
            sample_rate,
            tables,
            targets,
            voices,
            note_counter: 0,
            held: [0; HELD],
            held_len: 0,
            queue: [None; QUEUE],
            arrivals: [Arrival::Off { key: 0 }; ARRIVALS],
            arrivals_len: 0,
            adsr: Adsr::new(ENVELOPE.read(host, sample_rate), sample_rate),
            adsr_settings: ENVELOPE.read(host, sample_rate),
            level: Smoothed::new(
                db_to_gain(host.param(params::LEVEL)),
                SMOOTHING_SECONDS,
                sample_rate,
            ),
            // The drive is smoothed at control rate, once per CONTROL_BLOCK samples.
            drive: Smoothed::new(
                host.param(params::DRIVE),
                SMOOTHING_SECONDS,
                sample_rate / CONTROL_BLOCK as f32,
            ),
            saturator: Saturator::default(),
            drive_gain: (drive_gain(host.param(params::DRIVE)), 0.0),
            makeup: (1.0 / drive_gain(host.param(params::DRIVE)).sqrt(), 0.0),
            settings,
            mode: read_mode(host),
            phrase_mode: read_phrase_mode(host),
            lead_seconds: host.param(params::LEAD) / 1000.0,
            control_counter: 0,
            phrase: Phrase::default(),
            state_text: vec![0; STATE_BYTES].into_boxed_slice(),
            step_param,
            auto_notes: 0,
            rd_smooth: (settings.source.rd.ln(), settings.source.rd.ln()),
            breath_smooth: (settings.source.breath, settings.source.breath),
            sounding_step: -1,
            settle: false,
            scope: Scope::new("wave", WAVE_LEN),
            telemetry: SharedBuffer::expose("voice", TELEMETRY_LEN).0,
            envelope_view: EnvelopeView::new(ENVELOPE, VOICES),
            meter: 0.0,
            sounding_seconds: 0.0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.read_params(host);
        self.arrive();
        for out in audio.out_left.iter_mut() {
            if self.control_counter == 0 {
                self.control();
            }
            self.control_counter = (self.control_counter + 1) % CONTROL_BLOCK;

            let mut sum = 0.0;
            for voice in self.voices.iter_mut().filter(|v| v.is_active()) {
                sum += voice.tick(&self.tables, &self.adsr, &self.settings);
            }
            // Level, then the soft clip: at Drive 0 it is a safety ceiling at 0 dBFS
            // (under 0.5 % distortion below −12 dBFS); Drive pushes up to 18 dB into it.
            self.drive_gain.0 += self.drive_gain.1;
            self.makeup.0 += self.makeup.1;
            let x = sum * OUTPUT_TRIM * self.level.tick() * self.drive_gain.0;
            let y = 1.5 * self.saturator.tick(x / 1.5) * self.makeup.0;
            // Never pass on a non-finite sample: the host would disable the device.
            // (A voice whose filters went bad is reset on its next control tick.)
            *out = if y.is_finite() { y } else { 0.0 };
        }

        for voice in &mut self.voices {
            voice.flush();
        }
        for (slot, voice) in self.voices.iter().enumerate() {
            self.envelope_view.show(slot, voice.envelope(), &self.adsr);
        }
        self.scope.write(audio.out_left);
        self.update_telemetry(audio.out_left);
        audio.out_right.copy_from_slice(audio.out_left);
    }

    /// Back to how `new` left it, with the current params and phrase, so the next play
    /// sounds like a render (contract §4): voices and their noise, the control-rate
    /// grid, the note order, and every glide that was still under way.
    fn reset(&mut self) {
        for voice in &mut self.voices {
            voice.reset();
        }
        self.note_counter = 0;
        self.queue = [None; QUEUE];
        self.arrivals_len = 0;
        self.held_len = 0;
        self.saturator.reset();
        self.control_counter = 0;
        self.settle = true;
        // A render always starts the phrase from the selected step.
        self.auto_notes = 0;
        self.sounding_step = -1;
        self.meter = 0.0;
        self.sounding_seconds = 0.0;
    }

    fn state_changed(&mut self, state: &State) {
        self.phrase = match state.string("phrase", &mut self.state_text) {
            Some(text) => Phrase::parse(text),
            None => Phrase::default(),
        };
    }
}

impl Instrument for NyanVocalist {
    // Notes arrive before `process`, which is where this block's params are read. So
    // they are only noted here, and handled at the top of `process` with the current
    // Phrase, Step, Mode and Lead (see `NyanVocalist::arrive`).
    fn note_on(&mut self, key: u8, velocity: u8) {
        self.note_arrived(Arrival::On { key, velocity });
    }

    fn note_off(&mut self, key: u8) {
        self.note_arrived(Arrival::Off { key });
    }
}

/// A note event as the host delivered it, before Lead and the phrase are applied.
#[derive(Clone, Copy, Debug)]
enum Arrival {
    On { key: u8, velocity: u8 },
    Off { key: u8 },
}

/// Note events one block can deliver before `process` handles them.
const ARRIVALS: usize = 128;

impl NyanVocalist {
    fn note_arrived(&mut self, arrival: Arrival) {
        if self.arrivals_len < ARRIVALS {
            self.arrivals[self.arrivals_len] = arrival;
            self.arrivals_len += 1;
        }
    }

    /// Handles the notes delivered before this block, in order.
    fn arrive(&mut self) {
        for i in 0..self.arrivals_len {
            match self.arrivals[i] {
                Arrival::On { key, velocity } => self.start_note(key, velocity),
                Arrival::Off { key } => self.stop_note(key),
            }
        }
        self.arrivals_len = 0;
    }

    fn start_note(&mut self, key: u8, velocity: u8) {
        // The phrase advances when the note arrives, so the step is fixed even if the
        // note waits for its Lead time.
        let (step, step_index) = self.take_step();
        let onset = step
            .and_then(|s| s.onset)
            .map_or(0.0, |p| p.onset_seconds());
        let delay = (self.lead_seconds - onset).max(0.0);
        let on = EventKind::On {
            key,
            velocity,
            step,
            step_index,
        };
        self.schedule(delay, on);
    }

    fn stop_note(&mut self, key: u8) {
        // Never let an off overtake its own on: if Lead was lowered since the note
        // arrived, its on may still be waiting.
        let lead = (self.lead_seconds * self.sample_rate).round() as i64;
        let pending_on = self
            .queue
            .iter()
            .flatten()
            .filter(|e| matches!(e.kind, EventKind::On { key: k, .. } if k == key))
            .map(|e| e.due)
            .max()
            .unwrap_or(0);
        self.schedule_in(lead.max(pending_on), EventKind::Off { key });
    }
}

impl NyanVocalist {
    fn read_params(&mut self, host: &Host) {
        self.settings = read_settings(host, self.sample_rate);
        // Tenseness and Breath glide (see `control`); the voices see the glided values.
        self.rd_smooth.1 = self.settings.source.rd.ln();
        self.breath_smooth.1 = self.settings.source.breath;
        self.settings.source.rd = self.rd_smooth.0.exp();
        self.settings.source.breath = self.breath_smooth.0;
        let mode = read_mode(host);
        if mode == Mode::Poly && self.mode != Mode::Poly {
            self.held_len = 0; // the mono note stack means nothing in Poly
        }
        self.mode = mode;
        self.phrase_mode = read_phrase_mode(host);
        self.lead_seconds = host.param(params::LEAD) / 1000.0;
        self.level.set_target(db_to_gain(host.param(params::LEVEL)));
        self.drive.set_target(host.param(params::DRIVE));
        if core::mem::take(&mut self.settle) {
            self.settle_glides();
        }
        let envelope = ENVELOPE.read(host, self.sample_rate);
        if envelope != self.adsr_settings {
            self.adsr_settings = envelope;
            self.adsr.set(envelope, self.sample_rate);
        }

        // A new Step value (◀/▶ in the UI, or automation). In Step mode it changes the
        // step being sung right away; in Auto it moves the next note's step.
        let step = host.param(params::STEP).round() as i32;
        if step != self.step_param {
            self.step_param = step;
            if self.phrase_mode == PhraseMode::Step
                && let Some(s) = self.phrase.step(step.max(0) as usize)
            {
                self.sounding_step = (step.max(0) as usize % self.phrase.len()) as i32;
                for voice in self.voices.iter_mut().filter(|v| v.is_gated()) {
                    voice.change_step(s);
                }
            }
        }
    }

    /// Lands every glide on its target, where a fresh instance starts. (A one-pole in
    /// f32 can stall short of its target, so this matters even long after the knobs
    /// stopped.)
    fn settle_glides(&mut self) {
        self.level.settle();
        self.drive.settle();
        let pre = drive_gain(self.drive.value());
        self.drive_gain = (pre, 0.0);
        self.makeup = (1.0 / pre.sqrt(), 0.0);
        self.rd_smooth.0 = self.rd_smooth.1;
        self.breath_smooth.0 = self.breath_smooth.1;
        self.settings.source.rd = self.rd_smooth.0.exp();
        self.settings.source.breath = self.breath_smooth.0;
    }

    /// The step the next note will sing, or −1 if the phrase is off.
    fn next_step(&self) -> i32 {
        if self.phrase.is_empty() {
            return -1;
        }
        let base = self.step_param.max(0) as usize;
        match self.phrase_mode {
            PhraseMode::Off => -1,
            PhraseMode::Step => (base % self.phrase.len()) as i32,
            PhraseMode::Auto => ((base + self.auto_notes) % self.phrase.len()) as i32,
        }
    }

    /// The phrase step for a new note, and its index (−1 for none).
    fn take_step(&mut self) -> (Option<Step>, i32) {
        let i = self.next_step();
        if i < 0 {
            return (None, -1);
        }
        if self.phrase_mode == PhraseMode::Auto {
            // Wrapping at a multiple of every possible length keeps the sequence intact.
            self.auto_notes = (self.auto_notes + 1) % (MAX_STEPS * 27_720);
        }
        (self.phrase.step(i as usize), i)
    }

    fn schedule(&mut self, delay_seconds: f32, kind: EventKind) {
        self.schedule_in((delay_seconds * self.sample_rate).round() as i64, kind);
    }

    fn schedule_in(&mut self, due: i64, kind: EventKind) {
        if due <= 0 {
            self.fire(kind);
            return;
        }
        if let Some(slot) = self.queue.iter_mut().find(|e| e.is_none()) {
            *slot = Some(Event { due, kind });
        } else {
            // Queue full (64 notes within one Lead time): play it now rather than drop it.
            self.fire(kind);
        }
    }

    /// Control-rate work: due events, then every voice's articulation.
    fn control(&mut self) {
        let glide = voice::approach(CONTROL_BLOCK as f32 / self.sample_rate, PARAM_GLIDE_SECONDS);
        self.rd_smooth.0 += (self.rd_smooth.1 - self.rd_smooth.0) * glide;
        self.breath_smooth.0 += (self.breath_smooth.1 - self.breath_smooth.0) * glide;
        // Land exactly: a one-pole only approaches, and at Breath 0 the remainder would
        // shrink into denormals and keep every voice drawing breath noise.
        if (self.breath_smooth.1 - self.breath_smooth.0).abs() < 1e-6 {
            self.breath_smooth.0 = self.breath_smooth.1;
        }
        self.settings.source.rd = self.rd_smooth.0.exp();
        self.settings.source.breath = self.breath_smooth.0;

        // Fire events in order of their due time.
        loop {
            let next = self
                .queue
                .iter()
                .enumerate()
                .filter_map(|(i, e)| e.map(|e| (i, e)))
                .filter(|(_, e)| e.due <= 0)
                .min_by_key(|(_, e)| e.due);
            let Some((i, event)) = next else { break };
            self.queue[i] = None;
            self.fire(event.kind);
        }
        for event in self.queue.iter_mut().flatten() {
            event.due -= CONTROL_BLOCK as i64;
        }

        for voice in self.voices.iter_mut().filter(|v| v.is_active()) {
            voice.control(
                &self.targets,
                &self.tables,
                &self.settings,
                self.sample_rate,
            );
        }

        let pre = drive_gain(self.drive.tick());
        let n = CONTROL_BLOCK as f32;
        self.drive_gain.1 = (pre - self.drive_gain.0) / n;
        self.makeup.1 = (1.0 / pre.sqrt() - self.makeup.0) / n;
    }

    fn fire(&mut self, kind: EventKind) {
        match kind {
            EventKind::On {
                key,
                velocity,
                step,
                step_index,
            } => {
                if step_index >= 0 {
                    self.sounding_step = step_index;
                }
                let onset = step
                    .and_then(|s| s.onset)
                    .map_or(0.0, |p| p.onset_seconds());
                self.note_counter += 1;
                match self.mode {
                    Mode::Poly => {
                        let i = self.pick_voice(key);
                        let v = &mut self.voices[i];
                        v.start(key, velocity, step, onset, false, true);
                        v.started = self.note_counter;
                    }
                    Mode::Legato | Mode::Retrigger => {
                        self.push_held(key);
                        let retrigger = self.mode == Mode::Retrigger;
                        let v = &mut self.voices[0];
                        // Legato glides only while a note is held; Retrigger glides from
                        // wherever the voice still is, and re-attacks.
                        let glide = if retrigger {
                            v.is_active()
                        } else {
                            v.is_gated()
                        };
                        v.start(
                            key,
                            velocity,
                            step,
                            onset,
                            glide,
                            retrigger || !v.is_gated(),
                        );
                        v.started = self.note_counter;
                    }
                }
            }
            EventKind::Off { key } => match self.mode {
                Mode::Poly => {
                    for v in self
                        .voices
                        .iter_mut()
                        .filter(|v| v.key == key && v.is_gated())
                    {
                        v.release();
                    }
                }
                Mode::Legato | Mode::Retrigger => {
                    self.remove_held(key);
                    // Notes started in Poly before the mode changed still end normally.
                    for v in self.voices[1..]
                        .iter_mut()
                        .filter(|v| v.key == key && v.is_gated())
                    {
                        v.release();
                    }
                    let v = &mut self.voices[0];
                    if v.key != key || !v.is_gated() {
                        return;
                    }
                    if self.held_len > 0 {
                        // Back to the most recent note still held, legato, same sound.
                        let previous = self.held[self.held_len - 1];
                        v.glide_to(previous);
                    } else {
                        v.release();
                    }
                }
            },
        }
    }

    fn push_held(&mut self, key: u8) {
        self.remove_held(key);
        if self.held_len == HELD {
            self.held.copy_within(1.., 0);
            self.held_len -= 1;
        }
        self.held[self.held_len] = key;
        self.held_len += 1;
    }

    fn remove_held(&mut self, key: u8) {
        if let Some(i) = self.held[..self.held_len].iter().position(|&k| k == key) {
            self.held.copy_within(i + 1..self.held_len, i);
            self.held_len -= 1;
        }
    }

    /// Poly: the voice already on this key, else a silent one, else the oldest.
    fn pick_voice(&self, key: u8) -> usize {
        let position = |p: &dyn Fn(&Voice) -> bool| self.voices.iter().position(p);
        position(&|v| v.is_active() && v.key == key)
            .or_else(|| position(&|v| !v.is_active()))
            .unwrap_or_else(|| {
                (0..VOICES)
                    .min_by_key(|&i| self.voices[i].started)
                    .unwrap_or(0)
            })
    }

    fn update_telemetry(&mut self, out: &[f32]) {
        let rms = (out.iter().map(|s| s * s).sum::<f32>() / out.len().max(1) as f32).sqrt();
        // Hold peaks briefly so the UI (about 30 updates a second) sees them.
        let decay = (-(out.len() as f32) / (0.15 * self.sample_rate)).exp();
        self.meter = rms.max(self.meter * decay);
        if self.meter < 1e-6 {
            self.meter = 0.0; // so the buffer, and with it the UI, comes to rest
        }

        let lead = self
            .voices
            .iter()
            .filter(|v| v.is_active())
            .max_by_key(|v| v.started);
        let sounding = lead.is_some();
        if sounding {
            // Seconds of sound, not blocks: the stars then move at the same speed
            // whatever block size the host uses.
            self.sounding_seconds =
                (self.sounding_seconds + out.len() as f32 / self.sample_rate) % 1000.0;
        }
        let next_step = self.next_step();
        let t = self.telemetry.as_mut_slice();
        t[0] = self.meter;
        if let Some(v) = lead {
            let view = v.view();
            t[1] = view.f0;
            t[2..6].copy_from_slice(&view.formants);
            t[6..10].copy_from_slice(&view.bandwidths);
            t[10..13].copy_from_slice(&view.mouth);
            t[13] = view.nasality;
            t[14] = view.frication;
            t[15] = view.phoneme;
        } else {
            // Mouth at rest when nothing sounds.
            t[10..13].copy_from_slice(&[0.0, 0.1, 1.0]);
            t[15] = self.settings.phoneme as u8 as f32;
        }
        t[16] = self.sounding_step as f32;
        t[17] = if sounding { 1.0 } else { 0.0 };
        t[18] = self.sounding_seconds;
        t[19] = self.phrase.len() as f32;
        t[20] = next_step as f32;
    }

    // ---- Access for tests ----

    #[doc(hidden)]
    pub fn voice(&self, i: usize) -> &Voice {
        &self.voices[i]
    }

    #[doc(hidden)]
    pub fn telemetry(&self) -> &[f32] {
        self.telemetry.as_slice()
    }

    #[doc(hidden)]
    pub fn wave(&self) -> &[f32] {
        self.scope.trace()
    }
}

/// Gain into the soft clip for a Drive value 0..1: 0 to +18 dB.
fn drive_gain(drive: f32) -> f32 {
    db_to_gain(18.0 * drive.clamp(0.0, 1.0))
}

fn read_settings(host: &Host, sample_rate: f32) -> VoiceSettings {
    let morph = host.param(params::MORPH) / 1000.0;
    let glide = host.param(params::GLIDE) / 1000.0;
    VoiceSettings {
        source: SourceSettings {
            rd: host.param(params::TENSENESS),
            jitter: host.param(params::JITTER) / 100.0,
            shimmer: host.param(params::SHIMMER) / 100.0,
            breath: host.param(params::BREATH),
            vibrato_rate: host.param(params::VIBRATO_RATE),
            vibrato_cents: host.param(params::VIBRATO_DEPTH),
        },
        morph,
        glide,
        rates: Rates::new(morph, glide, sample_rate),
        tract: host.param(params::TRACT).clamp(0.5, 2.0),
        phoneme: Phoneme::from_param(host.param(params::PHONEME)),
    }
}

fn read_mode(host: &Host) -> Mode {
    match host.param(params::MODE).round() as i32 {
        1 => Mode::Retrigger,
        2 => Mode::Poly,
        _ => Mode::Legato,
    }
}

fn read_phrase_mode(host: &Host) -> PhraseMode {
    match host.param(params::PHRASE).round() as i32 {
        1 => PhraseMode::Step,
        2 => PhraseMode::Auto,
        _ => PhraseMode::Off,
    }
}

nxs::export_instrument!(NyanVocalist);
