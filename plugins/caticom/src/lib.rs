//! Caticom (キャティコン): an 8-voice instrument for modern, dirty, wide chiptune, on a
//! register-level Ricoh 2A03.
//!
//! ```text
//!                 ┌──────────────── at 2× the host rate ────────────────┐
//!  notes ─► 8 consoles (driver ─► 2A03 ─► DAC ─► steps ─► [amp, SVF, pan])
//!           ─► sum ─► console filters ─► Growl Drive ─► halfband ──────────────────┐
//!                 └─────────────────────────────────────────────────────┘          ▼
//!                                      Crush ─► Downsample ─► Width ─► Volume ─► out
//! ```
//!
//! With every departure off (Mono, Fine Pitch, Continuous PW, Linear mixer, Smooth amp,
//! Filter, Drive, Crush, Downsample, Spread, Split and Width all at their off
//! settings), the output is the chip's for the register writes the driver makes,
//! through the console's output filters. DESIGN.md has the reasons for every stage.
//!
//! Work happens in control chunks of [`CONTROL`] host samples, as in Sedere di Gatto.
//!
//! Modules:
//! - [`console`]: one voice, a virtual console with its driver.
//! - [`macros`]: the four sequences.
//! - [`effects`]: what happens to the sum.

pub mod console;
pub mod effects;
pub mod macros;

use console::{ArpMode, Console, FilterMode, LfoDrive, Settings};
use effects::{ConsoleFilter, ConsoleOutput, Crush, Drive, Width};
use macros::{FACTORY, MacroSet, Sequence};
use nxs::{
    Audio, EnvelopeParams, EnvelopeView, Host, Instrument, LfoParams, LfoSettings, LfoView, Plugin,
    Scope, SharedBuffer, State, Transport,
};
use nxs_dsp::apu::{CPU_HZ, NTSC_FRAME_CYCLES, PAL_FRAME_HZ};
use nxs_dsp::blep::StepKernel;
use nxs_dsp::halfband::Decimator;
use nxs_dsp::lfo::Lfo;
use nxs_dsp::{Adsr, AdsrSettings, Smoothed, db_to_gain};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const VOLUME: u32 = 0;
    /// The factory preset: picks the built-in macros while the state holds none.
    pub const PRESET: u32 = 1;
    pub const VOICES: u32 = 2;
    pub const GLIDE: u32 = 3;
    pub const SLIDE_SPEED: u32 = 4;
    pub const TICK: u32 = 5;
    pub const TICKS_PER_BEAT: u32 = 6;
    pub const ARP_MODE: u32 = 7;
    pub const ARP_SPEED: u32 = 8;
    pub const VELOCITY: u32 = 9;

    pub const P1_LEVEL: u32 = 10;
    pub const P1_DUTY: u32 = 11;
    pub const P2_LEVEL: u32 = 12;
    pub const P2_DUTY: u32 = 13;
    pub const P2_DETUNE: u32 = 14;
    pub const P2_OCTAVE: u32 = 15;
    pub const TRIANGLE: u32 = 16;
    pub const TRI_OCTAVE: u32 = 17;
    pub const NOISE_LEVEL: u32 = 18;
    pub const NOISE_MODE: u32 = 19;
    pub const NOISE_PITCH: u32 = 20;
    pub const NOISE_KEY: u32 = 21;
    pub const SWEEP: u32 = 22;
    pub const SWEEP_PERIOD: u32 = 23;
    pub const SWEEP_SHIFT: u32 = 24;
    pub const SWEEP_DIR: u32 = 25;
    pub const MIXER: u32 = 26;
    pub const CONSOLE_FILTER: u32 = 27;
    pub const AMP_PATH: u32 = 28;
    pub const FINE_PITCH: u32 = 29;

    pub const PW_MODE: u32 = 30;
    pub const PULSE_WIDTH: u32 = 31;
    pub const DRIVE: u32 = 32;
    pub const DRIVE_BIAS: u32 = 33;
    pub const CRUSH: u32 = 34;
    pub const DOWNSAMPLE: u32 = 35;
    pub const VOICE_SPREAD: u32 = 36;
    pub const PULSE_SPLIT: u32 = 37;
    pub const WIDTH: u32 = 38;
    pub const MONO_BELOW: u32 = 39;

    pub const FILTER: u32 = 40;
    pub const CUTOFF: u32 = 41;
    pub const RESONANCE: u32 = 42;
    pub const ENV_RANGE: u32 = 43;
    pub const KEY_TRACK: u32 = 44;
    pub const LFO1_PITCH: u32 = 45;
    pub const LFO1_PW: u32 = 46;
    pub const LFO2_CUTOFF: u32 = 47;

    /// The amp envelope, a shared ADSR block with Loop: 48..=56.
    pub const ENVELOPE: u32 = 48;
    /// The filter envelope, the same: 57..=65.
    pub const FILTER_ENVELOPE: u32 = 57;
    /// LFO 1 (pitch, pulse width): 66..=75. LFO 2 (cutoff): 76..=85.
    pub const LFO1: u32 = 66;
    pub const LFO2: u32 = 76;
    /// Each macro's target mask (bit 0 Pulse 1, 1 Pulse 2, 2 Triangle, 3 Noise):
    /// Volume, Arpeggio, Pitch, Duty.
    pub const TARGETS: u32 = 86;
}

const ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::ENVELOPE).looping();
const FILTER_ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::FILTER_ENVELOPE).looping();
const LFOS: [LfoParams; 2] = [LfoParams::at(params::LFO1), LfoParams::at(params::LFO2)];

pub const VOICES: usize = 8;
/// Host samples per control chunk.
pub const CONTROL: usize = 16;
/// Samples the scope shows.
pub const SCOPE_LEN: usize = 512;
/// The chip's full scale is 0.63 (all four channels at 15); one pulse at 15 swings
/// 0.15. Kept at 1: eight drum notes struck in one block reach −0.4 dBFS (the chip's
/// output is unipolar, so every note-on is also a DC step through the console's
/// high-pass, about 2 dB over the steady level).
const OUTPUT_GAIN: f32 = 1.0;
/// Pans by voice slot, scaled by Voice Spread.
const PANS: [f32; VOICES] = [-0.25, 0.25, -0.75, 0.75, -0.5, 0.5, -1.0, 1.0];
/// Ticks per beat for the Sync tick, as the choices in `plugin.json`.
const TICKS_PER_BEAT: [f64; 8] = [4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0];
/// Bytes read per macro from the state (64 values of up to 4 characters, markers).
const STATE_BYTES: usize = 512;
/// Seeds of the two shared LFOs' sample & hold sequences.
const LFO_SEEDS: [u32; 2] = [0x0CA7, 0x1CA7];

/// Floats in the `chip` buffer: the newest voice's four levels (0..15), and 1 while it
/// sounds.
pub const CHIP_LEN: usize = 5;

/// A one-pole glide at control rate, for knobs that would step audibly.
#[derive(Clone, Copy, Debug)]
struct Glide {
    value: f32,
    target: f32,
    coefficient: f32,
}

impl Glide {
    /// Reaches 63 % of a change in 15 ms.
    fn new(value: f32, control_rate: f32) -> Self {
        Self {
            value,
            target: value,
            coefficient: 1.0 - (-1.0 / (0.015 * control_rate)).exp(),
        }
    }

    /// One control step towards the target.
    fn tick(&mut self) -> f32 {
        let target = self.target;
        self.value += (target - self.value) * self.coefficient;
        if (target - self.value).abs() < 1e-6 {
            self.value = target;
        }
        self.value
    }

    /// Jumps to the target, where a fresh instance starts.
    fn settle(&mut self) {
        self.value = self.target;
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

pub struct Caticom {
    rate: f32,
    /// Cutoff (as ln Hz), damping and Voice Spread glide instead of stepping.
    glides: [Glide; 3],
    voice_rate: f32,
    kernel: StepKernel,
    consoles: [Console; VOICES],
    adsr: Adsr,
    filter_adsr: Adsr,
    envelope_settings: [AdsrSettings; 2],
    notes: u64,
    /// Keys held, oldest first.
    held: [u8; 16],
    held_len: usize,
    /// The same, sorted, for the chord arp.
    chord: [u8; 16],
    settings: Settings,
    factory: [MacroSet; FACTORY.len()],
    /// Macros from the custom state, if it holds any (one per sequence).
    custom: [Option<Sequence>; 4],
    macros: MacroSet,
    state_bytes: Box<[u8]>,
    lfos: [Lfo; 2],
    control_left: usize,
    mono: bool,
    glide: u8,

    bus: [[f32; 2 * CONTROL]; 2],
    console_output: ConsoleOutput,
    console_filter: ConsoleFilter,
    drive: Drive,
    drive_gain: Smoothed,
    drive_bias: Smoothed,
    drive_wet: Smoothed,
    decimators: [Decimator; 2],
    crush: Crush,
    crush_bits: u32,
    downsample: u32,
    width: Width,
    width_amount: Smoothed,
    volume: Smoothed,

    envelope_views: [EnvelopeView; 2],
    lfo_views: [LfoView; 2],
    modulation: SharedBuffer,
    macro_pos: SharedBuffer,
    chip: SharedBuffer,
    peaks_buffer: SharedBuffer,
    scope: Scope,
    scope_chunk: [f32; CONTROL],
    peaks: [f32; 2],
}

impl Caticom {
    fn read_settings(&mut self, host: &Host) {
        let p = |id| host.param(id);
        let choice = |id: u32, max: i32| (p(id).round() as i32).clamp(0, max);
        let s = &mut self.settings;
        let transport = host.transport();

        s.tick_cycles = match choice(params::TICK, 2) {
            0 => NTSC_FRAME_CYCLES,
            1 => CPU_HZ / PAL_FRAME_HZ,
            _ => {
                let per_beat = TICKS_PER_BEAT[choice(params::TICKS_PER_BEAT, 7) as usize];
                transport.samples_per_quarter.max(1.0) / per_beat * CPU_HZ / self.rate as f64
            }
        };
        s.levels = [
            choice(params::P1_LEVEL, 15) as u8,
            choice(params::P2_LEVEL, 15) as u8,
        ];
        s.duties = [
            choice(params::P1_DUTY, 3) as u8,
            choice(params::P2_DUTY, 3) as u8,
        ];
        s.p2_detune = p(params::P2_DETUNE).clamp(-16.0, 16.0).round();
        s.p2_octave = choice(params::P2_OCTAVE, 2) - 1;
        s.triangle = p(params::TRIANGLE) >= 0.5;
        s.tri_octave = choice(params::TRI_OCTAVE, 2) - 2;
        s.noise_level = choice(params::NOISE_LEVEL, 15) as u8;
        s.noise_short = p(params::NOISE_MODE) >= 0.5;
        s.noise_pitch = choice(params::NOISE_PITCH, 15);
        s.noise_key = p(params::NOISE_KEY) >= 0.5;
        let sweep = choice(params::SWEEP, 3) as u8;
        s.sweep_mask = sweep;
        // $4001: enable, period, negate (pitch up), shift [Pulse].
        s.sweep_register = 0x80
            | (choice(params::SWEEP_PERIOD, 7) as u8) << 4
            | if p(params::SWEEP_DIR) >= 0.5 { 0x08 } else { 0 }
            | choice(params::SWEEP_SHIFT, 7) as u8;

        s.linear_mixer = p(params::MIXER) >= 0.5;
        s.register_amp = p(params::AMP_PATH) < 0.5;
        s.fine_pitch = p(params::FINE_PITCH) >= 0.5;
        s.continuous_pw = p(params::PW_MODE) >= 0.5;
        s.width = 0.01 * p(params::PULSE_WIDTH).clamp(3.0, 97.0);
        s.lfo_pw = 0.47 * p(params::LFO1_PW).clamp(0.0, 1.0);
        s.vibrato_cents = p(params::LFO1_PITCH).clamp(0.0, 100.0);
        s.velocity_depth = p(params::VELOCITY).clamp(0.0, 1.0);

        let arp = choice(params::ARP_MODE, 2);
        s.arp_mode = [ArpMode::Off, ArpMode::Macro, ArpMode::Chord][arp as usize];
        s.arp_speed = choice(params::ARP_SPEED, 16).max(1) as u32;
        self.mono = p(params::VOICES) >= 0.5 || s.arp_mode == ArpMode::Chord;
        self.glide = choice(params::GLIDE, 2) as u8;
        s.slide = (self.mono && self.glide == 2).then(|| p(params::SLIDE_SPEED).clamp(1.0, 64.0));
        for (i, target) in s.targets.iter_mut().enumerate() {
            *target = choice(params::TARGETS + i as u32, 15) as u8;
        }

        s.split = p(params::PULSE_SPLIT).clamp(0.0, 1.0);
        s.filter = [
            FilterMode::Off,
            FilterMode::Low,
            FilterMode::Band,
            FilterMode::High,
        ][choice(params::FILTER, 3) as usize];
        self.glides[0].target = p(params::CUTOFF).clamp(20.0, 20_000.0).ln();
        // Resonance 0..1 → damping 2..0.06 (Q 0.5..17).
        self.glides[1].target = 2.0 - 1.94 * p(params::RESONANCE).clamp(0.0, 1.0);
        self.glides[2].target = p(params::VOICE_SPREAD).clamp(0.0, 1.0);
        s.env_range = p(params::ENV_RANGE).clamp(-7.0, 7.0);
        s.key_track = p(params::KEY_TRACK).clamp(0.0, 1.0);
        s.lfo_cutoff = 4.0 * p(params::LFO2_CUTOFF).clamp(0.0, 1.0);

        let amp = ENVELOPE.read(host, self.rate);
        if amp != self.envelope_settings[0] {
            self.envelope_settings[0] = amp;
            self.adsr.set(amp, self.voice_rate);
        }
        let filter = FILTER_ENVELOPE.read(host, self.rate);
        if filter != self.envelope_settings[1] {
            self.envelope_settings[1] = filter;
            self.filter_adsr.set(filter, self.rate / CONTROL as f32);
        }
        self.settings.filter_adsr = self.filter_adsr;

        // The macros: the state's, else the factory preset's.
        let preset = choice(params::PRESET, FACTORY.len() as i32 - 1) as usize;
        for i in 0..4 {
            self.macros.sequences[i] = self.custom[i].unwrap_or(self.factory[preset].sequences[i]);
        }

        self.console_filter = ConsoleFilter::from_param(p(params::CONSOLE_FILTER));
        let (gain, bias, wet) = Drive::settings(p(params::DRIVE), p(params::DRIVE_BIAS));
        self.drive_gain.set_target(gain);
        self.drive_bias.set_target(bias);
        self.drive_wet.set_target(wet);
        self.crush_bits = p(params::CRUSH).round().clamp(2.0, 16.0) as u32;
        self.downsample = p(params::DOWNSAMPLE).round().clamp(1.0, 32.0) as u32;
        self.width_amount
            .set_target(p(params::WIDTH).clamp(0.0, 2.0));
        self.width
            .set_corner(p(params::MONO_BELOW).clamp(40.0, 400.0));
        self.volume
            .set_target(db_to_gain(p(params::VOLUME)) * OUTPUT_GAIN);

        self.glide_settings();
    }

    /// One control step of the gliding knobs: cutoff, damping and the pans.
    fn glide_settings(&mut self) {
        self.settings.cutoff = self.glides[0].tick().exp();
        self.settings.damping = self.glides[1].tick();
        let spread = self.glides[2].tick();
        for (i, c) in self.consoles.iter_mut().enumerate() {
            c.pan = if self.mono { 0.0 } else { PANS[i] * spread };
        }
    }

    /// Once per control chunk, `offset` samples into the host block.
    fn control(&mut self, host: &Host, offset: usize) {
        let seconds = CONTROL as f32 / self.rate;
        let transport = host.transport();
        for k in 0..2 {
            let lfo = LFOS[k].read(host);
            match song_phase_at(&lfo, &transport, offset) {
                Some(phase) if !lfo.retrigger => self.lfos[k].set_phase(phase),
                _ => self.lfos[k].advance(lfo.hz, seconds),
            }
            self.settings.lfos[k] = LfoDrive {
                hz: lfo.hz,
                shape: lfo.shape,
                offset: lfo.phase_offset,
                unipolar: lfo.unipolar,
                smoothing: lfo.smoothing(seconds),
                delay: lfo.delay,
                fade: lfo.fade,
                retrigger: lfo.retrigger,
                phase: self.lfos[k].phase(),
                shared: self.lfos[k].value(lfo.shape, lfo.phase_offset),
            };
        }
        self.read_settings(host);
        let settings = self.settings;
        for c in self.consoles.iter_mut() {
            if c.is_active() {
                c.prepare(&settings, seconds);
            }
        }
        self.show(seconds);
    }

    /// The newest sounding voice stands for "the sound" on the knobs and the chip view.
    fn newest(&self) -> Option<usize> {
        (0..VOICES)
            .filter(|&i| self.consoles[i].is_active())
            .max_by_key(|&i| self.consoles[i].started)
    }

    fn show(&mut self, seconds: f32) {
        let newest = self.newest();
        for (slot, c) in self.consoles.iter().enumerate() {
            let (amp, filter) = c.envelopes();
            self.envelope_views[0].show(slot, amp, &self.adsr);
            self.envelope_views[1].show(slot, filter, &self.filter_adsr);
            for k in 0..2 {
                let now = c
                    .is_active()
                    .then(|| (c.lfo_phase(&self.settings, k), c.lfo_now[k]));
                self.lfo_views[k].show(slot, now);
            }
        }
        let m = self.modulation.as_mut_slice();
        let pos = self.macro_pos.as_mut_slice();
        let chip = self.chip.as_mut_slice();
        match newest.map(|i| &self.consoles[i]) {
            Some(c) => {
                m[0] = params::CUTOFF as f32;
                m[1] = c.cutoff_now;
                if self.settings.continuous_pw {
                    m[2] = params::PULSE_WIDTH as f32;
                    m[3] = 100.0 * c.width_now;
                } else {
                    m[2] = -1.0;
                    m[3] = 0.0;
                }
                if self.settings.filter == FilterMode::Off {
                    m[0] = -1.0;
                    m[1] = 0.0;
                }
                for (i, step) in c.macro_steps().iter().enumerate() {
                    pos[i] = if self.macros.sequences[i].is_empty() {
                        -1.0
                    } else {
                        *step as f32
                    };
                }
                chip[..4].copy_from_slice(&c.levels_now);
                chip[4] = 1.0;
            }
            None => {
                m.copy_from_slice(&[-1.0, 0.0, -1.0, 0.0]);
                pos.fill(-1.0);
                chip.fill(0.0);
            }
        }
        // Peaks fall 20 dB per second and snap to 0 under −80 dBFS, so the buffer
        // stops changing in silence.
        let fall = 0.1_f32.powf(seconds);
        let shown = self.peaks_buffer.as_mut_slice();
        for ch in 0..2 {
            shown[ch] = if self.peaks[ch] < 1e-4 {
                0.0
            } else {
                self.peaks[ch]
            };
            self.peaks[ch] = if self.peaks[ch] * fall < 1e-4 {
                0.0
            } else {
                self.peaks[ch] * fall
            };
        }
    }

    /// A free voice, else the oldest released one, else the oldest held one.
    fn allocate(&self) -> usize {
        if let Some(i) = self.consoles.iter().position(|c| !c.is_active()) {
            return i;
        }
        let oldest = |gated: bool| {
            (0..VOICES)
                .filter(|&i| self.consoles[i].is_gated() == gated)
                .min_by_key(|&i| self.consoles[i].started)
        };
        oldest(false).or_else(|| oldest(true)).unwrap_or(0)
    }

    fn update_chord(&mut self) {
        self.chord[..self.held_len].copy_from_slice(&self.held[..self.held_len]);
        self.chord[..self.held_len].sort_unstable();
    }

    pub fn voices_sounding(&self) -> usize {
        self.consoles.iter().filter(|c| c.is_active()).count()
    }
}

impl Plugin for Caticom {
    const NUM_PARAMS: i32 = (params::TARGETS + 4) as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let voice_rate = 2.0 * sample_rate;
        let control_rate = sample_rate / CONTROL as f32;
        let p = |id| host.param(id);
        let factory = FACTORY.map(MacroSet::parse);
        let settings = Settings {
            sample_rate: voice_rate,
            chunk: 2 * CONTROL,
            cycles_per_sample: CPU_HZ / voice_rate as f64,
            tick_cycles: NTSC_FRAME_CYCLES,
            levels: [15, 0],
            duties: [2, 1],
            p2_detune: 0.0,
            p2_octave: 0,
            triangle: false,
            tri_octave: -1,
            noise_level: 0,
            noise_short: false,
            noise_pitch: 8,
            noise_key: false,
            sweep_mask: 0,
            sweep_register: 0x08,
            linear_mixer: false,
            register_amp: true,
            fine_pitch: false,
            continuous_pw: false,
            width: 0.5,
            lfo_pw: 0.0,
            vibrato_cents: 0.0,
            velocity_depth: 0.5,
            arp_mode: ArpMode::Macro,
            arp_speed: 1,
            slide: None,
            targets: [15; 4],
            split: 0.0,
            filter: FilterMode::Off,
            cutoff: 8000.0,
            damping: 1.4,
            env_range: 0.0,
            key_track: 0.5,
            lfo_cutoff: 0.0,
            filter_adsr: Adsr::new(FILTER_ENVELOPE.read(host, sample_rate), control_rate),
            lfos: [LfoDrive::default(); 2],
        };
        let mut plugin = Self {
            rate: sample_rate,
            glides: [
                Glide::new(p(params::CUTOFF).clamp(20.0, 20_000.0).ln(), control_rate),
                Glide::new(
                    2.0 - 1.94 * p(params::RESONANCE).clamp(0.0, 1.0),
                    control_rate,
                ),
                Glide::new(p(params::VOICE_SPREAD).clamp(0.0, 1.0), control_rate),
            ],
            voice_rate,
            kernel: StepKernel::new(),
            consoles: core::array::from_fn(|i| Console::new(0xCA71_C011 ^ i as u32)),
            adsr: Adsr::new(ENVELOPE.read(host, sample_rate), voice_rate),
            filter_adsr: Adsr::new(FILTER_ENVELOPE.read(host, sample_rate), control_rate),
            envelope_settings: [
                ENVELOPE.read(host, sample_rate),
                FILTER_ENVELOPE.read(host, sample_rate),
            ],
            notes: 0,
            held: [0; 16],
            held_len: 0,
            chord: [0; 16],
            settings,
            macros: factory[0],
            factory,
            custom: [None; 4],
            state_bytes: vec![0; STATE_BYTES].into_boxed_slice(),
            lfos: LFO_SEEDS.map(Lfo::seeded),
            control_left: 0,
            mono: false,
            glide: 0,
            bus: [[0.0; 2 * CONTROL]; 2],
            console_output: ConsoleOutput::new(voice_rate),
            console_filter: ConsoleFilter::Famicom,
            drive: Drive::new(voice_rate),
            drive_gain: Smoothed::new(1.0, 0.02, voice_rate),
            drive_bias: Smoothed::new(0.0, 0.02, voice_rate),
            drive_wet: Smoothed::new(0.0, 0.02, voice_rate),
            decimators: [Decimator::new(), Decimator::new()],
            crush: Crush::default(),
            crush_bits: 16,
            downsample: 1,
            width: Width::new(sample_rate),
            width_amount: Smoothed::new(p(params::WIDTH).clamp(0.0, 2.0), 0.02, sample_rate),
            volume: Smoothed::new(
                db_to_gain(p(params::VOLUME)) * OUTPUT_GAIN,
                0.02,
                sample_rate,
            ),
            envelope_views: [
                EnvelopeView::new(ENVELOPE, VOICES),
                EnvelopeView::new(FILTER_ENVELOPE, VOICES),
            ],
            lfo_views: [LfoView::new(LFOS[0], VOICES), LfoView::new(LFOS[1], VOICES)],
            modulation: SharedBuffer::expose("modulation", 4).0,
            macro_pos: SharedBuffer::expose("macro-pos", 4).0,
            chip: SharedBuffer::expose("chip", CHIP_LEN).0,
            peaks_buffer: SharedBuffer::expose("peaks", 2).0,
            scope: Scope::new("scope", SCOPE_LEN),
            scope_chunk: [0.0; CONTROL],
            peaks: [0.0; 2],
        };
        let (gain, bias, wet) = Drive::settings(p(params::DRIVE), p(params::DRIVE_BIAS));
        plugin.drive_gain = Smoothed::new(gain, 0.02, voice_rate);
        plugin.drive_bias = Smoothed::new(bias, 0.02, voice_rate);
        plugin.drive_wet = Smoothed::new(wet, 0.02, voice_rate);
        plugin.read_settings(host);
        plugin.macro_pos.as_mut_slice().fill(-1.0);
        plugin
            .modulation
            .as_mut_slice()
            .copy_from_slice(&[-1.0, 0.0, -1.0, 0.0]);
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
            let mut settings = self.settings;
            settings.chunk = hi;

            let [left, right] = &mut self.bus;
            left[..hi].fill(0.0);
            right[..hi].fill(0.0);
            let chord = &self.chord[..self.held_len];
            for c in self.consoles.iter_mut() {
                if c.is_active() {
                    c.render(
                        &settings,
                        &self.macros,
                        chord,
                        &self.adsr,
                        &self.kernel,
                        &mut left[..hi],
                        &mut right[..hi],
                    );
                }
            }

            // At twice the rate: the console's output stage, then the drive.
            for i in 0..hi {
                let gain = self.drive_gain.tick();
                let bias = self.drive_bias.tick();
                let wet = self.drive_wet.tick();
                for (ch, bus) in [&mut *left, &mut *right].into_iter().enumerate() {
                    let x = self.console_output.tick(self.console_filter, ch, bus[i]);
                    bus[i] = self.drive.tick(ch, x, gain, bias, wet);
                }
            }

            for i in 0..n {
                let l = self.decimators[0].process(left[2 * i], left[2 * i + 1]);
                let r = self.decimators[1].process(right[2 * i], right[2 * i + 1]);
                let [l, r] = self.crush.tick([l, r], self.crush_bits, self.downsample);
                let (l, r) = self.width.tick(l, r, self.width_amount.tick());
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
                self.peaks[0] = self.peaks[0].max(l.abs());
                self.peaks[1] = self.peaks[1].max(r.abs());
                self.scope_chunk[i] = 0.5 * (l + r);
            }
            self.scope.write(&self.scope_chunk[..n]);
            self.width.flush();
            self.control_left -= n;
            pos += n;
        }
    }

    fn reset(&mut self) {
        for c in self.consoles.iter_mut() {
            c.reset();
        }
        self.held_len = 0;
        self.console_output.reset();
        self.drive.reset();
        for d in self.decimators.iter_mut() {
            d.reset();
        }
        self.crush.reset();
        self.width.reset();
        self.peaks = [0.0; 2];

        // Everything else a fresh instance starts with, so the next play sounds like
        // an offline render: the shared LFOs and their sample & hold sequences, the
        // control grid, and knobs at rest instead of mid-glide. A note can come before
        // the next block, so the settings it starts from are rebuilt here too, from the
        // params of the last block (reset() sees no host). The macros stay: they come
        // from the custom state.
        self.notes = 0;
        self.lfos = LFO_SEEDS.map(Lfo::seeded);
        self.settings.lfos = [LfoDrive::default(); 2];
        self.control_left = 0;
        for g in self.glides.iter_mut() {
            g.settle();
        }
        self.glide_settings();
        for smoothed in [
            &mut self.drive_gain,
            &mut self.drive_bias,
            &mut self.drive_wet,
            &mut self.width_amount,
            &mut self.volume,
        ] {
            smoothed.settle();
        }
    }

    fn state_changed(&mut self, state: &State) {
        for (i, key) in macros::KEYS.iter().enumerate() {
            self.custom[i] = state
                .string(key, &mut self.state_bytes)
                .map(|text| Sequence::parse(text, macros::RANGES[i]));
        }
    }
}

impl Instrument for Caticom {
    fn note_on(&mut self, key: u8, velocity: u8) {
        // Remember the key (oldest first; a key pressed twice moves to the end).
        if let Some(at) = self.held[..self.held_len].iter().position(|&k| k == key) {
            self.held.copy_within(at + 1..self.held_len, at);
            self.held_len -= 1;
        }
        if self.held_len == self.held.len() {
            self.held.copy_within(1.., 0);
            self.held_len -= 1;
        }
        self.held[self.held_len] = key;
        self.held_len += 1;
        self.update_chord();
        self.notes += 1;

        let settings = self.settings;
        if self.mono {
            let c = &mut self.consoles[0];
            let chord = settings.arp_mode == ArpMode::Chord;
            if c.is_gated() && (chord || self.glide != 0) {
                // Legato and Slide change the key without restarting; a chord arp
                // just gains a key.
                if !chord {
                    c.glide_to(key);
                }
            } else {
                c.start(key, velocity, self.notes, &settings);
            }
        } else {
            let index = self.allocate();
            self.consoles[index].start(key, velocity, self.notes, &settings);
        }
    }

    fn note_off(&mut self, key: u8) {
        if let Some(at) = self.held[..self.held_len].iter().position(|&k| k == key) {
            self.held.copy_within(at + 1..self.held_len, at);
            self.held_len -= 1;
        }
        self.update_chord();
        let settings = self.settings;
        if self.mono {
            let chord = settings.arp_mode == ArpMode::Chord;
            let c = &mut self.consoles[0];
            if !c.is_gated() {
            } else if self.held_len == 0 {
                c.release(&self.macros);
            } else if !chord && c.key == key {
                // Back to the last key still held.
                let previous = self.held[self.held_len - 1];
                if self.glide == 0 {
                    let velocity = c.velocity;
                    c.start(previous, velocity, self.notes, &settings);
                } else {
                    c.glide_to(previous);
                }
            }
        }
        // Whatever the mode, a released key releases every console still playing it:
        // Voices or the arp mode may have changed while it was held (Poly to Mono left
        // consoles 1..7 gated). With no keys held at all, nothing stays gated.
        let first = if self.mono { 1 } else { 0 };
        let none_held = self.held_len == 0;
        for c in self.consoles[first..]
            .iter_mut()
            .filter(|c| c.is_gated() && (c.key == key || none_held))
        {
            c.release(&self.macros);
        }
    }
}

nxs::export_instrument!(Caticom);
