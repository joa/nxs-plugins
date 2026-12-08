//! Boots & Cats Machine: a drum machine that is also a beatboxer.
//!
//! "Boots and cats" is what a mouth says to sound like a drum machine. This plugin
//! synthesises both ends, the mouth and the machine, for its three drums, and lets
//! each one sit anywhere in between:
//!
//! ```text
//!  sequencer (3 lanes × 16 steps, swing, length) ─┐   MIDI C1 / D1 / F#1 (A#1 open hat)
//!                                                  ▼
//!  BOOTS kick  ─ Morph ─ × Shape ─ Drive ─┬──────────────────────────┐
//!                                         └─ Rumble send ─ dark FDN ─ ducked ─┤
//!  AND hat     ─ Morph ─ × Shape ─────────────────────────────────────┤
//!  CATS snare  ─ Morph ─ × Shape ─┬──────────────────────────────────┤
//!                                 └─ Room send ─ small FDN ──────────┤
//!                                                                    ▼
//!                                       Saturate (cubic, makeup) ─ Level ─ out
//! ```
//!
//! Steps fire on the exact sample the song position puts them on (see [`clock`]); a
//! played note fires at block start, which is all the host offers (contract §4).
//! The shared ADSR ("Shape") runs on every hit; why and how is in
//! `docs/boots-and-cats-machine.md`.

pub mod and;
pub mod clock;
/// The kick, the snare and their parts live in `nxs_dsp::drums` (Hot Tin Roof plays
/// them too).
pub use nxs_dsp::drums::{boots, cats, parts};

use nxs::{Audio, EnvelopeParams, EnvelopeView, Host, Instrument, Plugin, SharedBuffer};
use nxs_dsp::fdn::{Fdn, FdnSettings};
use nxs_dsp::{Adsr, Smoothed, Svf, SvfCoefficients, TanhAdaa, db_to_gain};

use and::{And, AndSettings};
use boots::{Boots, BootsSettings};
use cats::{Cats, CatsSettings};
use clock::{Clock, Hits};
use parts::Drum;

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const LEVEL: u32 = 0;
    pub const SATURATE: u32 = 1;
    /// The factory pattern last picked (the UI applies it; the DSP ignores it).
    pub const PATTERN: u32 = 2;
    pub const SWING: u32 = 3;
    pub const LENGTH: u32 = 4;
    pub const BOOTS_MORPH: u32 = 5;
    pub const BOOTS_PITCH: u32 = 6;
    pub const BOOTS_BOOM: u32 = 7;
    pub const BOOTS_PUNCH: u32 = 8;
    pub const BOOTS_DRIVE: u32 = 9;
    pub const BOOTS_RUMBLE: u32 = 10;
    pub const AND_MORPH: u32 = 11;
    pub const AND_TONE: u32 = 12;
    pub const AND_DECAY: u32 = 13;
    pub const AND_OPEN: u32 = 14;
    pub const CATS_MORPH: u32 = 15;
    pub const CATS_TONE: u32 = 16;
    pub const CATS_SNAP: u32 = 17;
    pub const CATS_DECAY: u32 = 18;
    pub const CATS_ROOM: u32 = 19;
    /// The shared ADSR ("Shape") takes ids 20..=27.
    pub const SHAPE: u32 = 20;
    /// Steps: 16 per lane, 0 = off, 1 = on, 2 = accent.
    pub const BOOTS_STEPS: u32 = 28;
    pub const AND_STEPS: u32 = 44;
    pub const CATS_STEPS: u32 = 60;
}

const SHAPE: EnvelopeParams = EnvelopeParams::at(params::SHAPE);
pub const STEPS: usize = 16;
/// MIDI keys (General MIDI drum map; Studio may name them C1, D1, F#1 and A#1).
pub const KEY_BOOTS: u8 = 36;
pub const KEY_CATS: u8 = 38;
pub const KEY_AND_CLOSED: u8 = 42;
pub const KEY_AND_OPEN: u8 = 46;
/// Step velocities: a plain step, and an accented one.
pub const STEP_GAIN: f32 = 0.7;
pub const ACCENT_GAIN: f32 = 1.0;

/// Lane order everywhere: Boots, And, Cats.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Boots,
    And,
    Cats,
}

/// Rumble: a long, dark FDN under the kick, low-passed and ducked by each new kick.
const RUMBLE: FdnSettings = FdnSettings {
    rt60: 2.5,
    damping_hz: 400.0,
    lengths: [0.0471, 0.0593, 0.0713, 0.0829],
};
const RUMBLE_LOW_PASS_HZ: f32 = 180.0;
/// Rumble return level: full send on a long kick stays under 0 dBFS (test.mjs).
const RUMBLE_RETURN: f32 = 0.45;
/// The duck: how fast it pulls the rumble down on a kick, and lets it back.
const DUCK_ATTACK_SECONDS: f32 = 0.003;
const DUCK_RELEASE_SECONDS: f32 = 0.18;
/// Room: a small, bright FDN for the snare.
const ROOM: FdnSettings = FdnSettings {
    rt60: 0.7,
    damping_hz: 6000.0,
    lengths: [0.0173, 0.0211, 0.0259, 0.0293],
};
/// How long the club scene's "stomp" (and the hat and snare lights) take to fade.
const LIGHT_SECONDS: f32 = 0.18;

/// Everything the voices need from the params, read once per block.
#[derive(Clone, Copy)]
struct Settings {
    boots: BootsSettings,
    and: AndSettings,
    cats: CatsSettings,
    steps: [[u8; STEPS]; 3],
    swing: f64,
    length: usize,
}

impl Settings {
    fn read(host: &Host) -> Self {
        let p = |id: u32| host.param(id);
        let mut steps = [[0_u8; STEPS]; 3];
        for (lane, base) in [params::BOOTS_STEPS, params::AND_STEPS, params::CATS_STEPS]
            .into_iter()
            .enumerate()
        {
            for (step, value) in steps[lane].iter_mut().enumerate() {
                *value = p(base + step as u32).round().clamp(0.0, 2.0) as u8;
            }
        }
        Self {
            boots: BootsSettings {
                morph: p(params::BOOTS_MORPH),
                pitch: p(params::BOOTS_PITCH),
                boom: p(params::BOOTS_BOOM),
                punch: p(params::BOOTS_PUNCH),
            },
            and: AndSettings {
                morph: p(params::AND_MORPH),
                tone: p(params::AND_TONE),
                decay: p(params::AND_DECAY),
                open: p(params::AND_OPEN) >= 0.5,
            },
            cats: CatsSettings {
                morph: p(params::CATS_MORPH),
                tone: p(params::CATS_TONE),
                snap: p(params::CATS_SNAP),
                decay: p(params::CATS_DECAY),
            },
            steps,
            swing: (p(params::SWING) as f64 / 100.0).clamp(0.5, 0.75),
            length: (p(params::LENGTH).round() as usize).clamp(1, STEPS),
        }
    }
}

/// The master saturator: a cubic curve with makeup gain. Memoryless, so it adds no
/// latency (steps stay on their samples), and at 0 dB it is exactly a wire.
///
/// ```text
///   u = g·x,  a = 1 − 1/g
///   y = (u − a·u³/3) · g^(−0.6)    for |u| ≤ 1/√a  (the curve's slope reaches 0 there)
///     = ±(2/3)/√a · g^(−0.6)        beyond: a soft clip, flat but with no corner
/// ```
///
/// The makeup keeps the loudness: driving it squashes the peaks (the ceiling falls)
/// while the RMS stays within 3 dB (test.mjs). Below the knee a cubic makes only the
/// third harmonic; peaks driven past the knee are clipped, which makes more.
/// Makeup: the output is scaled by drive^(−this), measured to hold the loudness.
const MAKEUP_POWER: f32 = 0.6;

#[cfg(test)]
fn saturate(x: f32, gain: f32) -> f32 {
    Curve::new(gain).apply(x)
}

/// The saturator's curve at one linear gain (1 = 0 dB = a wire). Building it costs a
/// `powf` and a `sqrt`, so `render` keeps one and rebuilds it only while the
/// Saturate smoother moves.
#[derive(Clone, Copy)]
struct Curve {
    gain: f32,
    a: f32,
    knee: f32,
    makeup: f32,
}

impl Curve {
    fn new(gain: f32) -> Self {
        let a = 1.0 - 1.0 / gain;
        Self {
            gain,
            a,
            knee: if a > 0.0 { 1.0 / a.sqrt() } else { 0.0 },
            makeup: gain.powf(-MAKEUP_POWER),
        }
    }

    #[inline]
    fn apply(&self, x: f32) -> f32 {
        // At 0 dB or below it is a wire (a ≤ 0 there).
        if self.gain <= 1.0 || self.a <= 0.0 {
            return x;
        }
        let u = self.gain * x;
        let shaped = if u.abs() <= self.knee {
            u - self.a * u * u * u / 3.0
        } else {
            u.signum() * (2.0 / 3.0) * self.knee
        };
        shaped * self.makeup
    }
}

/// The kick's drive at one Drive amount: the gain into tanh, and its square root (half
/// the gain made up again). Kept like [`Curve`], rebuilt only while Drive moves.
#[derive(Clone, Copy)]
struct DriveGain {
    amount: f32,
    gain: f32,
    root: f32,
}

impl DriveGain {
    fn new(amount: f32) -> Self {
        // Up to +18 dB into tanh.
        let gain = db_to_gain(18.0 * amount);
        Self {
            amount,
            gain,
            root: gain.sqrt(),
        }
    }
}

pub struct BootsAndCats {
    rate: f32,
    clock: Clock,
    hits: Hits,
    adsr: Adsr,
    boots: Drum<Boots>,
    and: Drum<And>,
    cats: Drum<Cats>,
    /// Played notes wait here until the block they arrive before starts.
    pending: [Option<(Lane, f32, u8, bool)>; 8],
    drive: TanhAdaa,
    drive_amount: Smoothed,
    /// The drive gain at `drive_amount`'s current value.
    drive_gain: DriveGain,
    rumble: Fdn,
    rumble_send: Smoothed,
    rumble_low: [Svf; 2],
    rumble_low_coefficients: SvfCoefficients,
    duck: f32,
    duck_target: f32,
    duck_attack: f32,
    duck_release: f32,
    room: Fdn,
    room_send: Smoothed,
    saturate: Smoothed,
    /// The saturator curve at `saturate`'s current value.
    curve: Curve,
    level: Smoothed,
    // UI.
    shape_view: EnvelopeView,
    /// [stomp, hat light, snare light, playhead (−1 stopped), length, swing].
    club: SharedBuffer,
    /// [Pitch id, the kick's frequency now] while a machine kick sounds, else [−1, 0].
    modulation: SharedBuffer,
    lights: [f32; 3],
}

impl Plugin for BootsAndCats {
    const NUM_PARAMS: i32 = (params::CATS_STEPS + STEPS as u32) as i32;

    fn new(rate: f32, host: &Host) -> Self {
        let smooth = |value: f32| Smoothed::new(value, 0.02, rate);
        let coefficient = |seconds: f32| 1.0 - (-1.0 / (seconds * rate)).exp();
        Self {
            rate,
            clock: Clock::default(),
            hits: Hits::default(),
            adsr: Adsr::new(SHAPE.read(host, rate), rate),
            boots: Drum::new(rate),
            and: Drum::new(rate),
            cats: Drum::new(rate),
            pending: [None; 8],
            drive: TanhAdaa::default(),
            drive_amount: smooth(host.param(params::BOOTS_DRIVE)),
            drive_gain: DriveGain::new(host.param(params::BOOTS_DRIVE)),
            rumble: Fdn::new(RUMBLE, rate),
            rumble_send: smooth(host.param(params::BOOTS_RUMBLE)),
            rumble_low: [Svf::default(); 2],
            rumble_low_coefficients: SvfCoefficients::resonance(
                RUMBLE_LOW_PASS_HZ,
                RUMBLE_LOW_PASS_HZ * 1.41,
                rate,
            ),
            duck: 1.0,
            duck_target: 1.0,
            duck_attack: coefficient(DUCK_ATTACK_SECONDS),
            duck_release: coefficient(DUCK_RELEASE_SECONDS),
            room: Fdn::new(ROOM, rate),
            room_send: smooth(host.param(params::CATS_ROOM)),
            saturate: smooth(db_to_gain(host.param(params::SATURATE))),
            curve: Curve::new(db_to_gain(host.param(params::SATURATE))),
            level: smooth(db_to_gain(host.param(params::LEVEL))),
            shape_view: EnvelopeView::new(SHAPE, 3),
            club: SharedBuffer::expose("club", 6).0,
            modulation: SharedBuffer::expose("modulation", 2).0,
            lights: [0.0; 3],
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.frames();
        let settings = Settings::read(host);
        self.adsr.set(SHAPE.read(host, self.rate), self.rate);
        self.drive_amount
            .set_target(host.param(params::BOOTS_DRIVE));
        self.rumble_send
            .set_target(host.param(params::BOOTS_RUMBLE));
        self.room_send.set_target(host.param(params::CATS_ROOM));
        self.saturate
            .set_target(db_to_gain(host.param(params::SATURATE)));
        self.level.set_target(db_to_gain(host.param(params::LEVEL)));

        // Played notes act at block start (contract §4: no sample offsets).
        for i in 0..self.pending.len() {
            if let Some((lane, gain, key, open)) = self.pending[i].take() {
                let mut s = settings;
                s.and.open = open;
                self.trigger(lane, &s, gain, Some(key));
            }
        }

        let transport = host.transport();
        self.clock.advance(
            transport.position_quarters,
            transport.samples_per_quarter,
            frames,
            settings.length,
            settings.swing,
            &mut self.hits,
        );

        // Render up to each step, fire it, carry on.
        let mut start = 0;
        for i in 0..self.hits.as_slice().len() {
            let hit = self.hits.as_slice()[i];
            self.render(audio.out_left, audio.out_right, start, hit.offset);
            for (lane_index, lane) in [Lane::Boots, Lane::And, Lane::Cats].into_iter().enumerate() {
                let gain = match settings.steps[lane_index][hit.step] {
                    1 => STEP_GAIN,
                    2 => ACCENT_GAIN,
                    _ => continue,
                };
                self.trigger(lane, &settings, gain, None);
            }
            start = hit.offset;
        }
        self.render(audio.out_left, audio.out_right, start, frames);

        self.update_ui(frames, &settings);
    }

    /// The transport stopped, or an offline render starts or ends: from here on it
    /// must play exactly as a fresh instance would with these params (contract §4).
    fn reset(&mut self) {
        // A glide still running at the stop would colour the next play's first hits.
        for smoothed in [
            &mut self.drive_amount,
            &mut self.rumble_send,
            &mut self.room_send,
            &mut self.saturate,
            &mut self.level,
        ] {
            smoothed.settle();
        }
        self.boots.reset();
        self.and.reset();
        self.cats.reset();
        self.rumble.reset();
        self.room.reset();
        for f in &mut self.rumble_low {
            f.reset();
        }
        self.drive.reset();
        self.duck = 1.0;
        self.duck_target = 1.0;
        self.clock.stop();
        self.pending = [None; 8];
        self.lights = [0.0; 3];
    }
}

impl Instrument for BootsAndCats {
    fn note_on(&mut self, key: u8, velocity: u8) {
        let (lane, open) = match key {
            KEY_BOOTS => (Lane::Boots, false),
            KEY_CATS => (Lane::Cats, false),
            KEY_AND_CLOSED => (Lane::And, false),
            KEY_AND_OPEN => (Lane::And, true),
            _ => return,
        };
        if let Some(slot) = self.pending.iter_mut().find(|p| p.is_none()) {
            *slot = Some((lane, velocity as f32 / 127.0, key, open));
        }
    }

    fn note_off(&mut self, key: u8) {
        self.boots.release(key);
        self.and.release(key);
        self.cats.release(key);
    }
}

impl BootsAndCats {
    fn trigger(&mut self, lane: Lane, settings: &Settings, gain: f32, key: Option<u8>) {
        match lane {
            Lane::Boots => {
                self.boots.hit(&settings.boots, gain, key, self.rate);
                // The rumble ducks under the new kick.
                self.duck_target = 0.0;
                self.lights[0] = 1.0;
            }
            Lane::And => {
                // One hat: a new hit (closed or open) cuts the last, as the closed hat
                // chokes the open one on the machine.
                self.and.hit(&settings.and, gain, key, self.rate);
                self.lights[1] = 1.0;
            }
            Lane::Cats => {
                self.cats.hit(&settings.cats, gain, key, self.rate);
                self.lights[2] = 1.0;
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32], from: usize, to: usize) {
        for i in from..to {
            let drive = self.drive_amount.tick();
            if drive != self.drive_gain.amount {
                self.drive_gain = DriveGain::new(drive);
            }
            let mut kick = self.boots.tick(&self.adsr);
            if drive > 0.0 {
                // Up to +18 dB into tanh, with half the gain made up again.
                let DriveGain { gain, root, .. } = self.drive_gain;
                let driven = self.drive.tick(kick * gain) / root;
                kick += drive.min(1.0) * (driven - kick);
            } else {
                self.drive.follow(kick);
            }
            let hat = self.and.tick(&self.adsr);
            let snare = self.cats.tick(&self.adsr);

            // Rumble: the reverb's own decay, dark, then ducked by every new kick.
            let (rl, rr) = self.rumble.tick(kick * self.rumble_send.tick());
            let rl = self.rumble_low[0].resonate(rl, self.rumble_low_coefficients);
            let rr = self.rumble_low[1].resonate(rr, self.rumble_low_coefficients);
            for f in &mut self.rumble_low {
                f.flush();
            }
            if self.duck_target == 0.0 {
                self.duck += (0.0 - self.duck) * self.duck_attack;
                if self.duck < 0.05 {
                    self.duck_target = 1.0;
                }
            } else {
                self.duck += (1.0 - self.duck) * self.duck_release;
                if 1.0 - self.duck < 1e-6 {
                    self.duck = 1.0;
                }
            }
            let (ml, mr) = self.room.tick(snare * self.room_send.tick());

            let dry = kick + hat + snare;
            let saturate = self.saturate.tick();
            if saturate != self.curve.gain {
                self.curve = Curve::new(saturate);
            }
            let level = self.level.tick();
            left[i] = level * self.curve.apply(dry + RUMBLE_RETURN * self.duck * rl + ml);
            right[i] = level * self.curve.apply(dry + RUMBLE_RETURN * self.duck * rr + mr);
        }
    }

    fn update_ui(&mut self, frames: usize, settings: &Settings) {
        let fall = (-(frames as f32) / (LIGHT_SECONDS * self.rate)).exp();
        for light in &mut self.lights {
            *light *= fall;
            if *light < 0.02 {
                *light = 0.0;
            }
        }
        let playhead = self.clock.playhead().map_or(-1.0, |s| s as f32);
        let club = self.club.as_mut_slice();
        club[0] = self.lights[0];
        club[1] = self.lights[1];
        club[2] = self.lights[2];
        club[3] = playhead;
        club[4] = settings.length as f32;
        club[5] = settings.swing as f32;

        let modulation = self.modulation.as_mut_slice();
        match self.boots.sounding() {
            Some(kick) if kick.machine_share() > 0.0 => {
                modulation[0] = params::BOOTS_PITCH as f32;
                modulation[1] = kick.frequency();
            }
            _ => {
                modulation[0] = -1.0;
                modulation[1] = 0.0;
            }
        }

        self.shape_view.show(0, self.boots.shape(), &self.adsr);
        self.shape_view.show(1, self.and.shape(), &self.adsr);
        self.shape_view.show(2, self.cats.shape(), &self.adsr);
    }
}

nxs::export_instrument!(BootsAndCats);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturation_is_a_wire_at_0_db_and_bounded_above() {
        for x in [-1.5, -0.3, 0.0, 0.2, 1.0] {
            assert_eq!(Curve::new(1.0).apply(x), x);
        }
        let g = db_to_gain(24.0);
        let mut previous = f32::NEG_INFINITY;
        for i in -400..=400 {
            let y = saturate(i as f32 / 100.0, g);
            assert!(y >= previous - 1e-6, "monotone");
            assert!(y.abs() <= 1.0);
            previous = y;
        }
        // Small signals rise by drive^0.4 after makeup: +4.8 dB at 12 dB of drive.
        let small = saturate(0.001, db_to_gain(12.0)) / 0.001;
        assert!((small - db_to_gain(4.8)).abs() < 0.01, "{small}");
    }
}
