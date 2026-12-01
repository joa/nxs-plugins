//! One voice's particles: born at the emitter, moved by gravity, heard by the listener.
//!
//! Every [`CONTROL`] samples (counted from the voice's note-on, so the block size
//! never moves the grid) the cloud takes one physics step and turns where each particle
//! now is into what its oscillator should sound like:
//!
//! ```text
//!   emit ─► leapfrog step ─► planets' effects ─► listener ─► bank targets
//!            (x, v, a)        (tune, level,       (pan, distance,
//!                              wave, pulse, ...)    radial speed)
//! ```
//!
//! Integrator: velocity Verlet ("kick, drift, kick"), symplectic and time-reversible,
//! so a particle on an orbit keeps its energy over thousands of steps instead of
//! spiralling out (design §2). One force evaluation per step.

use crate::bank::{Bank, CONTROL, Target};
use crate::fast::{exp, exp2, semitones};
use crate::params::{Mode, Pattern, Settings, snap};
use crate::rand::{Draws, note_seed};
use crate::sky::{HORIZON, Kind, Listener, Mods, PLANETS, Sky, Vec3};
use nxs_dsp::Noise;
use nxs_dsp::soft_square::{DECAY_SINE, min_decay};

/// Particles per voice and groups of four in the bank.
pub const PARTICLES: usize = 48;
pub const GROUPS: usize = PARTICLES / 4;

/// No particle moves faster than this (length units per second).
pub const MAX_SPEED: f32 = 8.0;
/// A particle this far from the emitter and moving away has left the system.
pub const ESCAPE_RADIUS: f32 = 4.0;
/// Control steps over which a particle that escapes or is captured fades out.
pub const KILL_STEPS: u8 = 8;
/// A particle's shortest fade-out at the end of its life, seconds.
pub const END_FADE: f32 = 0.010;
/// A particle's fade-in (an S-curve), seconds: three control steps, so a birth is a ramp
/// and not a step (design §11, clicks).
pub const ONSET: f32 = 0.004;
/// At most this many stream particles are born in one control step.
const MAX_BIRTHS_PER_STEP: usize = 4;
/// The speed of sound for Doppler, length units per second.
/// Particles reach 8 units/s, so Doppler 100 % bends a particle at most about
/// −4 … +5 semitones, and a typical orbit by a fraction of one.
pub const SOUND_SPEED: f32 = 30.0;
/// Loudest closeness gain: a particle at the camera is at most this much louder.
pub const MAX_NEAR_GAIN: f32 = 3.0;
/// How much of the wave the air takes off a distant particle, at Space 100 %.
pub const AIR: f32 = 0.6;
/// The whole cloud's level before Count/Rate normalisation.
const CLOUD_LEVEL: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Alive,
    /// Escaped or captured: fading out over this many more steps.
    Killed(u8),
    /// Its gain was ramped to 0 in the last chunk; free from the next step.
    Ending,
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    state: State,
    x: Vec3,
    v: Vec3,
    a: Vec3,
    age: f32,
    /// Semitones from the note.
    pitch: f32,
    wave: f32,
    gain: f32,
    /// This particle's share of a Detune planet's amount, −1..1.
    detune: f32,
    /// Flips at every birth in this slot, so the UI can tell a new particle from an
    /// old one that moved.
    generation: bool,
    /// The level the UI shows (0 when free).
    shown: f32,
}

impl Default for Particle {
    fn default() -> Self {
        Self {
            state: State::Free,
            x: Vec3::default(),
            v: Vec3::default(),
            a: Vec3::default(),
            age: 0.0,
            pitch: 0.0,
            wave: 0.0,
            gain: 0.0,
            detune: 0.0,
            generation: false,
            shown: 0.0,
        }
    }
}

/// What a control step needs besides the settings.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub sample_rate: f32,
    /// Seconds per control step.
    pub dt: f32,
    pub right: Vec3,
    pub forward: Vec3,
    pub reference: f32,
}

impl Context {
    pub fn new(sample_rate: f32) -> Self {
        let (right, forward) = Listener::axes();
        Self {
            sample_rate,
            dt: CONTROL as f32 / sample_rate,
            right,
            forward,
            reference: Listener::reference(),
        }
    }
}

pub struct Cloud {
    particles: [Particle; PARTICLES],
    pub bank: Bank<GROUPS>,
    noise: Noise,
    seed: u32,
    /// The note's frequency, Hz.
    hz: f32,
    /// Particles emitted so far (the index in their seeds).
    emitted: u32,
    /// Stream: fractional particles owed.
    owed: f32,
    steps: u32,
    /// Emitting (the key is down).
    pub gated: bool,
    /// How much each planet bent this voice's sound in the last step: the sum over
    /// its particles of closeness × level. Zero in silence.
    pub glow: [f32; PLANETS],
    /// What the Cutoff and Resonance planets ask of this voice's filter: the average
    /// over its particles, weighted by their level (octaves, resonance added).
    pub filter: (f32, f32),
}

impl Cloud {
    pub fn new() -> Self {
        Self {
            particles: [Particle::default(); PARTICLES],
            bank: Bank::new(),
            noise: Noise::new(1),
            seed: 0,
            hz: 440.0,
            emitted: 0,
            owed: 0.0,
            steps: 0,
            gated: false,
            glow: [0.0; PLANETS],
            filter: (0.0, 0.0),
        }
    }

    /// Starts a note: forgets every particle (the voice was silent or has faded).
    /// `variation` is 0 unless Vary is on (design §9).
    pub fn start(&mut self, seed_param: u32, key: u8, variation: u32) {
        let generations = self.particles.map(|p| p.generation);
        *self = Self::new();
        for (p, g) in self.particles.iter_mut().zip(generations) {
            p.generation = g;
        }
        self.seed = note_seed(seed_param, key, variation);
        self.noise = Noise::new(self.seed | 1);
        self.hz = nxs_dsp::midi_to_hz(key as f32);
        self.gated = true;
    }

    /// Gives a note that hasn't taken a step yet another seed (Vary, settled once the
    /// block's transport is known).
    pub fn reseed(&mut self, seed_param: u32, key: u8, variation: u32) {
        self.seed = note_seed(seed_param, key, variation);
        self.noise = Noise::new(self.seed | 1);
    }

    /// Silence, as after `new`.
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Fills `out` with the voice's noise (for Grit), one value per sample.
    pub fn noise(&mut self, out: &mut [f32]) {
        for x in out {
            *x = self.noise.white();
        }
    }

    /// Released, and every particle is gone (faded to 0 in an earlier chunk): nothing
    /// will sound from this cloud again.
    pub fn spent(&self) -> bool {
        !self.gated && self.steps > 0 && self.particles.iter().all(|p| p.state == State::Free)
    }

    pub fn live(&self) -> usize {
        self.particles
            .iter()
            .filter(|p| p.state != State::Free)
            .count()
    }

    /// Where particle `slot` is and how loud it looks: (x, y, z, ±level), the sign
    /// flipping with every birth in the slot; all zeros when the slot is free.
    pub fn shown(&self, slot: usize) -> [f32; 4] {
        let p = &self.particles[slot];
        if p.state == State::Free || p.shown <= 0.0 {
            return [0.0; 4];
        }
        let w = p.shown.max(1e-6);
        [p.x.x, p.x.y, p.x.z, if p.generation { -w } else { w }]
    }

    /// The control step: emit, move, and set the bank's targets for the next chunk.
    /// `sky` is the settings' sky with the planets where they are now.
    pub fn step(&mut self, s: &Settings, sky: &Sky, ctx: &Context) {
        let first = self.steps == 0;
        self.steps = self.steps.saturating_add(1);
        if first {
            match s.mode {
                Mode::Burst => {
                    for _ in 0..s.count {
                        self.emit(s, sky);
                    }
                }
                Mode::Stream => self.owed = 1.0,
            }
        }
        if s.mode == Mode::Stream && self.gated {
            self.owed += s.rate * ctx.dt;
            let mut births = 0;
            while self.owed >= 1.0 && births < MAX_BIRTHS_PER_STEP {
                self.owed -= 1.0;
                self.emit(s, sky);
                births += 1;
            }
            // A full voice drops what it can't place instead of piling up a debt.
            self.owed = self.owed.min(1.0);
        }

        let expected = match s.mode {
            Mode::Burst => s.count as f32,
            Mode::Stream => (s.rate * s.life).min(PARTICLES as f32),
        };
        // The cloud's level follows how many particles the settings make, but never lets
        // more particles than that play louder: automate Life down or Mode to Burst while
        // 48 particles live, and each would otherwise jump to nearly full gain (+30 dB).
        // Held still, a cloud never has more than twice what it expects alive (a Burst
        // has Count, a Stream rate × life, plus one being born), so this changes nothing
        // then.
        let alive = self
            .particles
            .iter()
            .filter(|p| p.state == State::Alive)
            .count() as f32;
        let cloud = CLOUD_LEVEL / expected.max(1.0).max(0.5 * alive).sqrt();
        self.glow = [0.0; PLANETS];
        let (mut octaves, mut resonance, mut weight) = (0.0_f32, 0.0_f32, 0.0_f32);
        let dt = ctx.dt;
        for slot in 0..PARTICLES {
            let p = &mut self.particles[slot];
            match p.state {
                State::Free => continue,
                State::Ending => {
                    p.state = State::Free;
                    p.shown = 0.0;
                    self.bank.set(slot, Target::default());
                    continue;
                }
                _ => {}
            }

            // Kick, drift, kick.
            let half = p.v + p.a * (0.5 * dt);
            p.x = p.x + half * dt;
            let half = if self.gated {
                hold(sky, &mut p.x, half)
            } else {
                half
            };
            let (a, distance) = sky.accel(p.x);
            p.a = a;
            p.v = half + a * (0.5 * dt);
            let speed = p.v.length();
            if speed > MAX_SPEED {
                p.v = p.v * (MAX_SPEED / speed);
            }
            p.age += dt;
            let mods = sky.effects(&distance);

            let mut envelope = contour(p.age, s.life, s.contour);
            let leaving = p.x.length() > ESCAPE_RADIUS && p.x.dot(p.v) > 0.0;
            // While the key is down a black hole holds its particles (see `hold`).
            let swallowed = mods.captured && !self.gated;
            if p.state == State::Alive && (swallowed || leaving) {
                p.state = State::Killed(KILL_STEPS);
            }
            if let State::Killed(left) = p.state {
                let left = left.saturating_sub(1);
                envelope *= left as f32 / KILL_STEPS as f32;
                p.state = State::Killed(left);
                if left == 0 {
                    p.state = State::Ending;
                }
            }
            if p.age >= s.life {
                envelope = 0.0;
                p.state = State::Ending;
            }
            let target = sound(p, &mods, envelope * cloud, self.hz, s, ctx);
            p.shown = if p.state == State::Ending {
                0.0
            } else {
                envelope * p.gain
            };
            for (g, near) in self.glow.iter_mut().zip(mods.near) {
                *g += near * p.shown;
            }
            octaves += mods.cutoff * p.shown;
            resonance += mods.resonance * p.shown;
            weight += p.shown;
            if p.age <= dt * 1.5 {
                self.bank.prime(slot, target);
            }
            self.bank.set(slot, target);
        }
        // With nothing sounding, the filter keeps what it had (no jump at a gap).
        if weight > 1e-6 {
            self.filter = (octaves / weight, resonance / weight);
        }
        self.bank.begin_chunk();
    }

    fn emit(&mut self, s: &Settings, sky: &Sky) {
        let Some(slot) = self.particles.iter().position(|p| p.state == State::Free) else {
            return;
        };
        let index = self.emitted;
        self.emitted = self.emitted.wrapping_add(1);
        let mut d = Draws::new(self.seed, index);

        // The aim tilts from straight up (0°) toward the listener (90°) and down (180°).
        let tilt = s.tilt_degrees.to_radians();
        let aim = Vec3::new(0.0, tilt.cos(), tilt.sin());
        // Two axes across the aim. `aim` has no x, so aim × x̂ is never zero.
        let across = aim.cross(Vec3::new(1.0, 0.0, 0.0)).unit();
        let across2 = aim.cross(across);
        let spread = s.spread_degrees.to_radians();
        let cone = |d: &mut Draws, axis: Vec3| {
            // Uniform over the cap of half-angle `spread` around `axis`.
            let cos_t = 1.0 - d.unit() * (1.0 - spread.cos());
            let sin_t = (1.0 - cos_t * cos_t).max(0.0).sqrt();
            let phi = core::f32::consts::TAU * d.unit();
            // `axis` is ±aim, so the axes across the aim are across it too.
            axis * cos_t + (across * phi.cos() + across2 * phi.sin()) * sin_t
        };
        let ring = |d: &mut Draws, angle: f32| {
            let lift = 0.5 * spread * d.signed();
            let flat = across * angle.cos() + across2 * angle.sin();
            flat * lift.cos() + aim * lift.sin()
        };
        const GOLDEN: f32 = 2.399_963; // radians
        let dir = match s.pattern {
            Pattern::Cone => cone(&mut d, aim),
            Pattern::Ring => ring(&mut d, GOLDEN * index as f32),
            Pattern::Spiral => ring(&mut d, core::f32::consts::FRAC_PI_6 * index as f32),
            Pattern::Pulsar => {
                let axis = if index.is_multiple_of(2) {
                    aim
                } else {
                    aim * -1.0
                };
                cone(&mut d, axis)
            }
        };
        // Spin turns the launch from straight out toward round the aim.
        let swirl = aim.cross(dir).unit();
        let turn = s.spin * core::f32::consts::FRAC_PI_2;
        let v = (dir * turn.cos() + swirl * turn.sin()) * s.speed;
        let x = dir * s.radius;

        let offset = snap(s.pitch_spread * d.signed(), s.scale);
        let wave = s.wave.0 + (s.wave.1 - s.wave.0) * d.unit();
        let db = s.level_db.0 + (s.level_db.1 - s.level_db.0) * d.unit();
        let detune = d.signed();
        let phase = d.unit();

        let p = &mut self.particles[slot];
        *p = Particle {
            state: State::Alive,
            x,
            v,
            a: sky.accel(x).0,
            age: 0.0,
            pitch: offset,
            wave,
            gain: exp(db * (core::f32::consts::LN_10 / 20.0)),
            detune,
            generation: !p.generation,
            shown: 0.0,
        };
        self.bank.start(slot, phase);
    }

    /// Kinetic and potential energy per unit mass of every living particle, in slot
    /// order (for tests).
    pub fn energies(&self, sky: &Sky) -> Vec<(f32, f32)> {
        self.particles
            .iter()
            .filter(|p| p.state == State::Alive)
            .map(|p| (0.5 * p.v.dot(p.v), sky.potential(p.x)))
            .collect()
    }

    /// Positions and velocities of every living particle (for tests).
    pub fn states(&self) -> Vec<(Vec3, Vec3)> {
        self.particles
            .iter()
            .filter(|p| p.state != State::Free)
            .map(|p| (p.x, p.v))
            .collect()
    }
}

impl Default for Cloud {
    fn default() -> Self {
        Self::new()
    }
}

/// While the key is down, a black hole doesn't swallow: a particle that reaches its
/// horizon is held on it (put back on the sphere, its inward speed taken away), so it
/// slides round the edge with whatever sideways speed it brought, pitched where the
/// horizon pitches it. At note-off the hold lets go and the hole swallows. Returns the
/// (half-step) velocity, changed if the particle was held.
fn hold(sky: &Sky, x: &mut Vec3, v: Vec3) -> Vec3 {
    let mut v = v;
    for planet in sky.planets.iter().filter(|p| p.kind == Kind::BlackHole) {
        // Just outside the horizon, so the capture test (distance < horizon) never fires.
        let edge = planet.reach * HORIZON * 1.001;
        let rel = *x - planet.position;
        let d = rel.length();
        if d < edge {
            let out = if d > 1e-6 {
                rel * (1.0 / d)
            } else {
                Vec3::new(0.0, 1.0, 0.0)
            };
            *x = planet.position + out * edge;
            let inward = v.dot(out);
            if inward < 0.0 {
                v = v - out * inward;
            }
        }
    }
    v
}

/// A particle's level over its life (0..1), before the planets and the listener.
///
/// ```text
///   Contour −1: ▇▅▃▂▁   (struck, falls over the life)
///   Contour  0: ▇▇▇▇▇   (flat; 4 ms fade-in, 10 ms fade-out)
///   Contour +1: ▂▅▇▅▂   (swells in and out)
/// ```
pub fn contour(age: f32, life: f32, c: f32) -> f32 {
    let t = (age / life).clamp(0.0, 1.0);
    let body = if c < 0.0 {
        let fall = (1.0 - t) * (1.0 - t);
        1.0 + (fall * fall - 1.0) * -c
    } else {
        1.0 + (4.0 * t * (1.0 - t) - 1.0) * c
    };
    // smoothstep: no corner where the fade-in ends.
    let x = (age / ONSET).min(1.0);
    let start = x * x * (3.0 - 2.0 * x);
    let end = ((life - age) / END_FADE).clamp(0.0, 1.0);
    body * start * end
}

/// Decay (nepers per harmonic) for a wave position: `decay_for_wave` with fast maths.
#[inline]
pub fn wave_decay(wave: f32) -> f32 {
    const LOG2_RATIO: f32 = -9.228_819; // log2(DECAY_SQUARE / DECAY_SINE)
    DECAY_SINE * exp2(wave.clamp(0.0, 1.0) * LOG2_RATIO)
}

/// δ² for a decay: `round2_for_decay` with fast maths.
#[inline]
pub fn round2(decay: f32) -> f32 {
    let d = decay.clamp(0.0, 9.0);
    let e = exp(d);
    let delta = 0.5 * (e - 1.0 / e);
    delta * delta
}

/// Turns a particle's place and state into its oscillator's target.
#[inline]
fn sound(p: &Particle, mods: &Mods, gain: f32, hz: f32, s: &Settings, ctx: &Context) -> Target {
    let heard = Listener::hear(ctx.right, ctx.forward, p.x, p.v);
    let closeness = (ctx.reference / heard.distance.max(0.05)).min(MAX_NEAR_GAIN);
    let distance_gain = 1.0 + (closeness - 1.0) * s.space;
    let air = s.space * AIR * (heard.distance / ctx.reference - 0.5).clamp(0.0, 1.0);

    // Doppler: f' = f · c / (c + v_r), with v_r (positive: receding) limited to ±c/2
    // so the ratio stays within 2/3 … 2.
    let v_r = (heard.receding * s.doppler).clamp(-0.5 * SOUND_SPEED, 0.5 * SOUND_SPEED);
    let doppler = SOUND_SPEED / (SOUND_SPEED + v_r);
    let semis = p.pitch + mods.tune + 0.5 * mods.detune * p.detune;
    let f = hz * semitones(semis.clamp(-96.0, 96.0)) * doppler / ctx.sample_rate;
    // Above 0.4 fs a particle fades out, and by 0.45 fs it is silent: nothing aliases.
    let top = ((0.45 - f) / 0.05).clamp(0.0, 1.0);
    let f = f.clamp(1.0e-5, 0.45);

    let wave = (p.wave + mods.wave - air).clamp(0.0, 1.0);
    let decay = wave_decay(wave).max(min_decay(f));
    let round2 = round2(decay);
    let shift = mods.shift.clamp(-0.85, 0.85);
    let norm = nxs_dsp::soft_square::norm(shift, round2);

    let level = gain * p.gain * distance_gain * mods.level.max(0.0) * top * norm;
    let pan = heard.pan.clamp(-1.0, 1.0);
    Target {
        increment: f,
        shift,
        round2,
        left: level * (0.5 * (1.0 - pan)).sqrt(),
        right: level * (0.5 * (1.0 + pan)).sqrt(),
        grit: mods.grit.clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nxs_dsp::soft_square::{DECAY_SQUARE, decay_for_wave, round2_for_decay};

    #[test]
    fn fast_wave_maths_match_the_reference() {
        for i in 0..=20 {
            let w = i as f32 / 20.0;
            assert!(
                (wave_decay(w) / decay_for_wave(w) - 1.0).abs() < 1e-4,
                "{w}"
            );
        }
        assert!((wave_decay(1.0) - DECAY_SQUARE).abs() < 1e-5);
        for d in [0.01_f32, 0.1, 1.0, 5.0, 9.0] {
            assert!((round2(d) / round2_for_decay(d) - 1.0).abs() < 1e-3, "{d}");
        }
    }

    #[test]
    fn contour_shapes() {
        assert_eq!(contour(0.5, 1.0, 0.0), 1.0);
        assert!(contour(0.001, 1.0, 0.0) < 0.5);
        assert!(contour(0.9, 1.0, -1.0) < 0.01);
        assert!(contour(0.05, 1.0, 1.0) < 0.25);
        assert!((contour(0.5, 1.0, 1.0) - 1.0).abs() < 1e-6);
        assert_eq!(contour(1.0, 1.0, 0.0), 0.0);
        assert!(contour(0.995, 1.0, 0.0) < 0.6);
    }
}
