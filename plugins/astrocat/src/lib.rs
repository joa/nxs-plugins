//! Astrocat: a particle synth. Each note fires particles from one emitter into a small
//! 3D solar system; every particle is an oscillator, and planets bend the sound of the
//! particles that pass near them. The listener sits where the camera is.
//!
//! ```text
//!   note ─► voice ─► cloud (≤ 48 particles) ─► bank of soft squares ─┐ L/R
//!                     ▲ gravity, planets,                            ▼
//!                     │ listener (pan, distance, Doppler)     drive ─► low-pass
//!                   sky (params, orbits)                             │ ▲ filter ADSR, LFO, key
//!                                                                    ▼
//!                                                         × amp ADSR × velocity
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
pub mod voice;

use bank::CONTROL;
use cloud::{Cloud, Context};
use nxs::{Audio, EnvelopeView, Host, Instrument, LfoSettings, LfoView, Plugin, SharedBuffer};
use nxs_dsp::{Adsr, Smoothed};
use params::{AMP, FILTER, LFO_PARAMS, NUM_PARAMS as PARAM_COUNT, Settings};
use sky::PLANETS;
use voice::{Pending, Shared, Voice};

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
/// Floats per planet in the `planets` buffer: x, y, z where it is now, and a fourth
/// kept for its glow (Phase 2).
pub const PLANET_FLOATS: usize = 4;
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
    filter_adsr: Adsr,
    lfo: LfoSettings,
    /// Samples since the last reset: the free-running LFO's clock.
    lfo_samples: u64,
    voices: Vec<Voice>,
    note_counter: u64,
    volume: Smoothed,
    dc: [DcBlock; 2],
    left: [f32; CONTROL],
    right: [f32; CONTROL],
    noise: [f32; CONTROL],
    since_view: usize,
    particles_view: SharedBuffer,
    planets_view: SharedBuffer,
    envelope_views: [EnvelopeView; 2],
    lfo_view: LfoView,
    modulation: SharedBuffer,
    /// The song clock the planets orbit by (design §6): the song position while the
    /// transport plays; stopped, samples counted since the last reset, and only while
    /// something sounds, so a silent, stopped sky stands still.
    stopped_samples: u64,
    /// Quarter notes at the start of the next block (where the planets' view stands).
    next_quarters: f64,
    /// Samples the last-resort guard had to silence (should stay 0; tests check).
    pub guarded: u64,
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
            filter_adsr: Adsr::new(FILTER.read(host, sample_rate), sample_rate),
            lfo: LFO_PARAMS.read(host),
            lfo_samples: 0,
            voices: (0..VOICES).map(Voice::new).collect(),
            note_counter: 0,
            volume: Smoothed::new(settings.volume, 0.02, sample_rate),
            dc: [DcBlock::default(); 2],
            left: [0.0; CONTROL],
            right: [0.0; CONTROL],
            noise: [0.0; CONTROL],
            since_view: 0,
            particles_view: SharedBuffer::expose("particles", TOTAL_PARTICLES * PARTICLE_FLOATS).0,
            planets_view: SharedBuffer::expose("planets", PLANETS * PLANET_FLOATS).0,
            envelope_views: [
                EnvelopeView::new(AMP, VOICES),
                EnvelopeView::new(FILTER, VOICES),
            ],
            lfo_view: LfoView::new(LFO_PARAMS, VOICES),
            modulation: SharedBuffer::expose("modulation", 4).0,
            stopped_samples: 0,
            next_quarters: 0.0,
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

        let transport = host.transport();
        let per_quarter = transport.samples_per_quarter.max(1.0);
        // Song time at sample i of this block. Stopped, it is built from whole sample
        // counts, so every block size lands on exactly the same value.
        let song = |i: usize| match transport.position_quarters {
            Some(q) => q + i as f64 / per_quarter,
            None => (self.stopped_samples + i as u64) as f64 / per_quarter,
        };
        // Where the last voice to sound fell silent in this block (a voice only starts
        // at a block start, so the sky moved over [0, quiet)).
        let mut quiet = 0;

        // Notes that arrived before this block take their Vary seed from this block's
        // transport (note events carry none), so the first note after play or a seek
        // seeds from its own bar, exactly as an offline render does.
        let (seed, vary) = (self.settings.seed, self.settings.vary);
        for voice in self.voices.iter_mut() {
            if let Some(order) = voice.unseeded.take() {
                let variation = variation(vary, transport.position_quarters, order);
                voice.cloud.reseed(seed, voice.key, variation);
            }
        }

        let steal = ((STEAL_SECONDS * self.sample_rate) as usize).max(1);
        for v in 0..VOICES {
            let mut i = 0;
            let was_busy = self.voices[v].busy();
            while i < frames && self.voices[v].busy() {
                let voice = &mut self.voices[v];
                if voice.at == 0 {
                    // The LFO for voices that don't retrigger: locked to the song while
                    // the transport plays (when synced), else counted in samples since
                    // the last reset.
                    let free_phase = match (self.lfo.period_quarters, transport.position_quarters) {
                        (Some(period), Some(_)) => (song(i) / period).rem_euclid(1.0) as f32,
                        _ => ((self.lfo_samples + i as u64) as f64 * self.lfo.hz as f64
                            / self.sample_rate as f64)
                            .fract() as f32,
                    };
                    let shared = Shared {
                        settings: &self.settings,
                        sky: self.settings.sky.at(song(i)),
                        context: &self.context,
                        lfo: &self.lfo,
                        free_phase,
                    };
                    voice.control(&shared);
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
                voice.finish(
                    l,
                    r,
                    &mut out_l[i..i + n],
                    &mut out_r[i..i + n],
                    &self.adsr,
                    &self.filter_adsr,
                    steal,
                );
                i += n;
                voice.at += n;
                if voice.at == CONTROL {
                    voice.cloud.bank.end_chunk();
                    voice.at = 0;
                    // Decided on the voice's own grid, so the block size can't move it.
                    if voice.pending.is_none() && voice.spent() {
                        voice.end();
                    }
                }
                if voice.pending.is_some() && voice.fade == 0 {
                    if let Some(next) = voice.pending.take() {
                        let at = transport
                            .position_quarters
                            .map(|q| q + i as f64 / per_quarter);
                        let variation = variation(vary, at, next.order);
                        voice.begin(next.key, next.velocity, seed, variation);
                        if next.released {
                            voice.release();
                        }
                    }
                } else if !voice.envelope.is_active() && voice.pending.is_none() {
                    // The release has ended: the particles go with it.
                    voice.silence();
                }
            }
            if was_busy {
                quiet = quiet.max(i);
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

        self.lfo_samples += frames as u64;
        self.next_quarters = match transport.position_quarters {
            Some(_) => song(frames),
            None => {
                // Stopped, the sky moved only while something sounded.
                self.stopped_samples += quiet as u64;
                self.stopped_samples as f64 / per_quarter
            }
        };

        self.since_view += frames;
        if self.since_view >= VIEW_INTERVAL {
            self.since_view = 0;
            self.show();
        }
    }

    /// Transport stop and offline renders: from here on, play exactly as a fresh
    /// instance does (every voice, counter, smoother and filter state).
    fn reset(&mut self) {
        for (i, voice) in self.voices.iter_mut().enumerate() {
            *voice = Voice::new(i);
        }
        self.note_counter = 0;
        self.lfo_samples = 0;
        self.stopped_samples = 0;
        self.next_quarters = 0.0;
        self.volume.settle();
        self.dc = [DcBlock::default(); 2];
        self.since_view = 0;
        self.show();
    }
}

/// What Vary mixes into a new note's seed: nothing when it is off; the bar the note
/// starts in while the transport plays (`at`, quarter notes), so a song renders as it
/// plays live; stopped, the note's count since the last reset (`order`).
fn variation(vary: bool, at: Option<f64>, order: u32) -> u32 {
    match (vary, at) {
        (false, _) => 0,
        // Four quarters to the bar (the DSP has no time signature). The nudge keeps a
        // note exactly on a bar line in that bar despite rounding.
        (true, Some(q)) => 1 + (q / 4.0 + 1e-6).floor().max(0.0) as u32,
        (true, None) => order,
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
        let order = self.note_counter as u32;
        let steal = ((STEAL_SECONDS * self.sample_rate) as usize).max(1);
        let voice = &mut self.voices[index];
        voice.started = self.note_counter;
        if voice.busy() {
            // Steal: fade the old cloud out, then start (design §3, "every cap fades").
            if voice.pending.is_none() {
                voice.fade = steal;
            }
            voice.pending = Some(Pending {
                key,
                velocity,
                order,
                released: false,
            });
            voice.key = key;
        } else {
            // Seeded for now without Vary; the next block reseeds it from its bar.
            voice.begin(key, velocity, seed, 0);
            voice.unseeded = Some(order);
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
                Some(next) => next.released = true,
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
            self.filter_adsr
                .set(FILTER.read(host, self.sample_rate), self.sample_rate);
            self.lfo = LFO_PARAMS.read(host);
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
        let mut glow = [0.0_f32; PLANETS];
        for (slot, voice) in self.voices.iter().enumerate() {
            self.envelope_views[0].show(slot, &voice.envelope, &self.adsr);
            self.envelope_views[1].show(slot, &voice.filter_envelope, &self.filter_adsr);
            let lfo = voice.busy().then(|| (voice.lfo_phase(), voice.lfo_now));
            self.lfo_view.show(slot, lfo);
            for (g, v) in glow.iter_mut().zip(voice.cloud.glow) {
                *g += v;
            }
        }
        // Each planet glows with how much sound it bends: 1 − e^(−sum), 0 in silence.
        let sky = self.settings.sky.at(self.next_quarters);
        let view = self.planets_view.as_mut_slice();
        for ((planet, out), g) in sky
            .planets
            .iter()
            .zip(view.chunks_mut(PLANET_FLOATS))
            .zip(glow)
        {
            let p = planet.position;
            let shine = if g > 0.0 { 1.0 - fast::exp(-g) } else { 0.0 };
            out.copy_from_slice(&[p.x, p.y, p.z, shine]);
        }
        // The cutoff and resonance knobs' arcs follow the newest sounding voice.
        let newest = self
            .voices
            .iter()
            .filter(|v| v.busy())
            .max_by_key(|v| v.started);
        let m = self.modulation.as_mut_slice();
        match newest {
            Some(v) if v.cutoff_now > 0.0 => {
                m[0] = params::CUTOFF as f32;
                m[1] = v.cutoff_now;
                m[2] = params::RESONANCE as f32;
                m[3] = v.resonance_now;
            }
            _ => {
                m.copy_from_slice(&[-1.0, 0.0, -1.0, 0.0]);
            }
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

    /// Voices still running (for tests).
    pub fn busy_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.busy()).count()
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
