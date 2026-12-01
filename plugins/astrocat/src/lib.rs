//! Astrocat: a particle synth. Each note fires particles from one emitter into a small
//! 3D solar system; every particle is an oscillator, and planets bend the sound of the
//! particles that pass near them. The listener sits where the camera is.
//!
//! ```text
//!   note ─► voice ─► cloud (≤ 48 particles) ─► bank of soft squares ─┐
//!                     ▲ gravity, planets,                            │ L/R
//!                     │ listener (pan, distance, Doppler)            ▼
//!                   sky (params)                           × amp ADSR × velocity
//!                                                                    │
//!                     other voices ───────────────────────────► sum ─┴─► Volume ─► DC block ─► out
//! ```
//!
//! Design and budgets: `docs/astrocat/design.md`.

pub mod bank;
pub mod cloud;
pub mod fast;
pub mod params;
pub mod rand;
pub mod sky;

use bank::CONTROL;
use cloud::{Cloud, Context};
use nxs::{Audio, EnvelopeView, Host, Instrument, Plugin, SharedBuffer};
use nxs_dsp::{Adsr, Envelope, Smoothed};
use params::{AMP, NUM_PARAMS as PARAM_COUNT, Settings};

pub use cloud::PARTICLES;

/// Voices (notes at once).
pub const VOICES: usize = 8;
/// Particles in the whole instrument.
pub const TOTAL_PARTICLES: usize = VOICES * PARTICLES;
/// A stolen voice fades out over this long before the new note starts in it.
const STEAL_SECONDS: f32 = 0.005;
/// The UI's views are refreshed every this many samples (about 47 times a second).
const VIEW_INTERVAL: usize = 1024;
/// Floats per particle in the `particles` buffer: x, y, z, ±level.
pub const PARTICLE_FLOATS: usize = 4;
/// The DC blocker's corner, Hz (Pulse planets give single particles a DC offset).
const DC_CORNER: f32 = 5.0;

pub struct Astrocat {
    sample_rate: f32,
    context: Context,
    settings: Settings,
    /// The raw param values `settings` was read from, and the tempo.
    seen: [f32; PARAM_COUNT as usize],
    seen_tempo: f64,
    adsr: Adsr,
    voices: Vec<Voice>,
    note_counter: u64,
    volume: Smoothed,
    dc: [DcBlock; 2],
    left: [f32; CONTROL],
    right: [f32; CONTROL],
    noise: [f32; CONTROL],
    since_view: usize,
    particles_view: SharedBuffer,
    envelope_view: EnvelopeView,
    /// Samples the last-resort guard had to silence (should stay 0; tests check).
    pub guarded: u64,
}

struct Voice {
    cloud: Cloud,
    envelope: Envelope,
    key: u8,
    gain: f32,
    started: u64,
    /// Samples into the current control chunk.
    at: usize,
    /// A stolen voice: samples of fade left, and the note waiting for it (key,
    /// velocity, and whether it was already released).
    fade: usize,
    pending: Option<(u8, u8, bool)>,
}

impl Voice {
    fn new() -> Self {
        Self {
            cloud: Cloud::new(),
            envelope: Envelope::default(),
            key: 0,
            gain: 0.0,
            started: 0,
            at: 0,
            fade: 0,
            pending: None,
        }
    }

    fn busy(&self) -> bool {
        self.envelope.is_active() || self.pending.is_some()
    }
}

#[derive(Clone, Copy, Default)]
struct DcBlock {
    x: f32,
    y: f32,
}

impl DcBlock {
    #[inline]
    fn tick(&mut self, x: f32, r: f32) -> f32 {
        let y = x - self.x + r * self.y;
        self.x = x;
        // Flush the decaying tail at −180 dB: no denormals, and silence is exactly 0.
        self.y = if y.abs() < 1e-9 { 0.0 } else { y };
        self.y
    }
}

impl Plugin for Astrocat {
    const NUM_PARAMS: i32 = PARAM_COUNT as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let settings = Settings::read(host);
        let mut seen = [0.0; PARAM_COUNT as usize];
        for (id, v) in seen.iter_mut().enumerate() {
            *v = host.param(id as u32);
        }
        Self {
            sample_rate,
            context: Context::new(sample_rate),
            settings,
            seen,
            seen_tempo: host.transport().tempo_bpm,
            adsr: Adsr::new(AMP.read(host, sample_rate), sample_rate),
            voices: (0..VOICES).map(|_| Voice::new()).collect(),
            note_counter: 0,
            volume: Smoothed::new(settings.volume, 0.02, sample_rate),
            dc: [DcBlock::default(); 2],
            left: [0.0; CONTROL],
            right: [0.0; CONTROL],
            noise: [0.0; CONTROL],
            since_view: 0,
            particles_view: SharedBuffer::expose("particles", TOTAL_PARTICLES * PARTICLE_FLOATS).0,
            envelope_view: EnvelopeView::new(AMP, VOICES),
            guarded: 0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.read_params(host);
        let frames = audio.out_left.len().min(audio.out_right.len());
        let (out_l, out_r) = (
            &mut audio.out_left[..frames],
            &mut audio.out_right[..frames],
        );
        out_l.fill(0.0);
        out_r.fill(0.0);

        let steal = ((STEAL_SECONDS * self.sample_rate) as usize).max(1);
        for v in 0..VOICES {
            let mut i = 0;
            while i < frames && self.voices[v].busy() {
                let voice = &mut self.voices[v];
                if voice.at == 0 {
                    voice.cloud.step(&self.settings, &self.context);
                }
                let mut n = (CONTROL - voice.at).min(frames - i);
                if voice.pending.is_some() {
                    n = n.min(voice.fade);
                }
                let (l, r, noise) = (
                    &mut self.left[..n],
                    &mut self.right[..n],
                    &mut self.noise[..n],
                );
                l.fill(0.0);
                r.fill(0.0);
                voice.cloud.noise(noise);
                voice.cloud.bank.render(l, r, noise);
                for k in 0..n {
                    let mut g = voice.envelope.tick(&self.adsr) * voice.gain;
                    if voice.pending.is_some() {
                        g *= voice.fade as f32 / steal as f32;
                        voice.fade -= 1;
                    }
                    out_l[i + k] += l[k] * g;
                    out_r[i + k] += r[k] * g;
                }
                i += n;
                voice.at += n;
                if voice.at == CONTROL {
                    voice.bank_end();
                }
                if voice.pending.is_some() && voice.fade == 0 {
                    if let Some((key, velocity, released)) = voice.pending.take() {
                        voice.begin(key, velocity, self.settings.seed);
                        if released {
                            voice.release();
                        }
                    }
                } else if !voice.envelope.is_active() && voice.pending.is_none() {
                    // The release has ended: the particles go with it.
                    voice.cloud.clear();
                    voice.at = 0;
                }
            }
        }

        let r = (-core::f32::consts::TAU * DC_CORNER / self.sample_rate).exp();
        for (l, rr) in out_l.iter_mut().zip(out_r.iter_mut()) {
            let volume = self.volume.tick();
            let (a, b) = (
                self.dc[0].tick(*l * volume, r),
                self.dc[1].tick(*rr * volume, r),
            );
            if a.is_finite() && b.is_finite() {
                *l = a;
                *rr = b;
            } else {
                self.guarded += 1;
                *l = 0.0;
                *rr = 0.0;
                self.dc = [DcBlock::default(); 2];
            }
        }

        self.since_view += frames;
        if self.since_view >= VIEW_INTERVAL {
            self.since_view = 0;
            self.show();
        }
    }

    /// Transport stop and offline renders: from here on, play exactly as a fresh
    /// instance does (every voice, counter, smoother and filter state).
    fn reset(&mut self) {
        for voice in &mut self.voices {
            *voice = Voice::new();
        }
        self.note_counter = 0;
        self.volume.settle();
        self.dc = [DcBlock::default(); 2];
        self.since_view = 0;
        self.show();
    }
}

impl Voice {
    fn bank_end(&mut self) {
        self.cloud.bank.end_chunk();
        self.at = 0;
    }

    fn release(&mut self) {
        self.envelope.gate_off();
        self.cloud.gated = false;
    }

    fn begin(&mut self, key: u8, velocity: u8, seed: u32) {
        self.cloud.start(seed, key);
        self.envelope = Envelope::default();
        self.envelope.gate_on();
        self.key = key;
        self.gain = velocity as f32 / 127.0;
        self.at = 0;
        self.fade = 0;
    }
}

impl Instrument for Astrocat {
    fn note_on(&mut self, key: u8, velocity: u8) {
        self.note_counter += 1;
        // A key played again lets its old cloud ring out and starts a new one.
        for voice in &mut self.voices {
            if voice.key == key && voice.envelope.is_gated() && voice.pending.is_none() {
                voice.release();
            }
        }
        let index = self.pick_voice();
        let seed = self.settings.seed;
        let steal = ((STEAL_SECONDS * self.sample_rate) as usize).max(1);
        let voice = &mut self.voices[index];
        voice.started = self.note_counter;
        if voice.busy() {
            // Steal: fade the old cloud out, then start (design §3, "every cap fades").
            if voice.pending.is_none() {
                voice.fade = steal;
            }
            voice.pending = Some((key, velocity, false));
            voice.key = key;
        } else {
            voice.begin(key, velocity, seed);
        }
    }

    fn note_off(&mut self, key: u8) {
        for voice in &mut self.voices {
            if voice.key != key {
                continue;
            }
            match &mut voice.pending {
                // Released while it waits for the stolen voice to fade: it starts,
                // then goes straight into its release.
                Some((_, _, released)) => *released = true,
                None if voice.envelope.is_gated() => voice.release(),
                None => {}
            }
        }
    }
}

impl Astrocat {
    /// Re-reads the settings when any param or the tempo moved (cheap to check, and
    /// at block size 1 we never pay for resolving the sky when nothing changed).
    fn read_params(&mut self, host: &Host) {
        let tempo = host.transport().tempo_bpm;
        let mut changed = tempo != self.seen_tempo;
        for (id, v) in self.seen.iter_mut().enumerate() {
            let now = host.param(id as u32);
            if now.to_bits() != v.to_bits() {
                *v = now;
                changed = true;
            }
        }
        if changed {
            self.seen_tempo = tempo;
            self.settings = Settings::read(host);
            self.adsr
                .set(AMP.read(host, self.sample_rate), self.sample_rate);
            self.volume.set_target(self.settings.volume);
        }
    }

    /// Which voice plays a new note: a silent one, else the oldest released one, else
    /// the oldest.
    fn pick_voice(&self) -> usize {
        if let Some(free) = self.voices.iter().position(|v| !v.busy()) {
            return free;
        }
        let oldest = |gated: bool| {
            self.voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.envelope.is_gated() == gated && v.pending.is_none())
                .min_by_key(|(_, v)| v.started)
                .map(|(i, _)| i)
        };
        oldest(false)
            .or_else(|| oldest(true))
            .or_else(|| {
                self.voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.started)
                    .map(|(i, _)| i)
            })
            .unwrap_or(0)
    }

    /// Writes the UI's views: every particle, and each voice's envelope.
    fn show(&mut self) {
        let view = self.particles_view.as_mut_slice();
        for (v, voice) in self.voices.iter().enumerate() {
            for slot in 0..PARTICLES {
                let at = (v * PARTICLES + slot) * PARTICLE_FLOATS;
                if let Some(out) = view.get_mut(at..at + PARTICLE_FLOATS) {
                    out.copy_from_slice(&voice.cloud.shown(slot));
                }
            }
        }
        for (slot, voice) in self.voices.iter().enumerate() {
            self.envelope_view.show(slot, &voice.envelope, &self.adsr);
        }
    }

    /// The `particles` buffer as the UI receives it (for tests).
    pub fn particles_view(&self) -> &[f32] {
        self.particles_view.as_slice()
    }

    /// Live particles per voice (for tests).
    pub fn live(&self) -> Vec<usize> {
        self.voices.iter().map(|v| v.cloud.live()).collect()
    }

    /// The settings in use (for tests).
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Voice `v`'s cloud (for tests).
    pub fn cloud(&self, v: usize) -> &Cloud {
        &self.voices[v].cloud
    }
}

nxs::export_instrument!(Astrocat);
