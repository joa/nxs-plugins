//! The Ricoh 2A03's sound channels (the Famicom's APU, NTSC), at register level.
//!
//! What it models:
//! - two pulses, the triangle and the noise channel, cycle for cycle;
//! - the frame counter that clocks their envelopes, sweeps and counters.
//!
//! You drive it the way a game's sound driver does: [`Apu::write`] to $4000–$4017,
//! then [`Apu::run`] up to a point in time. It reports every change of the four
//! channel levels, with the CPU cycle it happens on. Mixing (the non-linear DAC) and
//! band-limiting happen outside, on those changes. The chip's output is piecewise
//! constant, so a level change at an exact time is all there is to it.
//!
//! ```text
//!   writes ─► Pulse 1 ─┐
//!             Pulse 2 ─┤  4-bit levels, changing at   ─► (DAC, step buffer:
//!             Triangle ┤  exact CPU cycles                not here)
//!             Noise ───┘
//!               ▲  quarter frames: envelopes, linear counter
//!   frame counter  half frames: length counters, sweeps
//! ```
//!
//! It runs on events, not on every one of the 1.79 million cycles a second. Every
//! unit knows the cycle of its next timer expiry, and [`Apu::run`] jumps from one to
//! the next. Time is an `f64` count of CPU cycles: whole numbers stay exact up to
//! 2⁵³ cycles (159 years). Two departures, used by Caticom and off by default, make
//! time fractional:
//! - [`Apu::set_fine`] adds a fraction to a timer period;
//! - [`Apu::set_width`] gives a pulse a continuous duty.
//!
//! Every fact below cites the NESdev wiki page it comes from:
//! - [APU] <https://www.nesdev.org/wiki/APU>
//! - [Pulse] <https://www.nesdev.org/wiki/APU_Pulse> (duty, timer, sweep)
//! - [Tri] <https://www.nesdev.org/wiki/APU_Triangle>
//! - [Noise] <https://www.nesdev.org/wiki/APU_Noise>
//! - [Env] <https://www.nesdev.org/wiki/APU_Envelope>
//! - [Frame] <https://www.nesdev.org/wiki/APU_Frame_Counter>
//! - [Cycles] <https://www.nesdev.org/wiki/Cycle_reference_chart>
//!
//! Not modelled:
//! - the DMC (its level stays 0);
//! - the frame IRQ and $4015 reads (there is no CPU);
//! - the 3–4 cycle delay of a $4017 write.

/// NTSC CPU clock: 21.477272 MHz ÷ 12 [Cycles].
pub const CPU_HZ: f64 = 1_789_773.0;
/// CPU cycles in one NTSC video frame (one NMI, the usual driver tick) [Cycles].
pub const NTSC_FRAME_CYCLES: f64 = 29_780.5;
/// The PAL frame rate, 50.0070 Hz [Cycles].
pub const PAL_FRAME_HZ: f64 = 50.0070;

/// Pulse waveforms by duty, in output order, one entry per sequencer step [Pulse]:
/// 12.5 %, 25 %, 50 %, and 75 % (the 25 % wave inverted).
pub const DUTY: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0],
    [0, 1, 1, 0, 0, 0, 0, 0],
    [0, 1, 1, 1, 1, 0, 0, 0],
    [1, 0, 0, 1, 1, 1, 1, 1],
];

/// The triangle's 32-step sequence [Tri].
pub const TRIANGLE: [u8; 32] = [
    15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, //
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

/// Noise timer periods in CPU cycles, NTSC [Noise]. The earliest RP2A03 revision used
/// 2046 for entry 14; this is the later chip.
pub const NOISE_PERIODS: [u16; 16] = [
    4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068,
];

/// Length counter loads, indexed by the 5-bit value written to $4003/7/B/F [APU].
pub const LENGTHS: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, //
    12, 16, 24, 18, 48, 20, 96, 22, 192, 24, 72, 26, 16, 28, 32, 30,
];

/// Frame counter steps in CPU cycles since the sequence started. The wiki gives them in
/// APU cycles: 3728.5, 7456.5, 11185.5 and 14914.5 for the 4-step sequence (period
/// 14915), and 18640.5 for the fifth step of the 5-step one (period 18641) [Frame]. One
/// APU cycle is two CPU cycles. The flags say what each step clocks.
const QUARTER: u8 = 1;
const HALF: u8 = 2;
const FOUR_STEP: [(f64, u8); 4] = [
    (7457.0, QUARTER),
    (14913.0, QUARTER | HALF),
    (22371.0, QUARTER),
    (29829.0, QUARTER | HALF),
];
const FOUR_STEP_PERIOD: f64 = 29830.0;
const FIVE_STEP: [(f64, u8); 5] = [
    (7457.0, QUARTER),
    (14913.0, QUARTER | HALF),
    (22371.0, QUARTER),
    (29829.0, 0),
    (37281.0, QUARTER | HALF),
];
const FIVE_STEP_PERIOD: f64 = 37282.0;

/// The noise channel's 15-bit linear-feedback shift register [Noise].
///
/// On every clock, the register shifts right by one. Bit 14 then gets bit 0 XOR one
/// other bit: bit 1 in the long mode, bit 6 in the short ("metallic") mode. The
/// channel is silent while bit 0 is set.
///
/// ```text
///   ┌──────────────────────────── shift right ─────────────────┐
///   │ b14 b13 ... b6 ... b1 b0 │──► out (muted while b0 = 1)
///   └──▲─────────────┬──────┬──┘
///      └──── XOR ◄───┴──────┘   (bit 6 in short mode, bit 1 in long)
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lfsr(pub u16);

impl Lfsr {
    /// "On power-up, the shift register is loaded with the value 1." [Noise]
    pub const POWER_UP: Lfsr = Lfsr(1);

    #[inline]
    pub fn clock(&mut self, short: bool) {
        let tap = if short { 6 } else { 1 };
        let feedback = (self.0 ^ (self.0 >> tap)) & 1;
        self.0 = (self.0 >> 1) | (feedback << 14);
    }

    /// The channel outputs nothing while bit 0 is set.
    #[inline]
    pub fn muted(self) -> bool {
        self.0 & 1 == 1
    }
}

/// The volume envelope shared by the pulses and the noise [Env].
#[derive(Clone, Copy, Debug, Default)]
struct Envelope {
    start: bool,
    divider: u8,
    decay: u8,
    /// V: the constant volume, or the divider period.
    period: u8,
    looping: bool,
    constant: bool,
}

impl Envelope {
    /// The low six bits of $4000/$4004/$400C: --LC VVVV.
    fn write(&mut self, value: u8) {
        self.looping = value & 0x20 != 0;
        self.constant = value & 0x10 != 0;
        self.period = value & 0x0F;
    }

    /// A quarter-frame clock.
    fn clock(&mut self) {
        if self.start {
            self.start = false;
            self.decay = 15;
            self.divider = self.period;
        } else if self.divider == 0 {
            self.divider = self.period;
            if self.decay > 0 {
                self.decay -= 1;
            } else if self.looping {
                self.decay = 15;
            }
        } else {
            self.divider -= 1;
        }
    }

    fn volume(&self) -> u8 {
        if self.constant {
            self.period
        } else {
            self.decay
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pulse {
    /// Pulse 1 negates its sweep with the ones' complement, Pulse 2 with the two's
    /// [Pulse].
    ones_complement: bool,
    enabled: bool,
    duty: u8,
    halt: bool,
    envelope: Envelope,
    length: u8,
    period: u16,
    sweep_enabled: bool,
    sweep_period: u8,
    sweep_negate: bool,
    sweep_shift: u8,
    sweep_divider: u8,
    sweep_reload: bool,
    /// The sequencer step, 0..8, in output order ($4003 sets it to 0).
    step: u8,
    /// When the current step ends (CPU cycles).
    next: f64,
    /// Departures: a fraction added to the timer period, and a continuous duty.
    fine: f64,
    width: Option<f32>,
    /// With a continuous duty: whether the wave is high now, and when it falls.
    high: bool,
    edge: Option<f64>,
}

impl Pulse {
    fn new(ones_complement: bool) -> Self {
        Self {
            ones_complement,
            enabled: false,
            duty: 0,
            halt: false,
            envelope: Envelope::default(),
            length: 0,
            period: 0,
            sweep_enabled: false,
            sweep_period: 0,
            sweep_negate: false,
            sweep_shift: 0,
            sweep_divider: 0,
            sweep_reload: false,
            step: 0,
            next: 0.0,
            fine: 0.0,
            width: None,
            high: false,
            edge: None,
        }
    }

    /// CPU cycles per sequencer step. The timer counts APU cycles (two CPU cycles), so
    /// a whole wave takes 16·(t + 1) [Pulse].
    fn step_cycles(&self) -> f64 {
        2.0 * (self.period as f64 + 1.0 + self.fine)
    }

    /// The period the sweep would set [Pulse]: t ± (t >> S), and in the negative
    /// direction one less on Pulse 1. Clamped at 0.
    fn sweep_target(&self) -> i32 {
        let t = self.period as i32;
        let change = t >> self.sweep_shift;
        if self.sweep_negate {
            (t - change - i32::from(self.ones_complement)).max(0)
        } else {
            t + change
        }
    }

    /// Silenced by a period under 8, or a sweep target past $7FF, whether the sweep is
    /// enabled or not [Pulse].
    fn muted(&self) -> bool {
        self.period < 8 || self.sweep_target() > 0x7FF
    }

    fn level(&self) -> f32 {
        if self.length == 0 || self.muted() {
            return 0.0;
        }
        let high = match self.width {
            Some(_) => self.high,
            None => DUTY[self.duty as usize][self.step as usize] == 1,
        };
        if high {
            self.envelope.volume() as f32
        } else {
            0.0
        }
    }

    /// For a continuous duty: the wave is high from step 1 for `8·width` steps, the
    /// same place the chip's 12.5/25/50 % waves start. Returns (step, fraction) of the
    /// falling edge.
    fn falling(width: f32) -> (u8, f64) {
        let end = 1.0 + 8.0 * width.clamp(0.03, 0.97) as f64;
        let step = end.floor();
        ((step as u8) % 8, end - step)
    }

    /// Called when step `self.step` begins at `start`.
    fn enter_step(&mut self, start: f64) {
        if let Some(width) = self.width {
            let (fall_step, fraction) = Self::falling(width);
            if self.step == 1 {
                self.high = true;
            }
            if self.step == fall_step {
                if fraction <= 0.0 {
                    self.high = false;
                } else {
                    self.edge = Some(start + fraction * self.step_cycles());
                }
            }
        }
    }

    /// $4003/$4007 restarted the sequencer at `now`.
    fn restart(&mut self, now: f64) {
        self.step = 0;
        if let Some(width) = self.width {
            // At step 0 the wave is high only if it wraps past the end of the cycle.
            self.high = Self::falling(width).0 == 0;
            self.edge = None;
        }
        self.enter_step(now);
    }

    fn timer(&mut self) {
        let start = self.next;
        self.step = (self.step + 1) % 8;
        self.next = start + self.step_cycles();
        self.enter_step(start);
    }

    /// True while nothing the sequencer does can be heard.
    fn silent(&self) -> bool {
        self.length == 0 || self.muted() || self.envelope.volume() == 0
    }

    /// The next time this pulse changes its level by itself (none while silent).
    fn next_event(&self) -> f64 {
        if self.silent() {
            f64::INFINITY
        } else {
            self.next.min(self.edge.unwrap_or(f64::INFINITY))
        }
    }

    /// Brings the sequencer up to `at`. While silent, in one jump rather than one
    /// step at a time (at period 0 it steps every 2 cycles).
    fn advance_to(&mut self, at: f64) {
        if self.next <= at && self.silent() {
            let len = self.step_cycles();
            let k = ((at - self.next) / len).floor() + 1.0;
            self.step = ((self.step as f64 + k) % 8.0) as u8;
            self.next += k * len;
            if let Some(width) = self.width {
                // Where in the wave we are now, to set the level and the next edge.
                let start = self.next - len;
                let (fall_step, fraction) = Self::falling(width);
                let position = self.step as f64 + (at - start) / len;
                let end = fall_step as f64 + fraction;
                let end = if end < 1.0 { end + 8.0 } else { end };
                let unwrapped = if position < 1.0 {
                    position + 8.0
                } else {
                    position
                };
                self.high = unwrapped < end;
                self.edge = (self.step == fall_step && fraction > 0.0 && self.high)
                    .then_some(start + fraction * len);
            }
        }
        while self.next <= at {
            self.timer();
        }
        if self.edge.is_some_and(|e| e <= at) {
            self.edge = None;
            self.high = false;
        }
    }

    fn clock_length(&mut self) {
        if !self.halt && self.length > 0 {
            self.length -= 1;
        }
    }

    /// A half-frame clock of the sweep [Pulse].
    fn clock_sweep(&mut self) {
        if self.sweep_divider == 0 && self.sweep_enabled && self.sweep_shift > 0 && !self.muted() {
            self.period = self.sweep_target() as u16;
        }
        if self.sweep_divider == 0 || self.sweep_reload {
            self.sweep_divider = self.sweep_period;
            self.sweep_reload = false;
        } else {
            self.sweep_divider -= 1;
        }
    }

    fn write(&mut self, register: u16, value: u8, now: f64) {
        match register {
            0 => {
                self.duty = value >> 6;
                self.halt = value & 0x20 != 0;
                self.envelope.write(value);
            }
            1 => {
                self.sweep_enabled = value & 0x80 != 0;
                self.sweep_period = (value >> 4) & 7;
                self.sweep_negate = value & 0x08 != 0;
                self.sweep_shift = value & 7;
                self.sweep_reload = true;
            }
            2 => self.period = (self.period & 0x700) | value as u16,
            _ => {
                self.period = (self.period & 0xFF) | ((value as u16 & 7) << 8);
                if self.enabled {
                    self.length = LENGTHS[(value >> 3) as usize];
                }
                self.envelope.start = true;
                // "the sequencer is immediately restarted at the first value of the
                // current sequence" [Pulse]: the timer itself runs on.
                self.restart(now);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Triangle {
    enabled: bool,
    /// The control flag: halts the length counter and keeps the linear counter
    /// reloading [Tri].
    control: bool,
    reload_value: u8,
    reload: bool,
    linear: u8,
    length: u8,
    period: u16,
    step: u8,
    /// When the timer next steps the sequencer, while it runs.
    next: Option<f64>,
    fine: f64,
}

impl Triangle {
    fn new() -> Self {
        Self {
            enabled: false,
            control: false,
            reload_value: 0,
            reload: false,
            linear: 0,
            length: 0,
            period: 0,
            step: 0,
            next: None,
            fine: 0.0,
        }
    }

    /// The timer counts CPU cycles: one step per t + 1, a wave per 32·(t + 1) [Tri].
    fn step_cycles(&self) -> f64 {
        self.period as f64 + 1.0 + self.fine
    }

    fn running(&self) -> bool {
        self.linear > 0 && self.length > 0
    }

    /// The level. Halted, it holds its last value rather than 0 [Tri]. At periods 0
    /// and 1 the chip steps at 55.9 kHz or more, which a host can't sample. Its mean,
    /// 7.5, stands in for it.
    fn level(&self) -> f32 {
        if self.period < 2 && self.running() {
            7.5
        } else {
            TRIANGLE[self.step as usize] as f32
        }
    }

    /// Starts or stops the timer's events after anything that changes `running`.
    /// While halted the sequencer doesn't move, so no events are needed. When it
    /// resumes, the timer restarts from a full period: the chip's timer phase
    /// at that moment is lost (under one step, inaudible in levels).
    fn schedule(&mut self, now: f64) {
        let runs = self.running() && self.period >= 2;
        match (runs, self.next) {
            (true, None) => self.next = Some(now + self.step_cycles()),
            (false, Some(_)) => self.next = None,
            _ => {}
        }
    }

    fn timer(&mut self) {
        if let Some(at) = self.next {
            self.step = (self.step + 1) % 32;
            self.next = Some(at + self.step_cycles());
        }
    }

    fn clock_linear(&mut self) {
        if self.reload {
            self.linear = self.reload_value;
        } else if self.linear > 0 {
            self.linear -= 1;
        }
        if !self.control {
            self.reload = false;
        }
    }

    fn clock_length(&mut self) {
        if !self.control && self.length > 0 {
            self.length -= 1;
        }
    }

    fn write(&mut self, register: u16, value: u8) {
        match register {
            8 => {
                self.control = value & 0x80 != 0;
                self.reload_value = value & 0x7F;
            }
            0xA => self.period = (self.period & 0x700) | value as u16,
            0xB => {
                self.period = (self.period & 0xFF) | ((value as u16 & 7) << 8);
                if self.enabled {
                    self.length = LENGTHS[(value >> 3) as usize];
                }
                self.reload = true;
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Noise {
    enabled: bool,
    halt: bool,
    envelope: Envelope,
    length: u8,
    short: bool,
    period: u8,
    lfsr: Lfsr,
    next: f64,
}

impl Noise {
    fn new() -> Self {
        Self {
            enabled: false,
            halt: false,
            envelope: Envelope::default(),
            length: 0,
            short: false,
            period: 0,
            lfsr: Lfsr::POWER_UP,
            next: 0.0,
        }
    }

    fn level(&self) -> f32 {
        if self.length == 0 || self.lfsr.muted() {
            0.0
        } else {
            self.envelope.volume() as f32
        }
    }

    fn timer(&mut self) {
        self.lfsr.clock(self.short);
        self.next += NOISE_PERIODS[self.period as usize] as f64;
    }

    fn silent(&self) -> bool {
        self.length == 0 || self.envelope.volume() == 0
    }

    /// The next time the noise may change its level (none while silent: its register
    /// still runs, in [`Noise::advance_to`], but nothing can be heard).
    fn next_event(&self) -> f64 {
        if self.silent() {
            f64::INFINITY
        } else {
            self.next
        }
    }

    fn advance_to(&mut self, at: f64) {
        while self.next <= at {
            self.timer();
        }
    }

    fn clock_length(&mut self) {
        if !self.halt && self.length > 0 {
            self.length -= 1;
        }
    }

    fn write(&mut self, register: u16, value: u8) {
        match register {
            0xC => {
                self.halt = value & 0x20 != 0;
                self.envelope.write(value);
            }
            0xE => {
                self.short = value & 0x80 != 0;
                self.period = value & 0x0F;
            }
            0xF => {
                if self.enabled {
                    self.length = LENGTHS[(value >> 3) as usize];
                }
                self.envelope.start = true;
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct FrameCounter {
    five_step: bool,
    /// When the running sequence started, and which step comes next.
    start: f64,
    index: usize,
}

impl FrameCounter {
    fn steps(&self) -> &'static [(f64, u8)] {
        if self.five_step {
            &FIVE_STEP
        } else {
            &FOUR_STEP
        }
    }

    fn next(&self) -> f64 {
        self.start + self.steps()[self.index].0
    }

    /// Moves past the step that is due and returns what it clocks.
    fn advance(&mut self) -> u8 {
        let flags = self.steps()[self.index].1;
        self.index += 1;
        if self.index == self.steps().len() {
            self.index = 0;
            self.start += if self.five_step {
                FIVE_STEP_PERIOD
            } else {
                FOUR_STEP_PERIOD
            };
        }
        flags
    }
}

/// The four channel levels: Pulse 1, Pulse 2, Triangle, Noise, each 0..=15 (the
/// triangle's 7.5 stands for its ultrasonic mean).
pub type Levels = [f32; 4];

/// One 2A03's sound channels. See the module documentation.
#[derive(Clone, Debug)]
pub struct Apu {
    now: f64,
    pulses: [Pulse; 2],
    triangle: Triangle,
    noise: Noise,
    frame: FrameCounter,
    reported: Option<Levels>,
    /// Something was written since the levels were last reported.
    dirty: bool,
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

impl Apu {
    /// A chip at power-up, at cycle 0: every channel disabled and the noise register
    /// at 1.
    pub fn new() -> Self {
        Self {
            now: 0.0,
            pulses: [Pulse::new(true), Pulse::new(false)],
            triangle: Triangle::new(),
            noise: Noise::new(),
            frame: FrameCounter {
                five_step: false,
                start: 0.0,
                index: 0,
            },
            reported: None,
            dirty: true,
        }
    }

    /// The current time, in CPU cycles.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The four channel levels right now.
    pub fn levels(&self) -> Levels {
        [
            self.pulses[0].level(),
            self.pulses[1].level(),
            self.triangle.level(),
            self.noise.level(),
        ]
    }

    /// Each channel's volume right now (0..=15), whatever its waveform is doing: 0
    /// while a channel is silenced (length counter out, a muted pulse), and for the
    /// triangle, which has no volume, 15 while it runs.
    pub fn volumes(&self) -> Levels {
        let pulse = |p: &Pulse| {
            if p.length == 0 || p.muted() {
                0.0
            } else {
                p.envelope.volume() as f32
            }
        };
        [
            pulse(&self.pulses[0]),
            pulse(&self.pulses[1]),
            if self.triangle.running() { 15.0 } else { 0.0 },
            if self.noise.length == 0 {
                0.0
            } else {
                self.noise.envelope.volume() as f32
            },
        ]
    }

    /// A pulse's or the triangle's 11-bit timer period, as the chip holds it now (the
    /// sweep may have moved a pulse's).
    pub fn period(&self, channel: usize) -> u16 {
        match channel {
            0 | 1 => self.pulses[channel].period,
            _ => self.triangle.period,
        }
    }

    /// Writes `value` to `address` ($4000–$4017) at the current time.
    pub fn write(&mut self, address: u16, value: u8) {
        let now = self.now;
        self.dirty = true;
        match address {
            0x4000..=0x4003 => self.pulses[0].write(address - 0x4000, value, now),
            0x4004..=0x4007 => self.pulses[1].write(address - 0x4004, value, now),
            0x4008..=0x400B => self.triangle.write(address - 0x4000, value),
            0x400C..=0x400F => self.noise.write(address - 0x4000, value),
            0x4015 => {
                // Enables; disabling a channel clears its length counter [APU].
                self.pulses[0].enabled = value & 1 != 0;
                self.pulses[1].enabled = value & 2 != 0;
                self.triangle.enabled = value & 4 != 0;
                self.noise.enabled = value & 8 != 0;
                for p in self.pulses.iter_mut() {
                    if !p.enabled {
                        p.length = 0;
                    }
                }
                if !self.triangle.enabled {
                    self.triangle.length = 0;
                }
                if !self.noise.enabled {
                    self.noise.length = 0;
                }
            }
            0x4017 => {
                // A new sequence starts; the 5-step mode clocks everything at once
                // [Frame].
                self.frame = FrameCounter {
                    five_step: value & 0x80 != 0,
                    start: now,
                    index: 0,
                };
                if self.frame.five_step {
                    self.clock_frame(QUARTER | HALF);
                }
            }
            _ => {}
        }
        self.triangle.schedule(now);
    }

    /// Departure: a fraction of a cycle added to a timer period (channel 0, 1: the
    /// pulses, 2: the triangle). 0 is the chip.
    pub fn set_fine(&mut self, channel: usize, fraction: f64) {
        match channel {
            0 | 1 => self.pulses[channel].fine = fraction,
            _ => self.triangle.fine = fraction,
        }
    }

    /// Departure: sets a pulse's or the triangle's timer period directly, with a
    /// fraction. A register write of the high bits would restart the pulse's
    /// sequencer; this doesn't, so a pitch can move continuously.
    pub fn set_period(&mut self, channel: usize, period: u16, fraction: f64) {
        let period = period.min(0x7FF);
        self.dirty = true;
        match channel {
            0 | 1 => {
                self.pulses[channel].period = period;
                self.pulses[channel].fine = fraction;
            }
            _ => {
                self.triangle.period = period;
                self.triangle.fine = fraction;
                self.triangle.schedule(self.now);
            }
        }
    }

    /// Departure: a continuous duty (0.03..0.97) for a pulse, or `None` for the chip's
    /// four. Takes effect at the pulse's next step.
    pub fn set_width(&mut self, pulse: usize, width: Option<f32>) {
        self.dirty = true;
        let p = &mut self.pulses[pulse];
        if p.width.is_none() && width.is_some() {
            // Entering the continuous mode: start from what the duty wave shows now.
            p.high = DUTY[p.duty as usize][p.step as usize] == 1;
            p.edge = None;
        }
        p.width = width;
    }

    fn clock_frame(&mut self, flags: u8) {
        if flags & QUARTER != 0 {
            self.pulses[0].envelope.clock();
            self.pulses[1].envelope.clock();
            self.noise.envelope.clock();
            self.triangle.clock_linear();
        }
        if flags & HALF != 0 {
            for p in self.pulses.iter_mut() {
                p.clock_length();
                p.clock_sweep();
            }
            self.triangle.clock_length();
            self.noise.clock_length();
        }
    }

    /// Runs the chip up to `until` (CPU cycles). For every change of the levels,
    /// `changed(time, levels)` is called, in time order: first for anything the
    /// writes since the last run changed (at the current time), then for each event.
    pub fn run(&mut self, until: f64, mut changed: impl FnMut(f64, Levels)) {
        if self.dirty {
            self.dirty = false;
            self.report(&mut changed);
        }
        loop {
            // The earliest audible event due before `until`.
            let candidates = [
                self.pulses[0].next_event(),
                self.pulses[1].next_event(),
                self.triangle.next.unwrap_or(f64::INFINITY),
                self.noise.next_event(),
                self.frame.next(),
            ];
            let at = candidates.into_iter().fold(until, f64::min);
            if at >= until {
                break;
            }
            // The noise can clock 447,443 times a second. While nothing else is due,
            // clock it in a tight loop and report only the changes of its level: the
            // other three levels can't move until `others`.
            let others = candidates[..3]
                .iter()
                .copied()
                .chain([candidates[4], until])
                .fold(f64::INFINITY, f64::min);
            if candidates[3] < others && self.noise.next > self.now {
                self.noise_burst(others, &mut changed);
                continue;
            }
            // Never step backwards (an event time can fall behind a write).
            let at = at.max(self.now);
            self.advance_to(at);
            while self.frame.next() <= at {
                let flags = self.frame.advance();
                self.clock_frame(flags);
            }
            self.triangle.schedule(at);
            self.report(&mut changed);
        }
        self.advance_to(until.max(self.now));
        self.now = self.now.max(until);
    }

    /// Clocks the (audible) noise up to `until` while the other channels hold still.
    fn noise_burst(&mut self, until: f64, changed: &mut impl FnMut(f64, Levels)) {
        let mut levels = self.reported.unwrap_or_else(|| self.levels());
        let volume = self.noise.envelope.volume() as f32;
        let step = NOISE_PERIODS[self.noise.period as usize] as f64;
        let short = self.noise.short;
        while self.noise.next < until {
            let t = self.noise.next;
            self.noise.lfsr.clock(short);
            self.noise.next = t + step;
            let level = if self.noise.lfsr.muted() { 0.0 } else { volume };
            if level != levels[3] {
                levels[3] = level;
                self.now = t;
                self.reported = Some(levels);
                changed(t, levels);
            }
        }
    }

    /// Every channel's timers up to `at`.
    fn advance_to(&mut self, at: f64) {
        self.now = at;
        for p in self.pulses.iter_mut() {
            p.advance_to(at);
        }
        while self.triangle.next.is_some_and(|t| t <= at) {
            self.triangle.timer();
        }
        self.noise.advance_to(at);
    }

    fn report(&mut self, changed: &mut impl FnMut(f64, Levels)) {
        let levels = self.levels();
        if self.reported != Some(levels) {
            self.reported = Some(levels);
            changed(self.now, levels);
        }
    }
}

/// The 2A03's non-linear mixer: the analog output for the four channel levels (DMC 0),
/// 0..0.632 [Mixer: <https://www.nesdev.org/wiki/APU_Mixer>].
///
/// pulse_out = 95.88 / (8128 / (p1 + p2) + 100)
/// tnd_out = 159.79 / (1 / (t / 8227 + n / 12241 + d / 22638) + 100)
///
/// A group whose inputs are all 0 outputs 0.
#[inline]
pub fn mix(levels: Levels) -> f32 {
    pulse_out(levels[0] + levels[1]) + tnd_out(levels[2], levels[3])
}

#[inline]
pub fn pulse_out(pulses: f32) -> f32 {
    if pulses <= 0.0 {
        0.0
    } else {
        95.88 / (8128.0 / pulses + 100.0)
    }
}

#[inline]
pub fn tnd_out(triangle: f32, noise: f32) -> f32 {
    let sum = triangle / 8227.0 + noise / 12241.0;
    if sum <= 0.0 {
        0.0
    } else {
        159.79 / (1.0 / sum + 100.0)
    }
}

/// [`pulse_out`] for every whole sum of the two pulses (0..=30), computed at compile
/// time: the mixer's lookup table [Mixer].
pub const PULSE_TABLE: [f32; 31] = {
    let mut table = [0.0; 31];
    let mut n = 1;
    while n < 31 {
        table[n] = 95.88 / (8128.0 / n as f32 + 100.0);
        n += 1;
    }
    table
};

/// [`tnd_out`] for every whole triangle (0..=15) and noise (0..=15) level, at
/// index triangle·16 + noise.
pub const TND_TABLE: [f32; 256] = {
    let mut table = [0.0; 256];
    let mut i = 1;
    while i < 256 {
        let sum = (i / 16) as f32 / 8227.0 + (i % 16) as f32 / 12241.0;
        table[i] = 159.79 / (1.0 / sum + 100.0);
        i += 1;
    }
    table
};

/// The mixer's linear approximation [Mixer]: a departure that removes the channels'
/// interaction.
#[inline]
pub fn mix_linear(levels: Levels) -> f32 {
    0.00752 * (levels[0] + levels[1]) + 0.00851 * levels[2] + 0.00494 * levels[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first 18 states from the power-up value, worked out by hand from the
    /// feedback rule (long mode: bit 0 XOR bit 1 into bit 14, shift right).
    const LONG_BY_HAND: [u16; 18] = [
        0x0001, 0x4000, 0x2000, 0x1000, 0x0800, 0x0400, 0x0200, 0x0100, 0x0080, 0x0040, 0x0020,
        0x0010, 0x0008, 0x0004, 0x0002, 0x4001, 0x6000, 0x3000,
    ];

    #[test]
    fn lfsr_matches_the_hand_worked_sequence() {
        let mut lfsr = Lfsr::POWER_UP;
        for &expected in &LONG_BY_HAND {
            assert_eq!(lfsr.0, expected);
            lfsr.clock(false);
        }
    }

    fn cycle_length(start: u16, short: bool) -> usize {
        let mut lfsr = Lfsr(start);
        let mut n = 0;
        loop {
            lfsr.clock(short);
            n += 1;
            if lfsr.0 == start || n > 40_000 {
                return n;
            }
        }
    }

    #[test]
    fn long_mode_visits_every_nonzero_state_once_in_32767_steps() {
        let mut seen = vec![false; 1 << 15];
        let mut lfsr = Lfsr::POWER_UP;
        for _ in 0..32767 {
            assert!(!seen[lfsr.0 as usize], "state {:#06x} twice", lfsr.0);
            seen[lfsr.0 as usize] = true;
            lfsr.clock(false);
        }
        assert_eq!(lfsr, Lfsr::POWER_UP, "period 32767 [Noise]");
        assert!(!seen[0] && seen[1..].iter().all(|&s| s));
    }

    #[test]
    fn short_mode_cycles_are_93_or_31_steps() {
        // [Noise]: "randomly 93 or 31 steps long". Every non-zero state lies on one
        // cycle: 352 of 93 steps and a single one of 31 (352·93 + 31 = 32767).
        assert_eq!(cycle_length(1, true), 93);
        let mut seen = vec![false; 1 << 15];
        let (mut of_93, mut of_31) = (0, 0);
        for start in 1..(1u16 << 15) {
            if seen[start as usize] {
                continue;
            }
            let mut lfsr = Lfsr(start);
            let mut n = 0;
            loop {
                seen[lfsr.0 as usize] = true;
                lfsr.clock(true);
                n += 1;
                if lfsr.0 == start {
                    break;
                }
            }
            match n {
                93 => of_93 += 1,
                31 => of_31 += 1,
                other => panic!("a cycle of {other} from {start:#06x}"),
            }
        }
        assert_eq!((of_93, of_31), (352, 1));
    }

    #[test]
    fn noise_is_muted_while_bit_zero_is_set() {
        assert!(Lfsr(1).muted());
        assert!(!Lfsr(2).muted());
    }

    /// Collects every level change of `apu` up to `until`.
    fn changes(apu: &mut Apu, until: f64) -> Vec<(f64, Levels)> {
        let mut out = Vec::new();
        apu.run(until, |t, l| out.push((t, l)));
        out
    }

    #[test]
    fn a_pulse_plays_its_duty_at_the_right_period() {
        for (duty, wave) in DUTY.iter().enumerate() {
            let mut apu = Apu::new();
            apu.write(0x4015, 0x01);
            apu.write(0x4000, (duty as u8) << 6 | 0x30 | 15); // halt, constant 15
            apu.write(0x4002, 99); // t = 99: one step every 200 cycles
            apu.run(1000.0, |_, _| {});
            apu.write(0x4003, 0); // step 0 now; the timer runs on in its own phase
            let mut steps = Vec::new();
            let boundary = apu.pulses[0].next;
            // Sample each of 16 steps half way: step k lies before boundary + 200·k.
            for k in 0..16 {
                let at = boundary + 200.0 * k as f64 - 100.0;
                apu.run(at, |_, _| {});
                steps.push(apu.levels()[0]);
            }
            for (k, level) in steps.iter().enumerate() {
                let expected = 15.0 * wave[k % 8] as f32;
                assert_eq!(*level, expected, "duty {duty} step {k}");
            }
        }
    }

    #[test]
    fn a_pulse_under_period_8_or_with_an_overflowing_sweep_target_is_silent() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0xB0 | 15);
        apu.write(0x4002, 7);
        apu.write(0x4003, 0);
        apu.run(1000.0, |_, _| {});
        assert!(changes(&mut apu, 5000.0).iter().all(|(_, l)| l[0] == 0.0));
        // t = $600, shift 1: target $900 > $7FF mutes it, even with the sweep off.
        apu.write(0x4002, 0x00);
        apu.write(0x4003, 0x06);
        apu.write(0x4001, 0x01);
        assert_eq!(apu.levels()[0], 0.0);
        apu.write(0x4001, 0x00); // shift 0: target = 2t > $7FF still
        assert_eq!(apu.levels()[0], 0.0);
        apu.write(0x4003, 0x03); // t = $300: target $600 is fine
        let now = apu.now();
        apu.run(now + 2000.0, |_, _| {});
        let heard = changes(&mut apu, now + 32000.0);
        assert!(heard.iter().any(|(_, l)| l[0] == 15.0));
    }

    #[test]
    fn sweep_negates_differ_between_the_pulses() {
        let mut apu = Apu::new();
        for p in [0usize, 1] {
            apu.pulses[p].period = 20;
            apu.pulses[p].sweep_negate = true;
            apu.pulses[p].sweep_shift = 0;
        }
        // [Pulse]: "Making 20 negative produces a change amount of −21" on Pulse 1
        // and −20 on Pulse 2; both clamp at 0.
        assert_eq!(apu.pulses[0].sweep_target(), 0);
        assert_eq!(apu.pulses[1].sweep_target(), 0);
        for p in [0usize, 1] {
            apu.pulses[p].period = 100;
            apu.pulses[p].sweep_shift = 1;
        }
        assert_eq!(apu.pulses[0].sweep_target(), 100 - 50 - 1);
        assert_eq!(apu.pulses[1].sweep_target(), 100 - 50);
    }

    #[test]
    fn the_sweep_moves_the_period_on_half_frames() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0xB0 | 15);
        apu.write(0x4002, 0x00);
        apu.write(0x4003, 0x02); // t = $200
        apu.write(0x4001, 0x80 | 0x08 | 2); // on, period 0, down by t >> 2
        let mut t = 0x200;
        // Half frames at 14913 and 29829 (4-step mode, from power-up at 0).
        for at in [14913.0, 29829.0] {
            apu.run(at + 1.0, |_, _| {});
            t = t - (t >> 2) - 1;
            assert_eq!(apu.period(0), t);
        }
    }

    #[test]
    fn the_triangle_steps_through_its_32_levels() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x04);
        apu.write(0x4008, 0xFF); // control on, reload 127
        apu.write(0x400A, 49); // t = 49: a step every 50 cycles
        apu.write(0x400B, 0);
        // The linear counter loads at the first quarter frame (cycle 7457).
        apu.run(7458.0, |_, _| {});
        assert!(apu.triangle.running());
        let boundary = apu.triangle.next.unwrap();
        let first = apu.triangle.step as usize;
        for k in 0..64 {
            apu.run(boundary + 50.0 * k as f64 - 25.0, |_, _| {});
            assert_eq!(
                apu.levels()[2],
                TRIANGLE[(first + k) % 32] as f32,
                "step {k}"
            );
        }
    }

    #[test]
    fn the_triangle_halts_on_its_last_value_when_the_linear_counter_runs_out() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x04);
        apu.write(0x4008, 0x02); // control off, reload 2: two quarter frames
        apu.write(0x400A, 30);
        apu.write(0x400B, 0);
        apu.run(30_000.0, |_, _| {});
        assert!(!apu.triangle.running());
        let held = apu.levels()[2];
        assert!(changes(&mut apu, 60_000.0).is_empty());
        assert_eq!(apu.levels()[2], held);
    }

    #[test]
    fn the_noise_steps_its_register_at_the_table_period() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x08);
        apu.write(0x400C, 0x30 | 9);
        apu.write(0x400E, 3); // 32 cycles
        apu.write(0x400F, 0);
        apu.run(1000.0, |_, _| {});
        let mut reference = apu.noise.lfsr;
        let boundary = apu.noise.next;
        for k in 0..200 {
            apu.run(boundary + 32.0 * k as f64 + 1.0, |_, _| {});
            reference.clock(false);
            assert_eq!(apu.noise.lfsr, reference);
            let expected = if reference.muted() { 0.0 } else { 9.0 };
            assert_eq!(apu.levels()[3], expected);
        }
    }

    #[test]
    fn the_hardware_envelope_decays_once_per_v_plus_1_quarter_frames() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0x80 | 0x20 | 1); // halt, envelope, V = 1
        apu.write(0x4002, 100);
        apu.write(0x4003, 0);
        // First quarter frame: start flag → decay 15. Then 1 step per 2 quarters.
        let quarters = [7457.0, 14913.0, 22371.0, 29829.0, 29830.0 + 7457.0];
        let mut decays = Vec::new();
        for q in quarters {
            apu.run(q + 1.0, |_, _| {});
            decays.push(apu.pulses[0].envelope.decay);
        }
        assert_eq!(decays, vec![15, 15, 14, 14, 13]);
    }

    #[test]
    fn the_length_counter_silences_a_channel() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0x80 | 0x10 | 15); // no halt
        apu.write(0x4002, 100);
        apu.write(0x4003, 0x18); // index 3: length 2
        assert_eq!(apu.pulses[0].length, 2);
        apu.run(29829.0 + 1.0, |_, _| {});
        assert_eq!(apu.pulses[0].length, 0);
        assert!(changes(&mut apu, 60_000.0).iter().all(|(_, l)| l[0] == 0.0));
    }

    #[test]
    fn writing_4003_restarts_the_sequencer_and_the_continuous_width_holds() {
        let mut apu = Apu::new();
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0x80 | 0x30 | 15);
        apu.write(0x4002, 99);
        apu.write(0x4003, 0);
        apu.set_width(0, Some(0.3));
        apu.write(0x4003, 0);
        let start = apu.now();
        let mut high = 0.0;
        let cycle = 1600.0;
        // Count the time spent high over 10 cycles.
        let mut last = (start, apu.levels()[0]);
        apu.run(start + 10.0 * cycle, |t, l| {
            if last.1 > 0.0 {
                high += t - last.0;
            }
            last = (t, l[0]);
        });
        if last.1 > 0.0 {
            high += start + 10.0 * cycle - last.0;
        }
        let duty = high / (10.0 * cycle);
        assert!((duty - 0.3).abs() < 0.01, "{duty}");
    }

    #[test]
    fn the_tables_match_the_formulas() {
        for (n, &value) in PULSE_TABLE.iter().enumerate() {
            assert!((value - pulse_out(n as f32)).abs() < 1e-7);
        }
        for (i, &value) in TND_TABLE.iter().enumerate() {
            let (t, n) = ((i / 16) as f32, (i % 16) as f32);
            assert!((value - tnd_out(t, n)).abs() < 1e-7);
        }
    }

    #[test]
    fn the_mixer_matches_the_formulas() {
        assert_eq!(mix([0.0; 4]), 0.0);
        let p = mix([15.0, 15.0, 0.0, 0.0]);
        assert!((p - 95.88 / (8128.0 / 30.0 + 100.0)).abs() < 1e-6);
        // Non-linear: two pulses are less than twice one.
        assert!(p < 2.0 * mix([15.0, 0.0, 0.0, 0.0]));
        // Everything at 15 (DMC at 0): 0.2585 + 0.3733.
        let full = mix([15.0, 15.0, 15.0, 15.0]);
        assert!((full - 0.6318).abs() < 1e-3, "{full}");
    }
}
