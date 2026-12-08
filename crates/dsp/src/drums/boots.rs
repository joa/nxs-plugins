//! BOOTS: the kick.
//!
//! **Machine end.** A sine whose pitch starts high and falls exponentially onto the
//! Pitch knob, with an amplitude that dies away over Boom, and a click on top:
//!
//! ```text
//!   f(t) = pitch + (SWEEP_RATIO − 1)·pitch·e^(−t/τ)      τ = SWEEP_SECONDS / ln 20
//!   a(t) = −60 dB after Boom                             click: a 1 ms pulse + a noise tick
//! ```
//!
//! **Mouth end.** A beatboxed kick is a bilabial ejective: the lips burst open on air
//! the larynx has compressed, so it is a short, loud, low puff rather than a tone. It
//! is built from its measured phases: a burst, then release noise, both shaped by a
//! low "lip" resonance, ringing a body resonance (the chest and the close mic).
//!
//! Morph crossfades the two linearly (they peak together, in phase). The numbers and their sources are in
//! `docs/boots-and-cats-machine.md`.

use crate::{Noise, Svf, SvfCoefficients, sine};

use super::parts::{Decay, Hiss, Voice};

/// Output level of each end, so the two peak alike at velocity 127 (a kick at
/// its target level in the mix; measured in test.mjs).
const MACHINE_LEVEL: f32 = 0.72;
const MOUTH_LEVEL: f32 = 4.8;

/// Machine: the sweep starts this many times above the end pitch (two octaves).
pub const SWEEP_RATIO: f32 = 4.0;
/// Machine: the sweep has 95 % of its way behind it after this long.
pub const SWEEP_SECONDS: f32 = 0.020;
/// Machine: the click pulse.
pub const CLICK_SECONDS: f32 = 0.001;
/// Machine: the click's noise tick.
const TICK_SECONDS: f32 = 0.003;

/// Mouth: burst and release-noise lengths, and the lip resonance at the default pitch.
pub const BURST_SECONDS: f32 = 0.014;
pub const RELEASE_NOISE_SECONDS: f32 = 0.041;
pub const LIP_HZ: f32 = 270.0;
/// Mouth: the body rings at this multiple of Pitch.
pub const BODY_RATIO: f32 = 2.0;
/// Mouth: how long the whole puff lasts, as a share of Boom, and its limits.
pub const MOUTH_LENGTH_PER_BOOM: f32 = 0.3;
pub const MOUTH_LENGTH_RANGE: (f32, f32) = (0.065, 0.3);
/// Default pitch: the mouth's resonances move with Pitch relative to this.
pub const DEFAULT_PITCH: f32 = 45.0;

#[derive(Clone, Copy, Debug)]
pub struct BootsSettings {
    /// 0 = mouth, 1 = machine.
    pub morph: f32,
    /// End pitch, Hz.
    pub pitch: f32,
    /// Seconds to −60 dB.
    pub boom: f32,
    /// Click / lip-burst level, 0..1.
    pub punch: f32,
}

#[derive(Clone, Copy)]
pub struct Boots {
    rate: f32,
    // Gains of the two ends (equal-power crossfade), fixed for the hit.
    machine_gain: f32,
    mouth_gain: f32,
    // Machine.
    phase: f32,
    pitch: f32,
    excess: f32,
    sweep: f32,
    body: Decay,
    click_samples: f32,
    click_elapsed: f32,
    tick: Decay,
    punch: f32,
    noise: Noise,
    tick_filter: Svf,
    tick_coefficients: SvfCoefficients,
    // Mouth.
    puff: Hiss,
    burst: Decay,
    release_noise: Decay,
    lip: Svf,
    lip_coefficients: SvfCoefficients,
    chest: Svf,
    chest_coefficients: SvfCoefficients,
}

impl Default for Boots {
    fn default() -> Self {
        Self {
            rate: 48000.0,
            machine_gain: 0.0,
            mouth_gain: 0.0,
            phase: 0.0,
            pitch: DEFAULT_PITCH,
            excess: 0.0,
            sweep: 1.0,
            body: Decay::default(),
            click_samples: 0.0,
            click_elapsed: 0.0,
            tick: Decay::default(),
            punch: 0.0,
            noise: Noise::new(0xB0075),
            tick_filter: Svf::default(),
            tick_coefficients: SvfCoefficients { g: 0.1, k: 1.0 },
            puff: Hiss::default(),
            burst: Decay::default(),
            release_noise: Decay::default(),
            lip: Svf::default(),
            lip_coefficients: SvfCoefficients { g: 0.1, k: 1.0 },
            chest: Svf::default(),
            chest_coefficients: SvfCoefficients { g: 0.1, k: 1.0 },
        }
    }
}

impl Boots {
    /// Restarts the noise from `seed`, after [`Voice::start`]: the hit then sounds the
    /// same whatever played before it.
    pub fn reseed(&mut self, seed: u32) {
        self.noise = Noise::new(seed);
    }

    /// The machine sine's frequency right now, Hz (for the Pitch knob's modulation arc).
    pub fn frequency(&self) -> f32 {
        self.pitch + self.excess
    }

    /// How much of this hit is the machine (0..1).
    pub fn machine_share(&self) -> f32 {
        self.machine_gain
    }

    /// One sample of the pitch sweep. It falls 20× per 20 ms, so a long Boom would
    /// carry it into denormal numbers (slow on some CPUs) after about 0.6 s; it ends
    /// at zero instead. Far below 1e-6 Hz it no longer changes `pitch + excess` (at
    /// least 30 Hz) in f32, so the snap is inaudible down to the last bit.
    #[inline]
    fn glide(&mut self) {
        self.excess *= self.sweep;
        if self.excess < 1e-15 {
            self.excess = 0.0;
        }
    }
}

impl Voice for Boots {
    type Settings = BootsSettings;

    fn start(&mut self, s: &BootsSettings, rate: f32) {
        let morph = s.morph.clamp(0.0, 1.0);
        self.rate = rate;
        // A linear crossfade, not equal power: both ends peak together at the onset
        // (they add in phase), so equal power would overshoot by 3 dB mid-way.
        let (mouth, machine) = (1.0 - morph, morph);
        // Each end's level, set so both peak alike (measured; see the doc).
        self.mouth_gain = mouth * MOUTH_LEVEL;
        self.machine_gain = machine * MACHINE_LEVEL;
        self.punch = s.punch.clamp(0.0, 1.0);

        // Machine: the phase restarts at 0 and advances before it is read, so the
        // first sample is sin(2π·f/fs), not 0: the hit starts on its sample.
        self.phase = 0.0;
        self.pitch = s.pitch;
        self.excess = (SWEEP_RATIO - 1.0) * s.pitch;
        // e^(−T/τ) = 1/20 after T = SWEEP_SECONDS.
        self.sweep = (-(20.0_f32.ln()) / (SWEEP_SECONDS * rate)).exp();
        self.body.start(s.boom, rate);
        self.click_samples = CLICK_SECONDS * rate;
        self.click_elapsed = 0.0;
        self.tick.start(TICK_SECONDS, rate);
        self.tick_filter.reset();
        self.tick_coefficients = SvfCoefficients::resonance(3000.0, 4000.0, rate);

        // Mouth.
        let scale = s.pitch / DEFAULT_PITCH;
        let length =
            (MOUTH_LENGTH_PER_BOOM * s.boom).clamp(MOUTH_LENGTH_RANGE.0, MOUTH_LENGTH_RANGE.1);
        self.puff.start(length, rate);
        self.burst.start(BURST_SECONDS, rate);
        self.release_noise
            .start(BURST_SECONDS + RELEASE_NOISE_SECONDS, rate);
        self.lip.reset();
        self.lip_coefficients = SvfCoefficients::resonance(LIP_HZ * scale, LIP_HZ * scale, rate);
        self.chest.reset();
        let body_hz = BODY_RATIO * s.pitch;
        // A resonance rings down as e^(−π·B·t), so it falls 60 dB (ln 1000 ≈ 6.9) in
        // 6.9/(π·B) seconds: pick the bandwidth B that rings for the puff's length.
        let bandwidth = (6.9 / (core::f32::consts::PI * length)).max(4.0);
        self.chest_coefficients = SvfCoefficients::resonance(body_hz, bandwidth, rate);
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        let mut out = 0.0;

        if self.machine_gain > 0.0 && self.body.is_active() {
            self.phase += (self.pitch + self.excess) / self.rate;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
            }
            self.glide();
            let body = sine(self.phase) * self.body.tick();
            // The click: a raised half-sine 1 ms long, then a short tick of noise.
            let mut click = 0.0;
            if self.click_elapsed < self.click_samples {
                self.click_elapsed += 1.0;
                click =
                    (core::f32::consts::PI * self.click_elapsed / (self.click_samples + 1.0)).sin();
            }
            let noise = self.noise.white();
            let tick = self.tick_filter.band(noise, self.tick_coefficients) * self.tick.tick();
            out += self.machine_gain * (body + self.punch * (0.6 * click + 0.5 * tick));
        } else if self.machine_gain > 0.0 {
            self.glide();
        }

        if self.mouth_gain > 0.0 && self.puff.is_active() {
            let noise = self.noise.white();
            let excitation =
                noise * (self.punch * 1.5 * self.burst.tick() + 0.6 * self.release_noise.tick());
            let lip = self.lip.resonate(excitation, self.lip_coefficients);
            let chest = self.chest.band(lip, self.chest_coefficients);
            out += self.mouth_gain * (1.0 * lip + 0.6 * chest) * self.puff.tick();
        }
        out
    }

    fn is_active(&self) -> bool {
        (self.machine_gain > 0.0 && self.body.is_active())
            || (self.mouth_gain > 0.0 && self.puff.is_active())
    }

    fn stop(&mut self) {
        self.body.stop();
        self.puff.stop();
    }
}
