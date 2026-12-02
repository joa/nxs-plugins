//! Sedere di Gatto: a 6-voice polysynth for Italo-disco stabs and stadium-size pads.
//!
//! ```text
//!               ┌──────────────── at 2× the host rate ────────────────┐
//!  notes ─► 6 voices (a unison stack of 1..16 PolyBLEP saws / pulses, sub,
//!           4-pole ladder, amp and filter ADSRs) ─► sum ─► Crema ─► halfband ──────┐
//!               └─────────────────────────────────────────────────────┘          │
//!                                                                                 ▼
//!                                       Juno-style BBD chorus ─► Volume ─► out, meters
//! ```
//!
//! Why 2×: PolyBLEP's leftover aliasing falls with the oscillator's distance from the
//! sample rate. A one-off prototype (not kept) measured a C6 supersaw at 48 kHz with
//! products at −78 dBFS under 10 kHz, over budget. At 96 kHz, decimated by a 100 dB
//! halfband, the budget test measures −100.9 dBFS (tests/budgets.rs). The ladder and Crema get the same headroom for free.
//!
//! Work happens in control chunks of [`CONTROL`] host samples: params, the LFO,
//! envelopes' filter targets and the meters update once per chunk. The chunk counter
//! runs across `process` calls, so a host that asks for one sample at a time costs the
//! same as one that asks for 4096.
//!
//! Modules:
//! - [`supersaw`]: Szabo's measured curves.
//! - [`voice`]: one voice.
//! - [`chorus`]: the BBD chorus.

/// The chorus, shared with Nine Lives (it lives in `nxs-dsp`).
pub use nxs_dsp::chorus;
pub mod supersaw;
pub mod voice;

use chorus::{Chorus, Mode as ChorusMode};
use nxs::{
    Audio, EnvelopeParams, EnvelopeView, Host, Instrument, LfoParams, LfoSettings, LfoView, Plugin,
    SharedBuffer, Transport,
};
use nxs_dsp::halfband::Decimator;
use nxs_dsp::lfo::Lfo;
use nxs_dsp::svf::{Svf, SvfCoefficients};
use nxs_dsp::{Adsr, AdsrSettings, Noise, Smoothed, TanhAdaa, db_to_gain};
use voice::{LfoDrive, OscMode, Settings, Voice};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const VOLUME: u32 = 0;
    /// Remembers the last preset picked in the UI. The DSP never reads it.
    pub const PRESET: u32 = 1;
    pub const OSC_MODE: u32 = 2;
    pub const PULSE_WIDTH: u32 = 3;
    pub const PWM: u32 = 4;
    pub const SUB: u32 = 5;
    pub const DETUNE: u32 = 6;
    pub const MIX: u32 = 7;
    pub const SPREAD: u32 = 8;
    pub const CUTOFF: u32 = 9;
    pub const RESONANCE: u32 = 10;
    /// How far the filter envelope sweeps the cutoff, −7..+7 octaves.
    pub const ENV_RANGE: u32 = 11;
    pub const KEY_TRACK: u32 = 12;
    pub const VELOCITY: u32 = 13;
    pub const VIBRATO: u32 = 15;
    pub const LFO_FILTER: u32 = 16;
    pub const TAIL_WIGGLE: u32 = 17;
    pub const CHORUS: u32 = 18;
    pub const CREMA: u32 = 19;
    /// The amp envelope (a shared ADSR block, with Loop) takes ids 20..=28.
    pub const ENVELOPE: u32 = 20;
    /// The filter envelope, a second shared ADSR block with Loop: ids 29..=37.
    pub const FILTER_ENVELOPE: u32 = 29;
    /// Oscillators per voice, 1..16.
    pub const UNISON: u32 = 38;
    /// The LFO (the shared LFO block: Rate, Sync, Rate (sync), Retrigger, Shape,
    /// Delay, Fade In, Phase, Smooth, Polarity): 39..=48.
    pub const LFO: u32 = 39;
}

const ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::ENVELOPE).looping();
const FILTER_ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::FILTER_ENVELOPE).looping();
const LFO: LfoParams = LfoParams::at(params::LFO);
/// Slots in the "modulation" buffer: (param id, value now) for Cutoff and Pulse Width.
const MODULATED: [u32; 2] = [params::CUTOFF, params::PULSE_WIDTH];
pub const VOICES: usize = 6;
/// Host samples per control chunk.
pub const CONTROL: usize = 16;
/// Knob changes glide over about this long (63 %).
const PARAM_SECONDS: f32 = 0.015;
/// The seed of the generator that picks each note's oscillator start phases.
const NOISE_SEED: u32 = 0x5EDE_6A77;

/// Floats in the telemetry buffer:
///
/// | index | meaning                                          |
/// |-------|--------------------------------------------------|
/// | 0     | voices sounding (0..6)                           |
/// | 1, 2  | peak left, right (held, decaying), linear        |
/// | 3     | output RMS (mono sum, ~100 ms), linear           |
/// | 4     | stereo correlation, −1..1 (0 in silence)         |
/// | 5     | LFO output now (newest voice), frozen in silence |
/// | 6     | 1 while any voice sounds, else 0                 |
/// | 7     | Tail Wiggle, 0..1                                |
/// | 8     | seconds rendered while sounding (moves ripples)  |
pub const TELEMETRY_LEN: usize = 9;
/// Octave bands of the spectrum buffer, Hz.
pub const BANDS: [f32; 8] = [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

/// One-pole glide at control rate.
#[derive(Clone, Copy, Debug)]
struct Glide {
    value: f32,
    target: f32,
    coefficient: f32,
}

impl Glide {
    fn new(value: f32, control_rate: f32) -> Self {
        Self {
            value,
            target: value,
            coefficient: 1.0 - (-1.0 / (PARAM_SECONDS * control_rate)).exp(),
        }
    }

    /// One control step towards the target.
    fn tick(&mut self) -> f32 {
        let target = self.target;
        self.value += (target - self.value) * self.coefficient;
        if (target - self.value).abs() < 1e-6 * target.abs().max(1e-3) {
            self.value = target;
        }
        self.value
    }

    /// Jumps to the target, where a fresh instance starts.
    fn settle(&mut self) {
        self.value = self.target;
    }
}

/// Smoothed knob values (the ones that would step audibly).
struct Glides {
    cutoff_log: Glide,
    feedback: Glide,
    detune: Glide,
    mix: Glide,
    spread: Glide,
    sub: Glide,
    width: Glide,
}

impl Glides {
    fn settle(&mut self) {
        for g in [
            &mut self.cutoff_log,
            &mut self.feedback,
            &mut self.detune,
            &mut self.mix,
            &mut self.spread,
            &mut self.sub,
            &mut self.width,
        ] {
            g.settle();
        }
    }
}

/// Where a synced LFO is `offset` samples into the host block, or `None` when it runs
/// free. The transport gives the position at the block's start only; without the
/// offset, every control chunk of a block would read the same phase and the LFO would
/// stand still for the block and jump at the next (85 ms steps at block 4096).
fn song_phase_at(lfo: &LfoSettings, transport: &Transport, offset: usize) -> Option<f32> {
    let period = lfo.period_quarters?;
    let position =
        transport.position_quarters? + offset as f64 / transport.samples_per_quarter.max(1.0);
    Some((position / period).rem_euclid(1.0) as f32)
}

pub struct SedereDiGatto {
    rate: f32,
    voice_rate: f32,
    adsr: Adsr,
    /// The filter envelope's curve, at the control rate (one step per chunk).
    filter_adsr: Adsr,
    /// What the amp and filter curves were last set up from.
    envelope_settings: [AdsrSettings; 2],
    voices: [Voice; VOICES],
    /// Stolen voices, fading out over 5 ms while the new notes play.
    ghosts: [Voice; VOICES],
    noise: Noise,
    notes: u64,
    settings: Settings,
    glides: Glides,
    /// The unison layout, and the (Unison, Supersaw spacing, Mix) it was built for.
    stack: supersaw::Stack,
    stack_key: (usize, bool, u64),
    /// Oscillators per voice, as the Unison knob says.
    unison: usize,
    /// Host samples left in the current control chunk.
    control_left: usize,
    /// The LFO all voices share while it runs free (with Retrigger, each voice has its
    /// own), and what it drives.
    lfo: Lfo,
    lfo_drive: LfoDrive,

    voice_left: [f32; 2 * CONTROL],
    voice_right: [f32; 2 * CONTROL],
    crema: [TanhAdaa; 2],
    /// Crema's drive (as a gain into tanh) and how much of the saturated signal is used.
    crema_drive: Smoothed,
    crema_wet: Smoothed,
    decimators: [Decimator; 2],
    chorus: Chorus,
    chorus_mode: ChorusMode,
    volume: Smoothed,

    telemetry: SharedBuffer,
    spectrum: SharedBuffer,
    /// What the UI shows live: where each voice is on both envelopes, its LFO phase,
    /// and the cutoff and pulse width it plays now.
    envelope_views: [EnvelopeView; 2],
    lfo_view: LfoView,
    modulation: SharedBuffer,
    bands: [Svf; 8],
    band_coefficients: [SvfCoefficients; 8],
    band_power: [f32; 8],
    peaks: [f32; 2],
    rms_power: f32,
    sums: [f32; 3],
    sounding_seconds: f32,
    shown_lfo: f32,
}

fn crema_settings(amount: f32) -> (f32, f32) {
    // Up to +24 dB into tanh; fully wet from 25 % on, so the first quarter of the
    // knob blends the warmth in instead of switching it on.
    let amount = amount.clamp(0.0, 1.0);
    (db_to_gain(24.0 * amount).max(1.0), (4.0 * amount).min(1.0))
}

impl SedereDiGatto {
    fn read_settings(&mut self, host: &Host) {
        let p = |id| host.param(id);
        let g = &mut self.glides;

        // The LFO's depths. Tail Wiggle scales all three (see docs/report.md).
        let wiggle = p(params::TAIL_WIGGLE).clamp(0.0, 1.0);
        self.lfo_drive.pwm = p(params::PWM).clamp(0.0, 1.0) * wiggle;
        self.lfo_drive.vibrato = p(params::VIBRATO).clamp(0.0, 50.0) / 1200.0 * wiggle;
        self.lfo_drive.cutoff = p(params::LFO_FILTER).clamp(0.0, 1.0) * voice::LFO_OCTAVES * wiggle;
        g.width.target = 0.01 * p(params::PULSE_WIDTH).clamp(50.0, 97.0);
        g.mix.target = p(params::MIX).clamp(0.0, 1.0);
        g.detune.target = p(params::DETUNE).clamp(0.0, 1.0);
        g.sub.target = p(params::SUB).clamp(0.0, 1.0);
        g.spread.target = p(params::SPREAD).clamp(0.0, 1.0);
        g.cutoff_log.target = p(params::CUTOFF).clamp(20.0, 20000.0).ln();
        g.feedback.target = p(params::RESONANCE).clamp(0.0, 1.0) * nxs_dsp::ladder::MAX_FEEDBACK;

        let s = &mut self.settings;
        s.sample_rate = self.voice_rate;
        s.chunk = 2 * CONTROL;
        s.vca_slew = 1.0 - (-1.0 / (voice::VCA_SLEW_SECONDS * self.voice_rate)).exp();
        s.mode = OscMode::from_param(p(params::OSC_MODE));
        s.env_range = p(params::ENV_RANGE).clamp(-7.0, 7.0);
        s.key_track = p(params::KEY_TRACK).clamp(0.0, 1.0);
        s.velocity = p(params::VELOCITY).clamp(0.0, 1.0);
        s.lfo = self.lfo_drive;
        self.unison = p(params::UNISON)
            .round()
            .clamp(1.0, supersaw::MAX_UNISON as f32) as usize;
        self.glide_settings();

        // Each curve costs a few powf to set up, so only when its settings change.
        let amp = ENVELOPE.read(host, self.rate);
        if amp != self.envelope_settings[0] {
            self.envelope_settings[0] = amp;
            self.adsr.set(amp, self.voice_rate);
        }
        let filter = FILTER_ENVELOPE.read(host, self.rate);
        if filter != self.envelope_settings[1] {
            self.envelope_settings[1] = filter;
            self.filter_adsr.set(filter, self.control_rate());
        }
        self.settings.filter_adsr = self.filter_adsr;
        let (drive, wet) = crema_settings(p(params::CREMA));
        self.crema_drive.set_target(drive);
        self.crema_wet.set_target(wet);
        let mode = ChorusMode::from_param(p(params::CHORUS));
        if mode != self.chorus_mode {
            self.chorus_mode = mode;
            self.chorus.set_mode(mode);
        }
        self.volume.set_target(db_to_gain(p(params::VOLUME)));
    }

    /// One control step of the gliding knobs, into the settings.
    fn glide_settings(&mut self) {
        let g = &mut self.glides;
        let s = &mut self.settings;
        s.pulse_width = g.width.tick();
        let mix = g.mix.tick() as f64;
        // The layout only changes with these three; Mix glides, so it is rebuilt while
        // that settles and then left alone.
        let key = (self.unison, s.mode == OscMode::Supersaw, mix.to_bits());
        if key != self.stack_key {
            self.stack_key = key;
            self.stack = supersaw::Stack::new(self.unison, key.1, mix);
        }
        s.stack = self.stack;
        s.detune_knob = g.detune.tick();
        s.detune = supersaw::detune(s.detune_knob as f64) as f32;
        s.sub = g.sub.tick();
        s.spread = g.spread.tick();
        s.cutoff = g.cutoff_log.tick().exp();
        s.feedback = g.feedback.tick();
    }

    /// Once per control chunk, `offset` samples into the host block: params, LFO,
    /// meters.
    fn control(&mut self, host: &Host, offset: usize) {
        let chunk_seconds = CONTROL as f32 / self.rate;
        // The shared LFO: locked to the song while synced and playing, else free.
        let lfo = LFO.read(host);
        match song_phase_at(&lfo, &host.transport(), offset) {
            Some(phase) if !lfo.retrigger => self.lfo.set_phase(phase),
            _ => self.lfo.advance(lfo.hz, chunk_seconds),
        }
        let d = &mut self.lfo_drive;
        d.hz = lfo.hz;
        d.chunk_seconds = chunk_seconds;
        d.retrigger = lfo.retrigger;
        d.phase = self.lfo.phase();
        d.shared = self.lfo.value(lfo.shape, lfo.phase_offset);
        d.shape = lfo.shape;
        d.offset = lfo.phase_offset;
        d.unipolar = lfo.unipolar;
        d.smoothing = lfo.smoothing(chunk_seconds);
        d.delay = lfo.delay;
        d.fade = lfo.fade;
        self.read_settings(host);
        let settings = self.settings;
        for v in self.voices.iter_mut().chain(self.ghosts.iter_mut()) {
            if v.is_active() {
                v.prepare(&settings);
            }
        }
        self.update_meters(chunk_seconds, host);
        self.chorus.flush();
        for band in self.bands.iter_mut() {
            band.flush();
        }
    }

    fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.is_active()).count()
    }

    fn update_meters(&mut self, seconds: f32, host: &Host) {
        let sounding = self.sounding();
        let any = sounding > 0 || self.ghosts.iter().any(|g| g.is_active());
        // The newest sounding voice stands for "the sound" on the knobs and the tail.
        let newest = (0..VOICES)
            .filter(|&i| self.voices[i].is_active())
            .max_by_key(|&i| self.voices[i].started);
        if any {
            self.sounding_seconds += seconds;
            self.shown_lfo = match newest {
                Some(i) => self.voices[i].lfo_now,
                None => self.shown_lfo,
            };
        }
        self.show_voices(newest);
        // Everything decays towards exact zero, so the buffers stop changing in silence
        // and the UI stops redrawing.
        // Meter values snap to zero under −80 dBFS (amplitude 1e-4, power 1e-8), far
        // below what the UI shows.
        let snap = |x: f32| if x < 1e-4 { 0.0 } else { x };
        let snap_power = |x: f32| if x < 1e-8 { 0.0 } else { x };
        let correlation = {
            let [lr, ll, rr] = self.sums;
            if ll * rr > 1e-14 {
                (lr / (ll * rr).sqrt()).clamp(-1.0, 1.0)
            } else {
                0.0
            }
        };
        let t = self.telemetry.as_mut_slice();
        t[0] = sounding as f32;
        t[1] = snap(self.peaks[0]);
        t[2] = snap(self.peaks[1]);
        t[3] = snap_power(self.rms_power).sqrt();
        t[4] = correlation;
        t[5] = self.shown_lfo;
        t[6] = if any { 1.0 } else { 0.0 };
        t[7] = host.param(params::TAIL_WIGGLE).clamp(0.0, 1.0);
        t[8] = self.sounding_seconds;
        for (shown, power) in self
            .spectrum
            .as_mut_slice()
            .iter_mut()
            .zip(&self.band_power)
        {
            *shown = snap_power(*power).sqrt();
        }
        // Peaks fall 20 dB per second.
        let fall = 0.1_f32.powf(seconds);
        for peak in self.peaks.iter_mut() {
            *peak = snap(*peak * fall);
        }
    }

    /// The live views: both envelopes and the LFO for every voice, and the knobs'
    /// modulated values for the newest one.
    fn show_voices(&mut self, newest: Option<usize>) {
        for (slot, v) in self.voices.iter().enumerate() {
            let (amp, filter) = v.envelopes();
            self.envelope_views[0].show(slot, amp, &self.adsr);
            self.envelope_views[1].show(slot, filter, &self.filter_adsr);
            // Every sounding voice: where it is in the cycle and what it puts out (a
            // shared LFO has one phase, but each voice its own delay and fade-in).
            let now = v
                .is_active()
                .then(|| (v.lfo_phase(&self.settings), v.lfo_now));
            self.lfo_view.show(slot, now);
        }
        let m = self.modulation.as_mut_slice();
        match newest.map(|i| &self.voices[i]) {
            Some(v) => {
                m[0] = MODULATED[0] as f32;
                m[1] = v.cutoff_now;
                m[2] = MODULATED[1] as f32;
                m[3] = 100.0 * v.pulse_width_now;
            }
            None => m.copy_from_slice(&[-1.0, 0.0, -1.0, 0.0]),
        }
    }

    /// Meters for one output sample.
    #[inline]
    fn meter(&mut self, l: f32, r: f32) {
        self.peaks[0] = self.peaks[0].max(l.abs());
        self.peaks[1] = self.peaks[1].max(r.abs());
        // One-pole averages: ~100 ms for levels, ~300 ms for the correlation.
        let a = 1.0 / (0.1 * self.rate);
        let b = 1.0 / (0.3 * self.rate);
        let mono = 0.5 * (l + r);
        self.rms_power += (mono * mono - self.rms_power) * a;
        self.sums[0] += (l * r - self.sums[0]) * b;
        self.sums[1] += (l * l - self.sums[1]) * b;
        self.sums[2] += (r * r - self.sums[2]) * b;
        for i in 0..8 {
            let y = self.bands[i].band(mono, self.band_coefficients[i]);
            self.band_power[i] += (y * y - self.band_power[i]) * a;
        }
    }

    fn snap_meters(&mut self) {
        for x in self
            .sums
            .iter_mut()
            .chain(self.band_power.iter_mut())
            .chain(core::iter::once(&mut self.rms_power))
        {
            if x.abs() < 1e-14 {
                *x = 0.0;
            }
        }
    }

    /// Picks the voice for a new note: a silent one, else the oldest released one,
    /// else the oldest held one.
    fn allocate(&self) -> usize {
        if let Some(i) = self.voices.iter().position(|v| !v.is_active()) {
            return i;
        }
        let oldest = |gated: bool| {
            (0..VOICES)
                .filter(|&i| self.voices[i].is_gated() == gated)
                .min_by_key(|&i| self.voices[i].started)
        };
        oldest(false).or_else(|| oldest(true)).unwrap_or(0)
    }

    /// Moves a sounding voice into a ghost slot, where it fades out in 5 ms.
    fn ghost(&mut self, index: usize) {
        let slot = (0..VOICES)
            .find(|&i| !self.ghosts[i].is_active())
            .unwrap_or_else(|| {
                (0..VOICES)
                    .min_by(|&a, &b| self.ghosts[a].level().total_cmp(&self.ghosts[b].level()))
                    .unwrap_or(0)
            });
        self.ghosts[slot] = self.voices[index];
        self.ghosts[slot].fade_out(self.voice_rate);
    }

    /// Control chunks per second.
    fn control_rate(&self) -> f32 {
        self.rate / CONTROL as f32
    }

    /// Voices sounding right now (for tests and the UI).
    pub fn voices_sounding(&self) -> usize {
        self.sounding()
    }
}

impl Plugin for SedereDiGatto {
    const NUM_PARAMS: i32 = (params::LFO + nxs::lfo::COUNT) as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let voice_rate = 2.0 * sample_rate;
        let control_rate = sample_rate / CONTROL as f32;
        let p = |id| host.param(id);
        let (drive, wet) = crema_settings(p(params::CREMA));
        let chorus_mode = ChorusMode::from_param(p(params::CHORUS));
        let band_coefficients = BANDS.map(|hz| {
            SvfCoefficients::resonance(
                hz.min(0.4 * sample_rate),
                hz.min(0.4 * sample_rate) / core::f32::consts::SQRT_2,
                sample_rate,
            )
        });
        let mut plugin = Self {
            rate: sample_rate,
            voice_rate,
            adsr: Adsr::new(ENVELOPE.read(host, sample_rate), voice_rate),
            filter_adsr: Adsr::new(FILTER_ENVELOPE.read(host, sample_rate), control_rate),
            envelope_settings: [
                ENVELOPE.read(host, sample_rate),
                FILTER_ENVELOPE.read(host, sample_rate),
            ],
            voices: [Voice::new(); VOICES],
            ghosts: [Voice::new(); VOICES],
            noise: Noise::new(NOISE_SEED),
            notes: 0,
            stack: supersaw::Stack::new(1, true, 0.5),
            stack_key: (0, false, 0),
            unison: 1,
            settings: Settings {
                sample_rate: voice_rate,
                chunk: 2 * CONTROL,
                vca_slew: 0.0,
                mode: OscMode::Supersaw,
                pulse_width: 0.5,
                sub: 0.0,
                detune: 0.0,
                detune_knob: 0.0,
                stack: supersaw::Stack::new(1, true, 0.5),
                spread: 0.0,
                cutoff: 1000.0,
                feedback: 0.0,
                env_range: 0.0,
                filter_adsr: Adsr::new(FILTER_ENVELOPE.read(host, sample_rate), control_rate),
                key_track: 0.0,
                velocity: 0.0,
                lfo: LfoDrive::default(),
            },
            glides: Glides {
                cutoff_log: Glide::new(p(params::CUTOFF).clamp(20.0, 20000.0).ln(), control_rate),
                feedback: Glide::new(
                    p(params::RESONANCE).clamp(0.0, 1.0) * nxs_dsp::ladder::MAX_FEEDBACK,
                    control_rate,
                ),
                detune: Glide::new(p(params::DETUNE).clamp(0.0, 1.0), control_rate),
                mix: Glide::new(p(params::MIX).clamp(0.0, 1.0), control_rate),
                spread: Glide::new(p(params::SPREAD).clamp(0.0, 1.0), control_rate),
                sub: Glide::new(p(params::SUB).clamp(0.0, 1.0), control_rate),
                width: Glide::new(
                    0.01 * p(params::PULSE_WIDTH).clamp(50.0, 97.0),
                    control_rate,
                ),
            },
            control_left: 0,
            lfo: Lfo::default(),
            lfo_drive: LfoDrive::default(),
            voice_left: [0.0; 2 * CONTROL],
            voice_right: [0.0; 2 * CONTROL],
            crema: [TanhAdaa::default(); 2],
            crema_drive: Smoothed::new(drive, 0.02, voice_rate),
            crema_wet: Smoothed::new(wet, 0.02, voice_rate),
            decimators: [Decimator::new(), Decimator::new()],
            chorus: Chorus::new(sample_rate, chorus_mode),
            chorus_mode,
            volume: Smoothed::new(db_to_gain(p(params::VOLUME)), 0.02, sample_rate),
            telemetry: SharedBuffer::expose("telemetry", TELEMETRY_LEN).0,
            spectrum: SharedBuffer::expose("spectrum", BANDS.len()).0,
            envelope_views: [
                EnvelopeView::new(ENVELOPE, VOICES),
                EnvelopeView::new(FILTER_ENVELOPE, VOICES),
            ],
            lfo_view: LfoView::new(LFO, VOICES),
            modulation: SharedBuffer::expose("modulation", 2 * MODULATED.len()).0,
            bands: [Svf::default(); 8],
            band_coefficients,
            band_power: [0.0; 8],
            peaks: [0.0; 2],
            rms_power: 0.0,
            sums: [0.0; 3],
            sounding_seconds: 0.0,
            shown_lfo: 0.0,
        };
        plugin.read_settings(host);
        plugin
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.frames();
        let mut pos = 0;
        while pos < frames {
            if self.control_left == 0 {
                self.control(host, pos);
                self.control_left = CONTROL;
            }
            let n = self.control_left.min(frames - pos);
            let hi = 2 * n;

            // Voices, at twice the rate.
            let (left, right) = (&mut self.voice_left[..hi], &mut self.voice_right[..hi]);
            left.fill(0.0);
            right.fill(0.0);
            for v in self.voices.iter_mut().chain(self.ghosts.iter_mut()) {
                if v.is_active() {
                    v.render(&self.settings, &self.adsr, left, right);
                }
            }

            // Crema at twice the rate too, so its harmonics have room before the
            // decimator removes them. At zero it is an exact bypass: a nonlinearity
            // left in the path would intermodulate the detuned saws.
            for i in 0..hi {
                let drive = self.crema_drive.tick();
                let wet = self.crema_wet.tick();
                for (ch, buffer) in [&mut *left, &mut *right].into_iter().enumerate() {
                    let x = buffer[i];
                    if wet > 0.0 {
                        // tanh(x·drive)/√drive: small signals rise by √drive, peaks are held.
                        let y = self.crema[ch].tick(x * drive) / drive.sqrt();
                        buffer[i] = x + (y - x) * wet;
                    } else {
                        self.crema[ch].follow(x);
                    }
                }
            }

            for i in 0..n {
                let mut l =
                    self.decimators[0].process(self.voice_left[2 * i], self.voice_left[2 * i + 1]);
                let mut r = self.decimators[1]
                    .process(self.voice_right[2 * i], self.voice_right[2 * i + 1]);
                if !(self.chorus_mode == ChorusMode::Off && self.chorus.is_bypassed()) {
                    (l, r) = self.chorus.tick(l, r);
                }
                let volume = self.volume.tick();
                // A last guard: never pass on a non-finite or runaway sample.
                let guard = |x: f32| {
                    if x.is_finite() {
                        x.clamp(-4.0, 4.0)
                    } else {
                        0.0
                    }
                };
                let (l, r) = (guard(l * volume), guard(r * volume));
                audio.out_left[pos + i] = l;
                audio.out_right[pos + i] = r;
                self.meter(l, r);
            }
            self.snap_meters();
            self.control_left -= n;
            pos += n;
        }
    }

    fn reset(&mut self) {
        for v in self.voices.iter_mut().chain(self.ghosts.iter_mut()) {
            v.reset();
        }
        for ch in 0..2 {
            self.decimators[ch].reset();
            self.crema[ch].reset();
        }
        self.chorus.reset();
        for band in self.bands.iter_mut() {
            band.reset();
        }
        self.band_power = [0.0; 8];
        self.peaks = [0.0; 2];
        self.rms_power = 0.0;
        self.sums = [0.0; 3];
        self.sounding_seconds = 0.0;
        self.shown_lfo = 0.0;

        // Everything else a fresh instance starts with, so the next play sounds like
        // an offline render: the start phases and LFO seeds new notes draw, the shared
        // LFO, the control grid, and knobs at rest instead of mid-glide. A note can
        // come before the next block, so the settings it starts from are rebuilt here
        // too, from the params of the last block (reset() sees no host).
        self.noise = Noise::new(NOISE_SEED);
        self.notes = 0;
        self.lfo = Lfo::default();
        self.control_left = 0;
        self.lfo_drive = LfoDrive {
            vibrato: self.lfo_drive.vibrato,
            cutoff: self.lfo_drive.cutoff,
            pwm: self.lfo_drive.pwm,
            ..LfoDrive::default()
        };
        self.settings.lfo = self.lfo_drive;
        self.glides.settle();
        self.glide_settings();
        self.crema_drive.settle();
        self.crema_wet.settle();
        self.volume.settle();
    }
}

impl Instrument for SedereDiGatto {
    fn note_on(&mut self, key: u8, velocity: u8) {
        // A key that is still held or ringing gets a fresh voice too; the old sound
        // fades out instead of being cut.
        let index = self.allocate();
        if self.voices[index].is_active() {
            self.ghost(index);
        }
        self.notes += 1;
        let settings = self.settings;
        self.voices[index].start(key, velocity, self.notes, &mut self.noise, &settings);
    }

    fn note_off(&mut self, key: u8) {
        for v in self
            .voices
            .iter_mut()
            .filter(|v| v.key == key && v.is_gated())
        {
            v.release();
        }
    }
}

nxs::export_instrument!(SedereDiGatto);
