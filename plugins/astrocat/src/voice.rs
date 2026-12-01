//! One note: its cloud, its amp and filter envelopes, its LFO and its filter.
//!
//! ```text
//!   cloud ─► L/R ─► drive (tanh, ADAA) ─► low-pass (TPT SVF) ─► × amp ADSR × velocity ─► out
//!                                            ▲ cutoff, once per control chunk, ramped:
//!                                            │ Cutoff · 2^(Filter Env·fenv + LFO Cutoff·lfo
//!                                            │            + Key Track·(key − 60)/12)
//! ```
//!
//! The control grid counts from the voice's note-on (like the cloud's), so the block
//! size never changes the sound.

use crate::bank::CONTROL;
use crate::cloud::{Cloud, Context};
use crate::params::Settings;
use crate::sky::Sky;
use nxs::LfoSettings;
use nxs_dsp::lfo::{Lfo, Onset};
use nxs_dsp::svf::fast_tan;
use nxs_dsp::{Adsr, Envelope, Svf, SvfCoefficients, TanhAdaa};

/// A spent voice whose filter states are below this (−120 dB) has nothing audible left.
pub const RINGING: f32 = 1e-6;

/// A note waiting for its stolen voice to fade out.
#[derive(Clone, Copy)]
pub struct Pending {
    pub key: u8,
    pub velocity: u8,
    /// The note's count since the last reset (Vary's seed while stopped).
    pub order: u32,
    /// Released while it waited: it starts, then goes straight into its release.
    pub released: bool,
}

/// What every voice's control step reads besides its own state.
pub struct Shared<'a> {
    pub settings: &'a Settings,
    pub sky: Sky,
    pub context: &'a Context,
    pub lfo: &'a LfoSettings,
    /// The LFO's phase for a voice that doesn't retrigger (shared by all of them).
    pub free_phase: f32,
}

pub struct Voice {
    pub cloud: Cloud,
    pub envelope: Envelope,
    pub filter_envelope: Envelope,
    pub key: u8,
    pub gain: f32,
    pub started: u64,
    /// Samples into the current control chunk.
    pub at: usize,
    /// A stolen voice: samples of fade left, and the note waiting for it.
    pub fade: usize,
    pub pending: Option<Pending>,
    /// Started in `note_on`, before the block's transport was known: its Vary seed is
    /// settled at the start of the next block (the note's count since the last reset).
    pub unseeded: Option<u32>,
    /// Samples since note-on (the retriggered LFO's clock).
    samples: u64,
    lfo: Lfo,
    onset: Onset,
    /// The LFO's output for this voice now (after polarity, fade-in and smoothing).
    pub lfo_now: f32,
    /// Where the cutoff is now, Hz, and the resonance (for the knobs' arcs).
    pub cutoff_now: f32,
    pub resonance_now: f32,
    svf: [Svf; 2],
    drive: [TanhAdaa; 2],
    /// The filter's coefficients, ramped across each chunk.
    g: f32,
    g_step: f32,
    k: f32,
    k_step: f32,
    /// Drive: gain into the tanh, gain out, and how much of the driven signal is mixed
    /// in (0 at Drive 0, so the curve crossfades in instead of switching on); each
    /// ramped across the chunk like the cutoff.
    drive_now: [f32; 3],
    drive_step: [f32; 3],
    fresh: bool,
}

impl Voice {
    pub fn new(index: usize) -> Self {
        Self {
            cloud: Cloud::new(),
            envelope: Envelope::default(),
            filter_envelope: Envelope::default(),
            key: 0,
            gain: 0.0,
            started: 0,
            at: 0,
            fade: 0,
            pending: None,
            unseeded: None,
            samples: 0,
            lfo: Lfo::seeded(0x5EED + index as u32),
            onset: Onset::default(),
            lfo_now: 0.0,
            cutoff_now: 0.0,
            resonance_now: 0.0,
            svf: [Svf::default(); 2],
            drive: [TanhAdaa::default(); 2],
            g: 0.0,
            g_step: 0.0,
            k: 2.0,
            k_step: 0.0,
            drive_now: [1.0, 1.0, 0.0],
            drive_step: [0.0; 3],
            fresh: true,
        }
    }

    /// Where this voice's LFO is in its cycle (for the LFO view).
    pub fn lfo_phase(&self) -> f32 {
        self.lfo.phase()
    }

    pub fn busy(&self) -> bool {
        self.envelope.is_active() || self.pending.is_some()
    }

    pub fn release(&mut self) {
        self.envelope.gate_off();
        self.filter_envelope.gate_off();
        self.cloud.gated = false;
    }

    /// Starts a note in a silent (or faded-out) voice.
    pub fn begin(&mut self, key: u8, velocity: u8, seed: u32, variation: u32) {
        self.cloud.start(seed, key, variation);
        self.envelope = Envelope::default();
        self.envelope.gate_on();
        self.filter_envelope = Envelope::default();
        self.filter_envelope.gate_on();
        self.key = key;
        self.gain = velocity as f32 / 127.0;
        self.at = 0;
        self.fade = 0;
        self.samples = 0;
        self.lfo.reset();
        self.onset.reset();
        self.lfo_now = 0.0;
        self.svf = [Svf::default(); 2];
        self.drive = [TanhAdaa::default(); 2];
        self.fresh = true;
    }

    /// Nothing more to hear: the cloud is spent and the filter has rung out below
    /// [`RINGING`]. The amp release may still be running, on silence; ending the voice
    /// here saves its filter, noise and control steps (they cost as much as sound).
    pub fn spent(&self) -> bool {
        self.cloud.spent() && self.svf.iter().all(|f| f.ringing() < RINGING)
    }

    /// Ends a spent voice before its amp release does.
    pub fn end(&mut self) {
        self.envelope = Envelope::default();
        self.filter_envelope = Envelope::default();
        self.silence();
    }

    /// The release ended: the particles and the filter's tail go with it.
    pub fn silence(&mut self) {
        self.cloud.clear();
        self.at = 0;
        self.svf = [Svf::default(); 2];
        self.drive = [TanhAdaa::default(); 2];
        self.cutoff_now = 0.0;
        self.lfo_now = 0.0;
    }

    /// The control step at the start of a chunk: the cloud moves, the LFO and the
    /// cutoff take their next values.
    pub fn control(&mut self, shared: &Shared) {
        let s = shared.settings;
        let ctx = shared.context;
        self.cloud.step(s, &shared.sky, ctx);

        let lfo = shared.lfo;
        let phase = if lfo.retrigger {
            (self.samples as f64 * lfo.hz as f64 / ctx.sample_rate as f64).fract() as f32
        } else {
            shared.free_phase
        };
        self.lfo.set_phase(phase);
        let target = lfo.polarise(self.lfo.value(lfo.shape, lfo.phase_offset))
            * self.onset.depth(lfo.delay, lfo.fade);
        self.lfo_now += lfo.smoothing(ctx.dt) * (target - self.lfo_now);
        self.onset.advance(ctx.dt);

        let f = &s.filter;
        let level = self.filter_envelope.level();
        let (octaves, resonance) = self.cloud.filter;
        self.cutoff_now = f.cutoff_hz(level, self.lfo_now, self.key, octaves, ctx.sample_rate);
        self.resonance_now = f.resonance_with(resonance);
        let c = SvfCoefficients {
            g: fast_tan(core::f32::consts::PI * self.cutoff_now / ctx.sample_rate),
            k: f.damping(resonance),
        };
        let (into, out) = f.drive_gains();
        let drive = [into, out, (f.drive * 10.0).min(1.0)];
        if self.fresh {
            // A new note starts at its own cutoff and drive instead of sweeping in.
            (self.g, self.k) = (c.g, c.k);
            self.drive_now = drive;
            self.fresh = false;
        }
        self.g_step = (c.g - self.g) / CONTROL as f32;
        self.k_step = (c.k - self.k) / CONTROL as f32;
        for ((step, now), to) in self.drive_step.iter_mut().zip(self.drive_now).zip(drive) {
            *step = (to - now) / CONTROL as f32;
        }
    }

    /// Filters `left`/`right` (this chunk's cloud) and adds them, through the amp
    /// envelope, into `out_*`. `steal` is the fade length of a stolen voice.
    #[allow(clippy::too_many_arguments)]
    pub fn finish(
        &mut self,
        left: &[f32],
        right: &[f32],
        out_left: &mut [f32],
        out_right: &mut [f32],
        adsr: &Adsr,
        filter_adsr: &Adsr,
        steal: usize,
    ) {
        let driven = self.drive_now[2] > 0.0 || self.drive_step[2] != 0.0;
        for k in 0..left.len() {
            self.g += self.g_step;
            self.k += self.k_step;
            let c = SvfCoefficients {
                g: self.g.max(1e-6),
                k: self.k,
            };
            self.filter_envelope.tick(filter_adsr);
            let mut g = self.envelope.tick(adsr) * self.gain;
            if self.pending.is_some() {
                g *= self.fade as f32 / steal as f32;
                self.fade = self.fade.saturating_sub(1);
            }
            let (mut l, mut r) = (left[k], right[k]);
            if driven {
                for (d, step) in self.drive_now.iter_mut().zip(self.drive_step) {
                    *d += step;
                }
                let [into, out, mix] = self.drive_now;
                let mix = mix.clamp(0.0, 1.0);
                l += mix * (self.drive[0].tick(l * into) * out - l);
                r += mix * (self.drive[1].tick(r * into) * out - r);
            } else {
                // Bypassed: the ADAA state keeps up, so turning Drive up can't jump.
                self.drive[0].follow(l);
                self.drive[1].follow(r);
            }
            out_left[k] += self.svf[0].tick(l, c).lp * g;
            out_right[k] += self.svf[1].tick(r, c).lp * g;
        }
        self.samples += left.len() as u64;
    }
}
