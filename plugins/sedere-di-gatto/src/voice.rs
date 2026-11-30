//! One voice, at twice the host sample rate.
//!
//! ```text
//!  unison stack (1..16 saws/pulses) + sub ─► equal-power spread ─► 4-pole ladder (L, R) ─► VCA ─► + into the mix
//!        ▲ pitch, PWM                        ▲ cutoff                ▲
//!       LFO ─────────────────────────────────┤                       │
//!       filter ADSR ─────────────────────────┘          amp ADSR ────┘
//! ```
//!
//! A voice renders in control chunks (see `lib.rs`): pitch, gains and filter settings
//! are worked out once per chunk, and the filter coefficients glide linearly across
//! it, so a fast envelope sweeps the cutoff smoothly. The filter envelope steps once
//! per chunk too (its curve is set up at the control rate), since the cutoff only
//! moves at that rate anyway; the amp envelope runs per sample.

use crate::supersaw::{MAX_UNISON, Stack};
use nxs_dsp::blep::BlepPhase;
use nxs_dsp::ladder::{Ladder, LadderCoefficients};
use nxs_dsp::lfo::{Lfo, Onset, Shape};
use nxs_dsp::{Adsr, Envelope, Noise, midi_to_hz};

/// The oscillator section's level: a full-velocity saw at ±0.22 is about −18 dBFS
/// RMS, which leaves room for six voices before the output nears full scale.
pub const OSC_LEVEL: f32 = 0.22;
/// How far the LFO can move the cutoff at LFO Filter 1, in octaves either way.
pub const LFO_OCTAVES: f32 = 3.0;
/// The VCA's slew: two one-pole stages of this time constant smooth the gain, as an
/// analog VCA's limited slew rate does. Without them the 1 ms minimum attack ticks on
/// a dark sound.
pub const VCA_SLEW_SECONDS: f32 = 0.0003;
/// A stolen voice fades out over this time while the new note starts.
pub const STEAL_FADE_SECONDS: f32 = 0.005;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OscMode {
    Saw,
    Pulse,
    SawPulse,
    Supersaw,
}

impl OscMode {
    pub fn from_param(value: f32) -> Self {
        match value.round() as i32 {
            0 => OscMode::Saw,
            1 => OscMode::Pulse,
            2 => OscMode::SawPulse,
            _ => OscMode::Supersaw,
        }
    }
}

/// Everything a voice needs for one control chunk, shared by all voices.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// The rate the voice runs at (twice the host's).
    pub sample_rate: f32,
    /// Voice-rate samples per control chunk.
    pub chunk: usize,
    /// The VCA slew's one-pole coefficient.
    pub vca_slew: f32,
    pub mode: OscMode,
    /// Pulse width as the high part of the cycle, 0.5..0.97, before PWM.
    pub pulse_width: f32,
    /// The LFO and how far it moves each destination.
    pub lfo: LfoDrive,
    pub sub: f32,
    /// Szabo's detune amount (already through his curve).
    pub detune: f32,
    /// Detune knob, for the width rule.
    pub detune_knob: f32,
    /// The unison stack's offsets, pans and levels.
    pub stack: Stack,
    pub spread: f32,
    pub cutoff: f32,
    pub feedback: f32,
    /// How far the filter envelope moves the cutoff at its peak, in octaves.
    pub env_range: f32,
    /// The filter envelope's curve, as steps per control chunk.
    pub filter_adsr: Adsr,
    pub key_track: f32,
    pub velocity: f32,
}

/// The LFO, as the voices need it each control chunk.
#[derive(Clone, Copy, Debug, Default)]
pub struct LfoDrive {
    /// Cycles per second, and the length of a control chunk in seconds.
    pub hz: f32,
    pub chunk_seconds: f32,
    /// Restart on every note (each voice runs its own phase), or follow `phase`, the
    /// one free-running LFO all voices share.
    pub retrigger: bool,
    pub phase: f32,
    /// The shared LFO's raw value now (−1..1), for voices that follow it.
    pub shared: f32,
    pub shape: Shape,
    /// Start phase in cycles, and output 0..1 instead of −1..1.
    pub offset: f32,
    pub unipolar: bool,
    /// The one-pole smoothing coefficient per chunk (1 = none).
    pub smoothing: f32,
    /// Seconds after note-on before the LFO starts, and from then to full depth.
    pub delay: f32,
    pub fade: f32,
    /// At the LFO's peak: pitch offset (octaves), cutoff offset (octaves), and how far
    /// PWM moves the width towards its narrowest (0..1).
    pub vibrato: f32,
    pub cutoff: f32,
    pub pwm: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Voice {
    pub key: u8,
    velocity: u8,
    /// When the note started, for choosing which voice to steal.
    pub started: u64,
    /// The stack, plus one phase at the note's own pitch for the sub when the stack has
    /// no centre oscillator (an even Unison).
    oscillators: [BlepPhase; MAX_UNISON + 1],
    envelope: Envelope,
    filter_envelope: Envelope,
    /// This voice's LFO phase (used with Retrigger), its delay and fade-in since
    /// note-on, the smoothed value, and what the LFO puts out for this voice now.
    lfo: Lfo,
    onset: Onset,
    lfo_smoothed: f32,
    pub lfo_now: f32,
    /// What the LFO and envelopes make of the knobs right now, for this voice: the
    /// cutoff in Hz and the pulse width (0.5..0.97). The UI shows them on the knobs.
    pub cutoff_now: f32,
    pub pulse_width_now: f32,
    filters: [Ladder; 2],
    /// The filter glides from `from` to `to` across each control chunk.
    from: LadderCoefficients,
    to: LadderCoefficients,
    /// Per-channel level of each oscillator, and how many oscillators sound.
    gains: [[f32; 2]; MAX_UNISON],
    count: usize,
    /// Which oscillator the sub follows.
    sub_source: usize,
    stereo: bool,
    velocity_gain: f32,
    /// Samples rendered so far in the current chunk, and the chunk length.
    position: usize,
    chunk: usize,
    /// Two-stage VCA slew.
    vca: [f32; 2],
    /// While fading out after a steal: the gain, and its step per sample.
    fade: Option<(f32, f32)>,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            key: 0,
            velocity: 0,
            started: 0,
            oscillators: [BlepPhase::default(); MAX_UNISON + 1],
            envelope: Envelope::default(),
            filter_envelope: Envelope::default(),
            lfo: Lfo::default(),
            onset: Onset::default(),
            lfo_smoothed: 0.0,
            lfo_now: 0.0,
            cutoff_now: 1000.0,
            pulse_width_now: 0.5,
            filters: [Ladder::default(); 2],
            from: LadderCoefficients::new(1000.0, 0.0, 96000.0),
            to: LadderCoefficients::new(1000.0, 0.0, 96000.0),
            gains: [[0.0; 2]; MAX_UNISON],
            count: 1,
            sub_source: 0,
            stereo: false,
            velocity_gain: 1.0,
            position: 0,
            chunk: 1,
            vca: [0.0; 2],
            fade: None,
        }
    }

    /// Starts a note from silence: fresh filter state and a random phase for every saw
    /// (Szabo §3.4: "Each note trigger produces a random value for the phase").
    pub fn start(
        &mut self,
        key: u8,
        velocity: u8,
        started: u64,
        noise: &mut Noise,
        settings: &Settings,
    ) {
        self.key = key;
        self.velocity = velocity;
        self.started = started;
        for osc in self.oscillators.iter_mut() {
            osc.set_phase(0.5 + 0.5 * noise.white());
        }
        self.envelope.reset();
        self.envelope.gate_on();
        self.filter_envelope.reset();
        self.filter_envelope.gate_on();
        // Each note gets its own sample & hold sequence.
        self.lfo = Lfo::seeded((started as u32).wrapping_mul(0x9E37_79B9) ^ key as u32);
        self.onset.reset();
        self.lfo_smoothed = self.lfo_raw(settings);
        self.filters = [Ladder::default(); 2];
        self.vca = [0.0; 2];
        self.fade = None;
        // The filter starts where the envelope starts, without a glide.
        self.prepare(settings);
        self.from = self.to;
    }

    pub fn release(&mut self) {
        self.envelope.gate_off();
        self.filter_envelope.gate_off();
    }

    /// Fades the voice out quickly (it has been stolen; the new note plays elsewhere).
    pub fn fade_out(&mut self, sample_rate: f32) {
        self.fade = Some((1.0, 1.0 / (STEAL_FADE_SECONDS * sample_rate)));
    }

    /// True while the voice makes any sound: its envelope runs, or its VCA is still
    /// settling after the envelope ended (stopping then would cut the last of it).
    pub fn is_active(&self) -> bool {
        self.envelope.is_active() || self.vca[1] > 1e-7
    }

    pub fn is_gated(&self) -> bool {
        self.envelope.is_gated() && self.fade.is_none()
    }

    pub fn level(&self) -> f32 {
        self.envelope.level() * self.fade.map_or(1.0, |f| f.0)
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// The LFO's raw wave for this voice now, −1..1: its own (Retrigger) or the shared.
    fn lfo_raw(&self, s: &Settings) -> f32 {
        if s.lfo.retrigger {
            self.lfo.value(s.lfo.shape, s.lfo.offset)
        } else {
            s.lfo.shared
        }
    }

    /// The voice's LFO phase, as the UI shows it.
    pub fn lfo_phase(&self, s: &Settings) -> f32 {
        if s.lfo.retrigger {
            self.lfo.phase()
        } else {
            s.lfo.phase
        }
    }

    pub fn envelopes(&self) -> (&Envelope, &Envelope) {
        (&self.envelope, &self.filter_envelope)
    }

    fn target_coefficients(&mut self, s: &Settings, lfo: f32) -> LadderCoefficients {
        let octaves = s.env_range * self.filter_envelope.level()
            + s.key_track * (self.key as f32 - 60.0) / 12.0
            + s.lfo.cutoff * lfo;
        let cutoff = (s.cutoff * octaves.exp2()).clamp(20.0, 0.45 * s.sample_rate);
        self.cutoff_now = cutoff.min(20000.0);
        LadderCoefficients::new(cutoff, s.feedback, s.sample_rate)
    }

    /// Once per control chunk: pitch, levels, pan and where the filter heads. Doing this
    /// here rather than in `render` keeps a host that asks for one sample at a time from
    /// paying it on every call.
    pub fn prepare(&mut self, s: &Settings) {
        if s.lfo.retrigger {
            self.lfo.advance(s.lfo.hz, s.lfo.chunk_seconds);
        }
        self.onset.advance(s.lfo.chunk_seconds);
        // The LFO for this voice: smoothed, in its polarity, faded in after its delay.
        self.lfo_smoothed += (self.lfo_raw(s) - self.lfo_smoothed) * s.lfo.smoothing;
        let polarised = if s.lfo.unipolar {
            0.5 * (self.lfo_smoothed + 1.0)
        } else {
            self.lfo_smoothed
        };
        let lfo = polarised * self.onset.depth(s.lfo.delay, s.lfo.fade);
        self.lfo_now = lfo;
        // PWM sweeps from the knob's width towards the narrowest pulse (and back): a
        // bipolar LFO over the whole sweep, a unipolar one from the knob's width up.
        let sweep = if s.lfo.unipolar {
            lfo
        } else {
            0.5 * (1.0 + lfo)
        };
        self.pulse_width_now = s.pulse_width + (0.97 - s.pulse_width) * s.lfo.pwm * sweep;
        let f0 = midi_to_hz(self.key as f32) * (s.lfo.vibrato * lfo).exp2();
        let stack = &s.stack;
        let n = stack.count;
        let width = if n > 1 {
            crate::supersaw::width(
                f0 as f64,
                s.detune_knob as f64,
                s.spread as f64,
                stack.closest_gap as f64,
            ) as f32
        } else {
            0.0
        };
        self.stereo = width > 0.0;
        // Equal-power panning (√2·cos, √2·sin), so an oscillator in the centre sits at
        // its level in both channels.
        for i in 0..n {
            let osc = &mut self.oscillators[i];
            osc.set_frequency(f0 * (1.0 + stack.offsets[i] * s.detune), s.sample_rate);
            let angle = core::f32::consts::FRAC_PI_4 * (1.0 + stack.pans[i] * width);
            let level = stack.levels[i] * core::f32::consts::SQRT_2;
            self.gains[i] = [level * angle.cos(), level * angle.sin()];
        }
        self.count = n;
        // The sub locks to the centre oscillator, as a Juno's divides its one VCO; an
        // even stack has none at f₀, so the sub gets a phase of its own.
        self.sub_source = if n % 2 == 1 { n / 2 } else { MAX_UNISON };
        if self.sub_source == MAX_UNISON {
            self.oscillators[MAX_UNISON].set_frequency(f0, s.sample_rate);
        }
        self.velocity_gain = 1.0 - s.velocity * (1.0 - self.velocity as f32 / 127.0);
        // The filter glides from where the last chunk ended to where the envelope is
        // now (one chunk, a third of a millisecond, behind it).
        self.filter_envelope.tick(&s.filter_adsr);
        self.from = self.to;
        self.to = self.target_coefficients(s, lfo);
        self.position = 0;
        self.chunk = s.chunk.max(1);
    }

    /// Renders `left.len()` samples at the voice rate and adds them into the buffers.
    pub fn render(&mut self, s: &Settings, adsr: &Adsr, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let stereo = self.stereo;
        let (gains, count, velocity) = (self.gains, self.count, self.velocity_gain);
        let (from, to) = (self.from, self.to);
        let slew = s.vca_slew;
        let level = OSC_LEVEL;
        // Pulse and square have √3 times the RMS of a saw of the same peak.
        let square = 0.577_350_3; // 1/√3

        for i in 0..n {
            // The sources, before the spread.
            let (mut l, mut r) = (0.0, 0.0);
            let pw = self.pulse_width_now;
            for (osc, g) in self.oscillators.iter_mut().zip(&gains).take(count) {
                let x = match s.mode {
                    OscMode::Saw | OscMode::Supersaw => osc.saw(),
                    OscMode::Pulse => osc.pulse(pw) * square,
                    OscMode::SawPulse => {
                        (osc.saw() + osc.pulse(pw) * square) * core::f32::consts::FRAC_1_SQRT_2
                    }
                };
                l += x * g[0];
                r += x * g[1];
                osc.advance();
            }
            if s.sub > 0.0 {
                let sub = s.sub * square * self.oscillators[self.sub_source].sub();
                l += sub;
                r += sub;
            }
            if self.sub_source == MAX_UNISON {
                self.oscillators[MAX_UNISON].advance();
            }

            let env = self.envelope.tick(adsr);
            self.vca[0] += (env * velocity - self.vca[0]) * slew;
            self.vca[1] += (self.vca[0] - self.vca[1]) * slew;
            let mut gain = self.vca[1] * level;
            if let Some((fade, step)) = &mut self.fade {
                *fade = (*fade - *step).max(0.0);
                gain *= *fade;
            }

            let c = from.lerp(
                &to,
                ((self.position + i + 1) as f32 / self.chunk as f32).min(1.0),
            );
            let yl = self.filters[0].tick(l, &c);
            let yr = if stereo {
                self.filters[1].tick(r, &c)
            } else {
                yl
            };
            left[i] += yl * gain;
            right[i] += yr * gain;
        }
        if !stereo {
            // Keep the right filter in step, so turning Spread up never jumps.
            self.filters[1] = self.filters[0];
        }
        self.filters[0].flush();
        self.filters[1].flush();

        if self.fade.is_some_and(|f| f.0 == 0.0) {
            // Faded out completely: silent now, whatever the envelope and VCA hold.
            self.envelope.reset();
            self.vca = [0.0; 2];
            self.fade = None;
        }
        if !self.envelope.is_active() && self.vca[1] <= 1e-7 {
            self.vca = [0.0; 2];
        }
        self.position += n;
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self::new()
    }
}
