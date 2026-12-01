//! One voice: a virtual console.
//!
//! ```text
//!  note ─► driver ──(register writes, once per tick)──► 2A03 (nxs_dsp::apu)
//!          macros, arp, slide,                            │ 4 levels, exact cycles
//!          volume = level × macro × velocity × ADSR       ▼
//!                                        non-linear DAC (twice, for Pulse Split)
//!                                                         │ steps
//!                                                         ▼
//!              StepBuffer ─► DC block ─► [Smooth amp] ─► [SVF] ─► pan ─► mix bus
//! ```
//!
//! Everything runs at twice the host rate, in chunks. The chip runs from one driver
//! tick to the next; every change of its levels becomes one band-limited step at the
//! exact time.
//!
//! What is chip, driver or departure is labelled where it happens; DESIGN.md has the
//! overview.

use nxs_dsp::apu::{self, Apu, CPU_HZ, Levels};
use nxs_dsp::blep::{StepBuffer, StepKernel};
use nxs_dsp::lfo::{Lfo, Onset, Shape};
use nxs_dsp::svf::{Svf, SvfCoefficients, fast_tan};
use nxs_dsp::{Adsr, Envelope};

use crate::macros::{self, MacroSet, Player};

/// Bits of a macro's target mask.
pub const P1: u8 = 1;
pub const P2: u8 = 2;
pub const TRI: u8 = 4;
pub const NOISE: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterMode {
    Off,
    Low,
    Band,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArpMode {
    Off,
    /// The arpeggio macro.
    Macro,
    /// The held keys, in turn (one console plays them all).
    Chord,
}

/// One shared LFO block as the voices need it this chunk.
#[derive(Clone, Copy, Debug)]
pub struct LfoDrive {
    pub hz: f32,
    pub shape: Shape,
    pub offset: f32,
    pub unipolar: bool,
    /// One-pole coefficient per chunk (Smooth).
    pub smoothing: f32,
    pub delay: f32,
    pub fade: f32,
    pub retrigger: bool,
    /// The free-running LFO, shared by all voices: its phase and value.
    pub phase: f32,
    pub shared: f32,
}

impl Default for LfoDrive {
    fn default() -> Self {
        Self {
            hz: 1.0,
            shape: Shape::Triangle,
            offset: 0.0,
            unipolar: false,
            smoothing: 1.0,
            delay: 0.0,
            fade: 0.0,
            retrigger: false,
            phase: 0.0,
            shared: 0.0,
        }
    }
}

/// Everything a console reads from the params, once per chunk.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub sample_rate: f32,
    /// Samples per chunk (at the voice rate).
    pub chunk: usize,
    pub cycles_per_sample: f64,
    /// CPU cycles from one driver tick to the next.
    pub tick_cycles: f64,

    pub levels: [u8; 2],
    pub duties: [u8; 2],
    pub p2_detune: f32,
    pub p2_octave: i32,
    pub triangle: bool,
    pub tri_octave: i32,
    pub noise_level: u8,
    pub noise_short: bool,
    pub noise_pitch: i32,
    pub noise_key: bool,
    /// Sweep: which pulses, and the $4001 value.
    pub sweep_mask: u8,
    pub sweep_register: u8,

    pub linear_mixer: bool,
    pub register_amp: bool,
    pub fine_pitch: bool,
    pub continuous_pw: bool,
    pub width: f32,
    pub lfo_pw: f32,
    pub vibrato_cents: f32,
    pub velocity_depth: f32,

    pub arp_mode: ArpMode,
    pub arp_speed: u32,
    /// Slide speed in period units per tick, when gliding.
    pub slide: Option<f32>,
    pub targets: [u8; 4],

    pub split: f32,

    pub filter: FilterMode,
    pub cutoff: f32,
    pub damping: f32,
    pub env_range: f32,
    pub key_track: f32,
    pub lfo_cutoff: f32,
    pub filter_adsr: Adsr,

    pub lfos: [LfoDrive; 2],
}

/// A 5 Hz DC blocker per voice. The chip's output is unipolar, and a halted triangle
/// holds its last level, so a silent console can sit at a DC offset. This lets the
/// voice settle at exactly zero before it stops; 5 Hz is far below anything played.
/// (A departure, but an inaudible one.)
#[derive(Clone, Copy, Debug, Default)]
struct DcBlock {
    x: f32,
    y: f32,
}

impl DcBlock {
    #[inline]
    fn tick(&mut self, x: f32, r: f32) -> f32 {
        self.y = x - self.x + r * self.y;
        self.x = x;
        if self.y.abs() < 1e-20 {
            self.y = 0.0;
        }
        self.y
    }
}

/// The step buffers' parts (see `Console::steps`).
const SHARED: usize = 0;
const LEFT: usize = 1;
const RIGHT: usize = 2;

/// The DAC output, in the parts the step buffers keep: the pulses as one output
/// (`mono`), as heard left and right with Pulse Split, and the triangle and noise.
struct DacParts {
    mono: f32,
    left: f32,
    right: f32,
    rest: f32,
}

/// The triangle and noise half of the DAC.
#[inline]
fn tnd(levels: &Levels) -> f32 {
    if levels[2].fract() == 0.0 {
        apu::TND_TABLE[levels[2] as usize * 16 + levels[3] as usize]
    } else {
        apu::tnd_out(levels[2], levels[3])
    }
}

#[inline]
fn dac_parts(s: &Settings, levels: &Levels) -> DacParts {
    // Pulse Split (departure): each side hears its own pulse and keeps (1 − 0.8·split)
    // of the other's. At 0 both sides are the chip's one output; at full Split each
    // still keeps 20 % of the other pulse, never a hard pan, so the mono sum holds
    // (DESIGN.md §7.4).
    let keep = 1.0 - 0.8 * s.split;
    if s.linear_mixer {
        DacParts {
            mono: 0.00752 * (levels[0] + levels[1]),
            left: 0.00752 * (levels[0] + keep * levels[1]),
            right: 0.00752 * (levels[1] + keep * levels[0]),
            rest: 0.00851 * levels[2] + 0.00494 * levels[3],
        }
    } else {
        DacParts {
            mono: apu::pulse_out(levels[0] + levels[1]),
            left: apu::pulse_out(levels[0] + keep * levels[1]),
            right: apu::pulse_out(levels[1] + keep * levels[0]),
            rest: tnd(levels),
        }
    }
}

/// The chip's one output for these levels (the non-linear DAC).
fn dac_parts_at(levels: &Levels) -> f32 {
    apu::pulse_out(levels[0] + levels[1]) + tnd(levels)
}

/// Combines two 4-bit volumes, as a driver multiplies the instrument's volume by the
/// channel's: ⌈a·b/15⌉, so two non-zero volumes never make silence. (Caticom's rule;
/// FamiTracker's own isn't documented in the help we could read.)
#[inline]
fn combine(a: u8, b: u8) -> u8 {
    ((a as u32 * b as u32).div_ceil(15)).min(15) as u8
}

/// The 11-bit timer value for `hz`: f = f_CPU / (16·(t + 1)) for a pulse, and
/// f_CPU / (32·(t + 1)) for the triangle [Pulse, Tri].
#[inline]
fn period_for(hz: f64, triangle: bool) -> f64 {
    let steps = if triangle { 32.0 } else { 16.0 };
    CPU_HZ / (steps * hz.max(1.0)) - 1.0
}

#[inline]
fn note_hz(note: f64) -> f64 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

pub struct Console {
    apu: Apu,
    pub key: u8,
    pub velocity: u8,
    pub started: u64,
    /// Pan, −1..1, set by the mix (Voice Spread).
    pub pan: f32,
    gated: bool,
    amp: Envelope,
    filter: Envelope,
    players: [Player; 4],
    next_tick: f64,
    /// The pitch macro's running sum, in period units (positive = higher).
    pitch_offset: f32,
    /// Chord arp: which held key, and ticks into the step.
    chord_index: usize,
    chord_wait: u32,
    /// The note the last tick played (before arp offsets), for Fine Pitch.
    note: f64,
    /// Where a slide is, as a pulse period for the base key (0 until the first note).
    slide_period: f64,
    /// The high period bits last written ($4003, $4007, $400B), and the triangle's
    /// last $4008.
    written_hi: [Option<u8>; 3],
    retrigger: bool,
    /// The DAC output as band-limited steps, in three parts: [`SHARED`] (the triangle
    /// and noise, and without Pulse Split the pulses too), and the pulses heard on the
    /// left and the right with Split. Left = shared + left pulses, right = shared +
    /// right pulses. So a fast noise channel is stepped once, whatever Split does.
    steps: [StepBuffer; 3],
    /// What each part was last stepped to.
    last_out: [f32; 3],
    split: bool,
    dc: [DcBlock; 2],
    svf: [Svf; 2],
    lfo: [Lfo; 2],
    onset: [Onset; 2],
    lfo_smooth: [f32; 2],
    pub lfo_now: [f32; 2],
    /// Live values for the UI: cutoff (Hz) and pulse width (0..1) right now, and the
    /// four channels' volumes.
    pub cutoff_now: f32,
    pub width_now: f32,
    pub levels_now: Levels,
    /// Set once per control chunk by `prepare`: the filter for the chunk, and the pan
    /// gains.
    coefficients: Option<SvfCoefficients>,
    gains: (f32, f32),
    /// Largest output in the last chunk (to know when the tail is gone).
    tail: f32,
    scratch: [[f32; 2 * crate::CONTROL]; 3],
    /// What the LFOs' sample & hold sequences start from (reset() starts them again).
    seed: u32,
}

impl Console {
    pub fn new(seed: u32) -> Self {
        let mut apu = Apu::new();
        // Power-up as a driver does it: all four channels on, the 4-step sequence.
        apu.write(0x4015, 0x0F);
        apu.write(0x4017, 0x00);
        let mut console = Self {
            apu,
            key: 60,
            velocity: 100,
            started: 0,
            pan: 0.0,
            gated: false,
            amp: Envelope::default(),
            filter: Envelope::default(),
            players: [Player::default(); 4],
            next_tick: 0.0,
            pitch_offset: 0.0,
            chord_index: 0,
            chord_wait: 0,
            note: 60.0,
            slide_period: 0.0,
            written_hi: [None; 3],
            retrigger: false,
            steps: [
                StepBuffer::new(2 * crate::CONTROL),
                StepBuffer::new(2 * crate::CONTROL),
                StepBuffer::new(2 * crate::CONTROL),
            ],
            last_out: [0.0; 3],
            split: false,
            dc: [DcBlock::default(); 2],
            svf: [Svf::default(); 2],
            lfo: [
                Lfo::seeded(seed),
                Lfo::seeded(seed.wrapping_mul(747_796_405)),
            ],
            onset: [Onset::default(); 2],
            lfo_smooth: [0.0; 2],
            lfo_now: [0.0; 2],
            cutoff_now: 0.0,
            width_now: 0.5,
            levels_now: [0.0; 4],
            coefficients: None,
            gains: (
                core::f32::consts::FRAC_1_SQRT_2,
                core::f32::consts::FRAC_1_SQRT_2,
            ),
            tail: 0.0,
            scratch: [[0.0; 2 * crate::CONTROL]; 3],
            seed,
        };
        // reset() is the one place that says how a console starts, so a reset console
        // plays exactly like a new one.
        console.reset();
        console
    }

    /// The console as it has been since power-up: the triangle holds level 15, so the
    /// DAC sits at a DC level. Starting the step buffer and the DC blocker there means
    /// the first note doesn't begin with a step from 0 (a thump a real console, long
    /// switched on, doesn't make).
    fn settle(&mut self) {
        let parts = dac_parts_at(&self.apu.levels());
        self.steps[SHARED].settle_at(parts);
        self.last_out[SHARED] = parts;
        for dc in self.dc.iter_mut() {
            *dc = DcBlock { x: parts, y: 0.0 };
        }
    }

    pub fn is_active(&self) -> bool {
        self.gated || self.amp.is_active() || self.tail > 1e-5
    }

    pub fn is_gated(&self) -> bool {
        self.gated
    }

    pub fn envelopes(&self) -> (&Envelope, &Envelope) {
        (&self.amp, &self.filter)
    }

    /// The macro steps this voice is on (for the editor's playhead).
    pub fn macro_steps(&self) -> [usize; 4] {
        self.players.map(|p| p.step)
    }

    /// Where the voice's LFO `k` is in its cycle.
    pub fn lfo_phase(&self, s: &Settings, k: usize) -> f32 {
        if s.lfos[k].retrigger {
            self.lfo[k].phase()
        } else {
            s.lfos[k].phase
        }
    }

    /// A new note: everything restarts, and the next tick writes $4003/$4007 (which
    /// restarts the pulses' sequencers: the chip's attack).
    pub fn start(&mut self, key: u8, velocity: u8, order: u64, s: &Settings) {
        let was_sounding = self.slide_period > 0.0 && self.is_active();
        self.key = key;
        self.velocity = velocity;
        self.started = order;
        self.gated = true;
        self.amp.gate_on();
        self.filter.gate_on();
        for p in self.players.iter_mut() {
            p.start();
        }
        self.pitch_offset = 0.0;
        self.chord_index = 0;
        self.chord_wait = 0;
        self.retrigger = true;
        // The first tick is now: the note sounds at the start of the block it came in.
        self.next_tick = self.apu.now();
        if s.slide.is_none() || !was_sounding {
            self.slide_period = period_for(note_hz(key as f64), false);
        }
        for k in 0..2 {
            self.onset[k].reset();
            if s.lfos[k].retrigger {
                self.lfo[k].reset();
                self.lfo[k].set_phase(0.0);
            }
        }
        // The rest of this control chunk needs the filter and pan too.
        self.prepare(s, 0.0);
    }

    /// Mono with Legato or Slide: a new key without restarting anything.
    pub fn glide_to(&mut self, key: u8) {
        self.key = key;
    }

    pub fn release(&mut self, macros: &MacroSet) {
        self.gated = false;
        self.amp.gate_off();
        self.filter.gate_off();
        for (p, seq) in self.players.iter_mut().zip(&macros.sequences) {
            p.release(seq);
        }
    }

    /// Silences the console in place (the host calls this when the transport stops;
    /// nothing may be allocated here).
    pub fn reset(&mut self) {
        self.apu = Apu::new();
        // Power-up as a driver does it: all four channels on, the 4-step sequence.
        self.apu.write(0x4015, 0x0F);
        self.apu.write(0x4017, 0x00);
        self.key = 60;
        self.velocity = 100;
        self.started = 0;
        self.pan = 0.0;
        self.gated = false;
        self.amp.reset();
        self.filter.reset();
        self.players = [Player::default(); 4];
        self.next_tick = 0.0;
        self.pitch_offset = 0.0;
        self.chord_index = 0;
        self.chord_wait = 0;
        self.note = 60.0;
        self.slide_period = 0.0;
        self.written_hi = [None; 3];
        self.retrigger = false;
        for steps in self.steps.iter_mut() {
            steps.reset();
        }
        self.last_out = [0.0; 3];
        self.split = false;
        self.dc = [DcBlock::default(); 2];
        self.svf = [Svf::default(); 2];
        // The sample & hold sequences start again from the seed.
        self.lfo = [
            Lfo::seeded(self.seed),
            Lfo::seeded(self.seed.wrapping_mul(747_796_405)),
        ];
        self.onset = [Onset::default(); 2];
        self.lfo_smooth = [0.0; 2];
        self.lfo_now = [0.0; 2];
        self.cutoff_now = 0.0;
        self.width_now = 0.5;
        self.levels_now = [0.0; 4];
        self.coefficients = None;
        self.gains = (
            core::f32::consts::FRAC_1_SQRT_2,
            core::f32::consts::FRAC_1_SQRT_2,
        );
        self.tail = 0.0;
        self.scratch = [[0.0; 2 * crate::CONTROL]; 3];
        self.settle();
    }

    /// One driver tick: step the macros and write the registers.
    fn tick(&mut self, s: &Settings, macros: &MacroSet, chord: &[u8], adsr_level: f32) {
        use macros::{ARPEGGIO, DUTY, PITCH, VOLUME};
        let seq = &macros.sequences;
        let volume = self.players[VOLUME].tick(&seq[VOLUME], 1);
        let arp = match s.arp_mode {
            ArpMode::Macro => self.players[ARPEGGIO].tick(&seq[ARPEGGIO], s.arp_speed),
            _ => None,
        };
        if let Some(p) = self.players[PITCH].tick(&seq[PITCH], 1) {
            self.pitch_offset = (self.pitch_offset + p as f32).clamp(-2047.0, 2047.0);
        }
        let duty = self.players[DUTY].tick(&seq[DUTY], 1);

        // The note: the key, or with a chord arp the held key whose turn it is.
        let base = match (s.arp_mode, chord.is_empty()) {
            (ArpMode::Chord, false) => {
                let key = chord[self.chord_index % chord.len()];
                self.chord_wait += 1;
                if self.chord_wait >= s.arp_speed.max(1) {
                    self.chord_wait = 0;
                    self.chord_index = (self.chord_index + 1) % chord.len();
                }
                key
            }
            _ => self.key,
        } as f64;
        self.note = base;
        let arp = arp.unwrap_or(0) as f64;
        let arp_for = |bit: u8| {
            if s.targets[ARPEGGIO] & bit != 0 {
                arp
            } else {
                0.0
            }
        };

        // Slide (driver): the base period walks toward the key's at a fixed number of
        // period units per tick, linear in period as on the console.
        let target = period_for(note_hz(base), false);
        if let Some(speed) = s.slide {
            let d = target - self.slide_period;
            self.slide_period += d.clamp(-speed as f64, speed as f64);
        } else {
            self.slide_period = target;
        }
        let slide_ratio = self.slide_period / target;

        // Volumes (driver): channel level × volume macro × velocity × ADSR.
        let column = {
            let v = (self.velocity as f32 / 127.0 * 15.0).ceil();
            (15.0 - s.velocity_depth * (15.0 - v))
                .round()
                .clamp(1.0, 15.0) as u8
        };
        let envelope = if s.register_amp {
            (adsr_level.clamp(0.0, 1.0) * 15.0).ceil() as u8
        } else {
            15
        };
        let volume_for = |bit: u8, level: u8| {
            let m = match volume {
                Some(v) if s.targets[VOLUME] & bit != 0 => v as u8,
                _ => 15,
            };
            combine(combine(combine(level, m), column), envelope)
        };
        let pitch_offset = self.pitch_offset as f64;
        let pitch_for = |bit: u8| {
            if s.targets[PITCH] & bit != 0 {
                pitch_offset
            } else {
                0.0
            }
        };
        let vibrato = (s.vibrato_cents * self.lfo_now[0]) as f64 / 100.0;

        // The pulses.
        for i in 0..2 {
            let bit = if i == 0 { P1 } else { P2 };
            let mut note = base + arp_for(bit) + vibrato;
            let mut detune = 0.0;
            if i == 1 {
                note += 12.0 * s.p2_octave as f64;
                detune = s.p2_detune as f64;
            }
            let period = period_for(note_hz(note), false) * slide_ratio - pitch_for(bit) - detune;
            let d = match duty {
                Some(d) if s.targets[DUTY] & bit != 0 => d as u8 & 3,
                _ => s.duties[i],
            };
            let v = volume_for(bit, s.levels[i]);
            let base_address = 0x4000 + 4 * i as u16;
            // Constant volume, length counter halted: the driver sets the level itself.
            self.apu.write(base_address, d << 6 | 0x30 | v);
            let swept = s.sweep_mask & bit != 0;
            if self.retrigger {
                // A disabled sweep still mutes a pulse whose target passes $7FF
                // [Pulse]. With negate set, the target never rises, so drivers write
                // $08 to keep low notes audible.
                let sweep = if swept { s.sweep_register } else { 0x08 };
                self.apu.write(base_address + 1, sweep);
            }
            if swept && !self.retrigger {
                // The sweep unit owns the period now.
                continue;
            }
            // With Fine Pitch, exact periods are set every chunk instead
            // (`fine_periods`); the registers only start the note.
            if !s.fine_pitch || self.retrigger {
                self.write_period(i, period, base_address + 2);
            }
        }

        // The triangle: no volume, only on or off [Tri]. The driver gates it with the
        // linear counter: $4008 = $FF lets it run, $80 stops it at the next quarter
        // frame (both keep reloading, as $400B left the reload flag set).
        let tri_on = s.triangle && volume_for(TRI, 15) > 0;
        self.apu.write(0x4008, if tri_on { 0xFF } else { 0x80 });
        let note = base + arp_for(TRI) + vibrato + 12.0 * s.tri_octave as f64;
        let period = period_for(note_hz(note), true) * slide_ratio - pitch_for(TRI);
        // Periods 0 and 1 would be ultrasonic; the driver never sets them.
        if !s.fine_pitch || self.retrigger {
            self.write_period(2, period.max(2.0), 0x400A);
        }

        // The noise.
        let pitch = s.noise_pitch
            + if s.noise_key { self.key as i32 - 60 } else { 0 }
            + arp_for(NOISE) as i32;
        let index = 15 - pitch.clamp(0, 15);
        let short = match duty {
            Some(d) if s.targets[DUTY] & NOISE != 0 => d & 1 == 1,
            _ => s.noise_short,
        };
        self.apu
            .write(0x400C, 0x30 | volume_for(NOISE, s.noise_level));
        self.apu.write(0x400E, (short as u8) << 7 | index as u8);
        if self.retrigger {
            self.apu.write(0x400F, 0);
        }
        self.retrigger = false;
    }

    /// Writes a pulse's (0, 1) or the triangle's (2) period. The chip takes 11 bits.
    /// The high bits restart a pulse's sequencer, so they're written only when they
    /// change, or on a new note.
    fn write_period(&mut self, channel: usize, period: f64, low_address: u16) {
        let period = period.clamp(0.0, 2047.0);
        // Chip: rounded to the 11-bit grid. Fine Pitch (departure): the fraction too.
        let whole = period.round() as u16;
        let high = (whole >> 8) as u8;
        self.apu.write(low_address, whole as u8);
        if self.retrigger || self.written_hi[channel] != Some(high) {
            self.apu.write(low_address + 1, high);
            self.written_hi[channel] = Some(high);
        }
    }

    /// Fine Pitch: replaces the rounded periods with exact ones, without touching the
    /// high-byte registers.
    fn fine_periods(&mut self, s: &Settings, base: f64) {
        let vibrato = (s.vibrato_cents * self.lfo_now[0]) as f64 / 100.0;
        let target = period_for(note_hz(base), false);
        let ratio = self.slide_period / target;
        let pitch_offset = self.pitch_offset as f64;
        let pitch = |bit: u8| {
            if s.targets[macros::PITCH] & bit != 0 {
                pitch_offset
            } else {
                0.0
            }
        };
        let p1 = period_for(note_hz(base + vibrato), false) * ratio - pitch(P1);
        let p2 = period_for(note_hz(base + vibrato + 12.0 * s.p2_octave as f64), false) * ratio
            - pitch(P2)
            - s.p2_detune as f64;
        let tri = period_for(note_hz(base + vibrato + 12.0 * s.tri_octave as f64), true) * ratio
            - pitch(TRI);
        for (channel, period) in [(0, p1), (1, p2), (2, tri.max(2.0))] {
            if channel < 2 && s.sweep_mask & (1 << channel) != 0 {
                continue;
            }
            let period = period.clamp(0.0, 2047.0);
            self.apu
                .set_period(channel, period.floor() as u16, period - period.floor());
        }
    }

    /// The LFOs for this chunk.
    fn update_lfos(&mut self, s: &Settings, seconds: f32) {
        for k in 0..2 {
            let drive = &s.lfos[k];
            let raw = if drive.retrigger {
                self.lfo[k].advance(drive.hz, seconds);
                self.lfo[k].value(drive.shape, drive.offset)
            } else {
                drive.shared
            };
            let target = if drive.unipolar {
                0.5 * (raw + 1.0)
            } else {
                raw
            };
            self.lfo_smooth[k] += (target - self.lfo_smooth[k]) * drive.smoothing;
            self.onset[k].advance(seconds);
            self.lfo_now[k] = self.lfo_smooth[k] * self.onset[k].depth(drive.delay, drive.fade);
        }
    }

    /// Once per control chunk (`seconds` long): the LFOs, the filter envelope and the
    /// filter, the continuous pulse width, the pan. Kept out of `render`, which a host
    /// asking for one sample at a time calls for every sample.
    pub fn prepare(&mut self, s: &Settings, seconds: f32) {
        self.update_lfos(s, seconds);
        self.filter.tick(&s.filter_adsr);

        // Continuous pulse width (departure), modulated by LFO 1.
        let width = (s.width + s.lfo_pw * self.lfo_now[0]).clamp(0.03, 0.97);
        self.width_now = if s.continuous_pw { width } else { 0.0 };
        for i in 0..2 {
            self.apu.set_width(i, s.continuous_pw.then_some(width));
        }

        self.coefficients = if s.filter == FilterMode::Off {
            self.cutoff_now = s.cutoff;
            None
        } else {
            let octaves = s.env_range * self.filter.level()
                + s.key_track * (self.key as f32 - 60.0) / 12.0
                + s.lfo_cutoff * self.lfo_now[1];
            let hz = (s.cutoff * octaves.exp2()).clamp(20.0, 0.45 * s.sample_rate);
            self.cutoff_now = hz;
            Some(SvfCoefficients {
                g: fast_tan(core::f32::consts::PI * hz / s.sample_rate),
                k: s.damping,
            })
        };

        self.levels_now = self.apu.volumes();

        // Equal-power pan.
        let angle = (self.pan.clamp(-1.0, 1.0) + 1.0) * core::f32::consts::FRAC_PI_4;
        self.gains = (angle.cos(), angle.sin());
        for svf in self.svf.iter_mut() {
            svf.flush();
        }
    }

    /// Renders one chunk (`s.chunk` samples at the voice rate) and adds it to the bus.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        s: &Settings,
        macros: &MacroSet,
        chord: &[u8],
        adsr: &Adsr,
        kernel: &StepKernel,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let n = s.chunk.min(left.len()).min(self.scratch[0].len());

        // Pulse Split turning on or off: the pulses' part moves between the buffers,
        // as equal and opposite steps at the same instant, so the output can't jump.
        let split = s.split > 0.0;
        if split != self.split {
            self.split = split;
            let levels = self.apu.levels();
            let parts = dac_parts(s, &levels);
            let targets = if split {
                [parts.rest, parts.left, parts.right]
            } else {
                [parts.mono + parts.rest, 0.0, 0.0]
            };
            for (part, target) in targets.into_iter().enumerate() {
                let delta = target - self.last_out[part];
                self.steps[part].step(kernel, 0.0, delta);
                self.last_out[part] = target;
            }
        }

        // The chip, tick by tick.
        let start = self.apu.now();
        let cps = s.cycles_per_sample;
        let end = start + n as f64 * cps;
        let level = self.amp.level();
        if s.fine_pitch && !self.retrigger {
            self.fine_periods(s, self.note);
        }
        loop {
            let until = self.next_tick.min(end);
            self.run_chip(s, start, until, kernel);
            if self.next_tick >= end {
                break;
            }
            self.tick(s, macros, chord, level);
            if s.fine_pitch {
                self.fine_periods(s, self.note);
            }
            self.next_tick = self.next_tick.max(self.apu.now()) + s.tick_cycles.max(1.0);
        }

        let coefficients = self.coefficients;
        let [mono, other, side] = &mut self.scratch;
        // Left and right: the shared part plus each side's pulses (all zeros, and
        // skipped, without Split).
        self.steps[SHARED].render(&mut mono[..n]);
        other[..n].copy_from_slice(&mono[..n]);
        for (part, out) in [(LEFT, &mut *mono), (RIGHT, &mut *other)] {
            if !self.steps[part].is_idle() {
                self.steps[part].render(&mut side[..n]);
                for (y, p) in out[..n].iter_mut().zip(&side[..n]) {
                    *y += p;
                }
            }
        }
        let (gl, gr) = self.gains;
        let r = 1.0 - 2.0 * core::f32::consts::PI * 5.0 / s.sample_rate;
        let mut tail = 0.0_f32;
        for i in 0..n {
            let amp = self.amp.tick(adsr);
            let gain = if s.register_amp { 1.0 } else { amp };
            let mut out = [0.0; 2];
            for ch in 0..2 {
                let x = if ch == 0 { mono[i] } else { other[i] };
                let mut y = self.dc[ch].tick(x, r) * gain;
                if let Some(c) = coefficients {
                    let o = self.svf[ch].tick(y, c);
                    y = match s.filter {
                        FilterMode::Low => o.lp,
                        FilterMode::Band => o.bp * c.k,
                        _ => o.hp,
                    };
                }
                out[ch] = y;
                tail = tail.max(y.abs());
            }
            left[i] += out[0] * gl;
            right[i] += out[1] * gr;
        }
        self.tail = tail;
    }

    /// Runs the chip from its current time to `until`, stepping every change of the
    /// DAC output into the buffers.
    fn run_chip(&mut self, s: &Settings, chunk_start: f64, until: f64, kernel: &StepKernel) {
        let Console {
            apu,
            steps,
            last_out,
            ..
        } = self;
        let per_cycle = 1.0 / s.cycles_per_sample;
        let mut emit = |part: usize, position: f32, value: f32| {
            let delta = value - last_out[part];
            if delta != 0.0 {
                steps[part].step(kernel, position, delta);
                last_out[part] = value;
            }
        };
        if s.split > 0.0 {
            // The pulse parts only change with the pulses: noise events skip them.
            let mut pulses = [f32::NAN; 2];
            apu.run(until, |t, levels| {
                let position = ((t - chunk_start) * per_cycle) as f32;
                if s.linear_mixer {
                    let parts = dac_parts(s, &levels);
                    emit(SHARED, position, parts.rest);
                    emit(LEFT, position, parts.left);
                    emit(RIGHT, position, parts.right);
                    return;
                }
                emit(SHARED, position, tnd(&levels));
                if levels[..2] != pulses {
                    pulses = [levels[0], levels[1]];
                    let parts = dac_parts(s, &levels);
                    emit(LEFT, position, parts.left);
                    emit(RIGHT, position, parts.right);
                }
            });
        } else {
            let (steps, last) = (&mut steps[SHARED], &mut last_out[SHARED]);
            let mono = Mono {
                kernel,
                chunk_start,
                per_cycle,
                linear: s.linear_mixer,
            };
            mono.run(apu, until, steps, last);
        }
    }
}

/// The chip's one output into one step buffer: the path every voice takes without
/// Pulse Split, and the one the differential test (`render_register_log`) plays
/// register logs through.
struct Mono<'a> {
    kernel: &'a StepKernel,
    /// The chunk's start in CPU cycles, and samples per CPU cycle.
    chunk_start: f64,
    per_cycle: f64,
    linear: bool,
}

impl Mono<'_> {
    fn run(&self, apu: &mut Apu, until: f64, steps: &mut StepBuffer, last: &mut f32) {
        let mut emit = |t: f64, out: f32| {
            let delta = out - *last;
            if delta != 0.0 {
                let position = ((t - self.chunk_start) * self.per_cycle) as f32;
                steps.step(self.kernel, position, delta);
                *last = out;
            }
        };
        if self.linear {
            // The mixer's linear approximation [Mixer] (departure).
            apu.run(until, |t, l| {
                emit(t, 0.00752 * (l[0] + l[1]) + 0.00851 * l[2] + 0.00494 * l[3]);
            });
        } else {
            // Whole levels, so the non-linear DAC is two table lookups.
            apu.run(until, |t, l| {
                emit(t, apu::PULSE_TABLE[(l[0] + l[1]) as usize] + tnd(&l));
            });
        }
    }
}

/// Plays a register log through the shipped chip path (the 2A03, the DAC, the
/// band-limited steps at twice `sample_rate`, the halfband decimator) and returns
/// `seconds` of mono output at `sample_rate`. No console filters, no DC block: what
/// the chip puts out. `log` is (CPU cycle, address, value), in time order.
pub fn render_register_log(
    log: &[(u64, u16, u8)],
    seconds: f64,
    sample_rate: f32,
    linear: bool,
) -> Vec<f32> {
    use nxs_dsp::halfband::Decimator;
    let kernel = StepKernel::new();
    let chunk = 2 * crate::CONTROL;
    let voice_rate = 2.0 * sample_rate as f64;
    let per_cycle = voice_rate / CPU_HZ;
    let mut apu = Apu::new();
    let mut steps = StepBuffer::new(chunk);
    let mut last = 0.0_f32;
    let mut decimator = Decimator::new();
    let mut hi = vec![0.0_f32; chunk];
    let total = (seconds * sample_rate as f64) as usize;
    let mut out = Vec::with_capacity(total);
    let mut next = 0;
    while out.len() < total {
        let chunk_start = apu.now();
        let end = chunk_start + chunk as f64 / per_cycle;
        let mono = Mono {
            kernel: &kernel,
            chunk_start,
            per_cycle,
            linear,
        };
        while next < log.len() && (log[next].0 as f64) < end {
            let (at, address, value) = log[next];
            mono.run(&mut apu, at as f64, &mut steps, &mut last);
            apu.write(address, value);
            next += 1;
        }
        mono.run(&mut apu, end, &mut steps, &mut last);
        steps.render(&mut hi);
        for pair in hi.chunks(2) {
            out.push(decimator.process(pair[0], pair[1]));
        }
    }
    out.truncate(total);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_volumes_round_up() {
        assert_eq!(combine(15, 15), 15);
        assert_eq!(combine(1, 1), 1);
        assert_eq!(combine(0, 15), 0);
        assert_eq!(combine(8, 8), 5); // 64/15 = 4.27 → 5
    }

    #[test]
    fn a4_on_a_pulse_is_period_253() {
        // 1789773 / (16 · 440) − 1 = 253.2 [Pulse]
        assert_eq!(period_for(440.0, false).round(), 253.0);
        // The triangle sounds an octave lower at the same period.
        assert_eq!(period_for(220.0, true).round(), 253.0);
    }
}
