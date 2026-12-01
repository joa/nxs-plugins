//! Param ids (they must match `plugin.json`) and the settings read from them.

use crate::sky::{Kind, PLANETS, PULL_SCALE, Planet, Sky};
use nxs::{EnvelopeParams, Host};

pub const VOLUME: u32 = 0;
pub const SEED: u32 = 1;
pub const SPACE: u32 = 2;
pub const DOPPLER: u32 = 3;
pub const MODE: u32 = 4;
pub const COUNT: u32 = 5;
pub const RATE: u32 = 6;
pub const LIFE: u32 = 7;
pub const CONTOUR: u32 = 8;
pub const SPEED: u32 = 9;
pub const GRAVITY: u32 = 10;
pub const SPIN: u32 = 11;
pub const SPREAD: u32 = 12;
pub const PATTERN: u32 = 13;
pub const TILT: u32 = 14;
pub const RADIUS: u32 = 15;
pub const WAVE_MIN: u32 = 16;
pub const WAVE_MAX: u32 = 17;
pub const LEVEL_MIN: u32 = 18;
pub const LEVEL_MAX: u32 = 19;
pub const PITCH_SPREAD: u32 = 20;
pub const SCALE: u32 = 21;
/// The shared amplitude ADSR, on each voice's sum: ids 22..=29.
pub const AMP_ENVELOPE: u32 = 22;
/// Five planets of [`PLANET_PARAMS`] ids each: 30..=74.
pub const PLANET_BASE: u32 = 30;
pub const PLANET_PARAMS: u32 = 9;
pub mod planet {
    pub const TYPE: u32 = 0;
    pub const PULL: u32 = 1;
    pub const REACH: u32 = 2;
    pub const CURVE: u32 = 3;
    pub const FAR: u32 = 4;
    pub const NEAR: u32 = 5;
    pub const ORBIT: u32 = 6;
    pub const ANGLE: u32 = 7;
    pub const HEIGHT: u32 = 8;
}
/// Bars (of four quarters) for one turn of a planet at orbit 1: index into
/// [`ORBIT_BARS`] (0 = planets stand still).
pub const ORBITS: u32 = PLANET_BASE + PLANET_PARAMS * PLANETS as u32;
/// Off: a note sounds the same every time. On: its cloud also depends on the bar it
/// starts in (or, stopped, on how many notes came before it since the last reset).
pub const VARY: u32 = ORBITS + 1;
/// Each voice's filter (design §13): a low-pass after a tanh drive.
pub const CUTOFF: u32 = 77;
pub const RESONANCE: u32 = 78;
pub const DRIVE: u32 = 79;
/// Octaves the filter envelope moves the cutoff at its peak (±).
pub const FILTER_ENV: u32 = 80;
/// 0..1: how much the cutoff follows the key (1 = an octave per octave, from C4).
pub const KEY_TRACK: u32 = 81;
/// Octaves the LFO moves the cutoff (±).
pub const LFO_CUTOFF: u32 = 82;
/// The shared filter ADSR: ids 83..=90.
pub const FILTER_ENVELOPE: u32 = 83;
/// The shared LFO block: ids 91..=100.
pub const LFO: u32 = 91;
/// Which factory preset the UI last applied (it applies it; the DSP ignores it).
pub const PRESET: u32 = LFO + nxs::lfo::COUNT;
pub const NUM_PARAMS: u32 = PRESET + 1;

pub const FILTER: EnvelopeParams = EnvelopeParams::at(FILTER_ENVELOPE);
pub const LFO_PARAMS: nxs::LfoParams = nxs::LfoParams::at(LFO);

/// The Orbits choices, in bars; 0 is "Still".
pub const ORBIT_BARS: [f32; 8] = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];

pub const AMP: EnvelopeParams = EnvelopeParams::at(AMP_ENVELOPE);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Burst,
    Stream,
}

/// Where particles are born and which way they go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Random directions in a cone around the aim (Spread 180° = every direction).
    Cone,
    /// Evenly round a ring across the aim (the golden angle apart).
    Ring,
    /// Round the ring in order, 30° apart: a stream draws spiral arms.
    Spiral,
    /// Along the aim, alternately forward and back: two jets.
    Pulsar,
}

/// Note-relative scales for Pitch spread (semitones in an octave).
pub const SCALES: [&[f32]; 7] = [
    &[],                                                 // Off: no snapping
    &[0., 1., 2., 3., 4., 5., 6., 7., 8., 9., 10., 11.], // Chromatic
    &[0., 2., 4., 5., 7., 9., 11.],                      // Major
    &[0., 2., 3., 5., 7., 8., 10.],                      // Minor
    &[0., 2., 4., 7., 9.],                               // Pentatonic
    &[0., 7.],                                           // Fifths
    &[0.],                                               // Octaves
];

/// The filter's params.
#[derive(Clone, Copy, Debug)]
pub struct Filter {
    pub cutoff: f32,
    pub resonance: f32,
    pub drive: f32,
    pub envelope_octaves: f32,
    pub key_track: f32,
    pub lfo_octaves: f32,
}

impl Filter {
    /// Where the cutoff is, Hz, for a filter envelope level (0..1), an LFO output
    /// (−1..1, after its polarity and fade-in) and a key. Within 20 Hz … 0.45 fs.
    /// `planets` is the octaves the Cutoff planets add for this voice.
    pub fn cutoff_hz(
        &self,
        envelope: f32,
        lfo: f32,
        key: u8,
        planets: f32,
        sample_rate: f32,
    ) -> f32 {
        let octaves = planets
            + self.envelope_octaves * envelope
            + self.lfo_octaves * lfo
            + self.key_track * (key as f32 - 60.0) / 12.0;
        (self.cutoff * crate::fast::exp2(octaves.clamp(-20.0, 20.0)))
            .clamp(20.0, 0.45 * sample_rate)
    }

    /// The SVF's damping: 2 (no peak) down to 0.04 (Q 25, close to ringing).
    /// `planets` is the resonance the Resonance planets add for this voice.
    pub fn damping(&self, planets: f32) -> f32 {
        2.0 * (1.0 - 0.98 * self.resonance_with(planets))
    }

    /// Resonance (0..1) with what the planets add.
    pub fn resonance_with(&self, planets: f32) -> f32 {
        (self.resonance + planets).clamp(0.0, 1.0)
    }

    /// Gain into the tanh (0 … +24 dB), and back out at half that in dB, so Drive
    /// changes the colour more than the level.
    pub fn drive_gains(&self) -> (f32, f32) {
        let into = nxs_dsp::db_to_gain(24.0 * self.drive);
        (into, 1.0 / into.sqrt())
    }
}

/// Everything the params say, read once whenever a param or the tempo changes.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub volume: f32,
    pub seed: u32,
    pub space: f32,
    pub doppler: f32,
    pub mode: Mode,
    pub count: usize,
    pub rate: f32,
    pub life: f32,
    pub contour: f32,
    pub speed: f32,
    pub spin: f32,
    pub spread_degrees: f32,
    pub pattern: Pattern,
    pub tilt_degrees: f32,
    pub radius: f32,
    pub wave: (f32, f32),
    pub level_db: (f32, f32),
    pub pitch_spread: f32,
    pub scale: usize,
    pub vary: bool,
    pub filter: Filter,
    /// The sky with every planet at its song-position-0 place; [`Sky::at`] moves them.
    pub sky: Sky,
}

impl Settings {
    pub fn read(host: &Host) -> Self {
        let p = |id| host.param(id);
        let index = |id, n: usize| (p(id).round().max(0.0) as usize).min(n - 1);
        let mut sky = Sky::new();
        sky.emitter_gm = p(GRAVITY).max(0.0);
        let bars = ORBIT_BARS[index(ORBITS, ORBIT_BARS.len())];
        let quarters = (bars > 0.0).then_some(4.0 * bars);
        for (i, planet) in sky.planets.iter_mut().enumerate() {
            let q = |o| p(PLANET_BASE + PLANET_PARAMS * i as u32 + o);
            let (orbit, angle, height) = (
                q(planet::ORBIT).max(0.0),
                q(planet::ANGLE).to_radians(),
                q(planet::HEIGHT),
            );
            *planet = Planet {
                kind: Kind::from_index(q(planet::TYPE)),
                position: Planet::place(orbit, angle, height),
                orbit,
                height,
                angle,
                turn: Planet::turn_per_quarter(orbit, quarters),
                gm: q(planet::PULL).clamp(-1.0, 1.0) * PULL_SCALE,
                reach: q(planet::REACH).max(0.05),
                curve: Planet::curve_k(q(planet::CURVE)),
                far: q(planet::FAR).clamp(-1.0, 1.0),
                near: q(planet::NEAR).clamp(-1.0, 1.0),
            };
        }
        Self {
            volume: nxs_dsp::db_to_gain(p(VOLUME)),
            seed: p(SEED).round().max(0.0) as u32,
            space: p(SPACE).clamp(0.0, 1.0),
            doppler: p(DOPPLER).clamp(0.0, 1.0),
            mode: if index(MODE, 2) == 0 {
                Mode::Burst
            } else {
                Mode::Stream
            },
            count: (p(COUNT).round().max(1.0) as usize).min(crate::PARTICLES),
            rate: p(RATE).clamp(0.1, 200.0),
            life: p(LIFE).clamp(0.02, 60.0),
            contour: p(CONTOUR).clamp(-1.0, 1.0),
            speed: p(SPEED).clamp(0.0, 8.0),
            spin: p(SPIN).clamp(-1.0, 1.0),
            spread_degrees: p(SPREAD).clamp(0.0, 180.0),
            pattern: match index(PATTERN, 4) {
                0 => Pattern::Cone,
                1 => Pattern::Ring,
                2 => Pattern::Spiral,
                _ => Pattern::Pulsar,
            },
            tilt_degrees: p(TILT).clamp(0.0, 180.0),
            radius: p(RADIUS).clamp(0.0, 1.5),
            wave: (p(WAVE_MIN).clamp(0.0, 1.0), p(WAVE_MAX).clamp(0.0, 1.0)),
            level_db: (p(LEVEL_MIN).min(0.0), p(LEVEL_MAX).min(0.0)),
            pitch_spread: p(PITCH_SPREAD).clamp(0.0, 48.0),
            scale: index(SCALE, SCALES.len()),
            vary: p(VARY) >= 0.5,
            filter: Filter {
                cutoff: p(CUTOFF).clamp(20.0, 20000.0),
                resonance: p(RESONANCE).clamp(0.0, 1.0),
                drive: p(DRIVE).clamp(0.0, 1.0),
                envelope_octaves: p(FILTER_ENV).clamp(-7.0, 7.0),
                key_track: p(KEY_TRACK).clamp(0.0, 1.0),
                lfo_octaves: p(LFO_CUTOFF).clamp(-4.0, 4.0),
            },
            sky,
        }
    }
}

/// Snaps a pitch offset (semitones from the note) to the nearest note of `scale`.
pub fn snap(offset: f32, scale: usize) -> f32 {
    let degrees = SCALES[scale.min(SCALES.len() - 1)];
    if degrees.is_empty() {
        return offset;
    }
    let octave = (offset / 12.0).floor();
    let within = offset - 12.0 * octave;
    let mut best = 0.0_f32;
    let mut gap = f32::INFINITY;
    for &d in degrees.iter().chain(core::iter::once(&12.0)) {
        if (within - d).abs() < gap {
            gap = (within - d).abs();
            best = d;
        }
    }
    12.0 * octave + best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping() {
        assert_eq!(snap(5.4, 0), 5.4);
        assert_eq!(snap(5.4, 4), 4.0); // pentatonic: 4 is nearer than 7
        assert_eq!(snap(-1.2, 4), 0.0);
        assert_eq!(snap(-2.6, 4), -3.0); // 9 in the octave below
        assert_eq!(snap(11.8, 6), 12.0);
        assert_eq!(snap(6.6, 5), 7.0);
    }
}
