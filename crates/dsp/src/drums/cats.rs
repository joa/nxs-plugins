//! CATS: the snare.
//!
//! **Machine end.** A tuned body and a burst of filtered noise, as in the classic
//! analog snares: two damped sines an octave apart (the drum's shell modes), bent
//! down a little at the attack, under high-passed noise (the snare wires) with its
//! own, longer decay. Snap sets how loud and bright the wires are.
//!
//! **Mouth end.** "k" + "sh": a velar release (a short burst with a compact peak in
//! the middle of the spectrum) running into the hushing fricative /ʃ/, whose broad
//! hiss sits lower than the hat's /s/. Snap sets the "k", Tone moves the "sh".
//!
//! Numbers and sources: `docs/boots-and-cats-machine.md`.

use crate::{Noise, Svf, SvfCoefficients, sine};

use super::parts::{Decay, HighPass, Hiss, Voice};

/// Output level of each end, so the two peak alike at velocity 127 (a snare at
/// its target level in the mix; measured in test.mjs).
const MACHINE_LEVEL: f32 = 0.58;
const MOUTH_LEVEL: f32 = 0.63;

/// Machine: the two body oscillators at the default tone, Hz.
pub const BODY_HZ: [f32; 2] = [238.0, 476.0];
/// Machine: level of the upper body mode relative to the lower.
const UPPER_LEVEL: f32 = 0.5;
/// Machine: the body's time to −60 dB per second of the Decay knob (60 ms at 0.2 s).
pub const BODY_DECAY_PER_DECAY: f32 = 0.3;
/// Machine: the attack bend: starts this much sharp, settles in this long.
pub const BEND_RATIO: f32 = 1.25;
pub const BEND_SECONDS: f32 = 0.020;
/// Machine: snare-wire noise filters, Hz (Snap moves the high-pass up to 2×).
pub const WIRE_HIGH_PASS_HZ: f32 = 1500.0;
pub const WIRE_LOW_PASS_HZ: f32 = 9000.0;

/// Mouth: the "k" burst: length, centre and bandwidth, Hz.
pub const K_BURST_SECONDS: f32 = 0.037;
pub const K_PEAK_HZ: f32 = 1650.0;
/// Mouth: the "sh" peak, Hz, and its lower edge.
pub const SH_PEAK_HZ: f32 = 3820.0;
pub const SH_FLOOR_HZ: f32 = 1000.0;
/// Mouth: "k" + "sh" length per second of the Decay knob (174 ms at 0.2 s).
pub const MOUTH_LENGTH_PER_DECAY: f32 = 0.174 / 0.2;

#[derive(Clone, Copy, Debug)]
pub struct CatsSettings {
    pub morph: f32,
    /// 0..1: body pitch (machine) and "sh" peak (mouth), ± half an octave.
    pub tone: f32,
    /// 0..1: wire level and brightness (machine), "k" level (mouth).
    pub snap: f32,
    /// Noise decay to −60 dB, seconds.
    pub decay: f32,
}

#[derive(Clone, Copy)]
pub struct Cats {
    rate: f32,
    machine_gain: f32,
    mouth_gain: f32,
    snap: f32,
    // Machine.
    phases: [f32; 2],
    body_hz: [f32; 2],
    bend: f32,
    bend_coefficient: f32,
    body: Decay,
    wires: Decay,
    wire_high: [HighPass; 2],
    wire_low: Svf,
    wire_low_coefficients: SvfCoefficients,
    // Mouth.
    noise: Noise,
    k: Decay,
    k_band: Svf,
    k_coefficients: SvfCoefficients,
    sh: Hiss,
    sh_floor: HighPass,
    sh_band: Svf,
    sh_coefficients: SvfCoefficients,
}

impl Default for Cats {
    fn default() -> Self {
        let c = SvfCoefficients { g: 0.1, k: 1.0 };
        Self {
            rate: 48000.0,
            machine_gain: 0.0,
            mouth_gain: 0.0,
            snap: 0.5,
            phases: [0.0; 2],
            body_hz: BODY_HZ,
            bend: 0.0,
            bend_coefficient: 0.0,
            body: Decay::default(),
            wires: Decay::default(),
            wire_high: [HighPass::default(); 2],
            wire_low: Svf::default(),
            wire_low_coefficients: c,
            noise: Noise::new(0xCA75),
            k: Decay::default(),
            k_band: Svf::default(),
            k_coefficients: c,
            sh: Hiss::default(),
            sh_floor: HighPass::default(),
            sh_band: Svf::default(),
            sh_coefficients: c,
        }
    }
}

fn tone_shift(tone: f32) -> f32 {
    2.0_f32.powf(tone.clamp(0.0, 1.0) - 0.5)
}

impl Cats {
    /// Restarts the noise from `seed`, after [`Voice::start`]: the hit then sounds the
    /// same whatever played before it.
    pub fn reseed(&mut self, seed: u32) {
        self.noise = Noise::new(seed);
    }

    /// Moves the body by `factor`, after [`Voice::start`]: a hit's own pitch on top
    /// of Tone, without Tone's half-octave limit.
    pub fn scale_pitch(&mut self, factor: f32) {
        self.body_hz = self.body_hz.map(|hz| (hz * factor).min(0.45 * self.rate));
    }
}

impl Voice for Cats {
    type Settings = CatsSettings;

    fn start(&mut self, s: &CatsSettings, rate: f32) {
        let morph = s.morph.clamp(0.0, 1.0);
        self.rate = rate;
        let (mouth, machine) = super::parts::crossfade(morph);
        // Each end's level, set so both peak alike (measured; see the doc).
        self.mouth_gain = mouth * MOUTH_LEVEL;
        self.machine_gain = machine * MACHINE_LEVEL;
        self.snap = s.snap.clamp(0.0, 1.0);
        let shift = tone_shift(s.tone);

        // Machine. Phases restart and advance before the read: the first sample is
        // not zero, so the hit starts on its sample.
        self.phases = [0.0; 2];
        self.body_hz = BODY_HZ.map(|hz| hz * shift);
        self.bend = BEND_RATIO - 1.0;
        self.bend_coefficient = (-(20.0_f32.ln()) / (BEND_SECONDS * rate)).exp();
        self.body.start(BODY_DECAY_PER_DECAY * s.decay, rate);
        self.wires.start(s.decay, rate);
        for h in &mut self.wire_high {
            h.set(WIRE_HIGH_PASS_HZ * (1.0 + self.snap), rate);
        }
        self.wire_low_coefficients = SvfCoefficients::resonance(
            WIRE_LOW_PASS_HZ.min(0.45 * rate),
            1.4 * WIRE_LOW_PASS_HZ,
            rate,
        );

        // Mouth.
        self.k.start(K_BURST_SECONDS, rate);
        self.k_coefficients = SvfCoefficients::resonance(K_PEAK_HZ, 0.8 * K_PEAK_HZ, rate);
        self.sh.start(MOUTH_LENGTH_PER_DECAY * s.decay, rate);
        self.sh_floor.set(SH_FLOOR_HZ, rate);
        let sh = (SH_PEAK_HZ * shift).min(0.45 * rate);
        self.sh_coefficients = SvfCoefficients::resonance(sh, 0.6 * sh, rate);
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        let mut out = 0.0;
        if self.machine_gain > 0.0 && (self.body.is_active() || self.wires.is_active()) {
            let bend = 1.0 + self.bend;
            self.bend *= self.bend_coefficient;
            // The bend is over long before a long Decay ends: stop it at zero rather
            // than let it fall into denormals (it no longer changes `1 + bend` anyway).
            if self.bend < 1e-15 {
                self.bend = 0.0;
            }
            let mut body = 0.0;
            for (i, level) in [1.0, UPPER_LEVEL].into_iter().enumerate() {
                self.phases[i] += self.body_hz[i] * bend / self.rate;
                if self.phases[i] >= 1.0 {
                    self.phases[i] -= 1.0;
                }
                body += level * sine(self.phases[i]);
            }
            let noise = self.noise.white();
            let once = self.wire_high[0].tick(noise);
            let high = self.wire_high[1].tick(once);
            let wires = self.wire_low.resonate(high, self.wire_low_coefficients);
            let wire_level = 0.3 + 0.9 * self.snap;
            out += self.machine_gain
                * (0.7 * body * self.body.tick() + wire_level * wires * self.wires.tick());
        }
        if self.mouth_gain > 0.0 && self.sh.is_active() {
            let noise = self.noise.white();
            let k = self.k_band.band(noise, self.k_coefficients) * self.k.tick();
            let sh = self
                .sh_band
                .band(self.sh_floor.tick(noise), self.sh_coefficients)
                * self.sh.tick();
            out += self.mouth_gain * ((0.4 + 1.2 * self.snap) * k + 1.4 * sh);
        }
        out
    }

    fn is_active(&self) -> bool {
        (self.machine_gain > 0.0 && (self.body.is_active() || self.wires.is_active()))
            || (self.mouth_gain > 0.0 && self.sh.is_active())
    }

    fn stop(&mut self) {
        self.body.stop();
        self.wires.stop();
        self.sh.stop();
    }
}
