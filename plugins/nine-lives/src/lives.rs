//! The nine lives: what an echo is reborn as.
//!
//! Every life is shared code from `nxs-dsp`, set once here. Each takes a stereo echo
//! and gives one back, sample by sample:
//!
//! | Life     | What it is                                                          |
//! |----------|---------------------------------------------------------------------|
//! | Clean    | the echo as it was                                                  |
//! | Crush    | a bitcrush whose grid follows the echo's level (5 bits, held 3×)    |
//! | Vowel    | the echo sung through a vocal tract on one vowel                    |
//! | Whisker  | the echo plucking a string's modes at the Whisker Note              |
//! | Thin     | a telephone band, 500–2500 Hz                                       |
//! | Saturate | a cubic soft clip, 24 dB of drive and back down, ADAA at 2×        |
//! | Dark     | a 24 dB/oct ladder low-pass at 1.5 kHz                              |
//! | Wobble   | the bucket-brigade chorus, mode I                                   |
//! | Ghost    | a feedback-delay reverb, 1.5 s, washed from the echo's middle       |
//!
//! Loudness is not set here. Each life has a static trim (its loudness on pink noise,
//! [`static_trim_db`]) where the tap's [`LevelMatch`](nxs_dsp::level_match::LevelMatch)
//! starts, and the match keeps the life as loud as its input from there.
//!
//! Wobble and Ghost leave a little DC (−71 and −66 dBFS in the life sheets), and so
//! does Crush (−72 dBFS: products of its hold rate land on 0 Hz), so all three end
//! in a 10 Hz high-pass. Ghost's first reflection arrives 29.7 ms late; the tap
//! reads that much earlier ([`latency`]), so its echo still lands on the beat.
//!
//! Saturate is the cubic soft clip with ADAA (`nxs_dsp::Saturator`, scaled to clip
//! at ±1) at twice the rate and 24 dB of drive, between a short 27-tap halfband pair
//! designed for 60 dB (−0.5 dB at 19 kHz, −1.6 dB at 20 kHz). Folded partials on a
//! −12 dBFS sine: −76, −69 and −55 dB at 2.5, 5 and 10 kHz. The alternatives measured
//! (`tools/nine-lives-lab/examples/saturate_aliasing.rs`, `saturate_cost.rs`): tanh
//! with ADAA at 1× leaves −37 dB at 5 kHz; at 2× it passes, but its transcendentals
//! cost 9× the cubic's, and nine echoes of it in stereo broke the CPU budget; plain
//! tanh at 2× leaves −33 dB at 10 kHz. The pair and ADAA's half sample at 2× delay it
//! by 12.75 samples, so its tap reads 13 early.

use nxs_dsp::Saturator;
use nxs_dsp::biquad::{Biquad, Coefficients, Shape};
use nxs_dsp::chorus::{Chorus, Mode as ChorusMode};
use nxs_dsp::crush::LevelCrush;
use nxs_dsp::fdn::{Fdn, FdnSettings};
use nxs_dsp::ladder::{Ladder, LadderCoefficients};
use nxs_dsp::materials::{MAX_MODES, Material};
use nxs_dsp::modal::{self, LANE, ModalBank};
use nxs_dsp::oversample::{Down, Up, halfband};
use nxs_dsp::svf::{Svf, SvfCoefficients};
use nxs_dsp::vocal::phonemes::{Row, Targets};
use nxs_dsp::vocal::tract::{CONTROL_BLOCK, Tract, TractSetting};

/// The lives, in the order of each Echo param's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clean,
    Crush,
    Vowel,
    Whisker,
    Thin,
    Saturate,
    Dark,
    Wobble,
    Ghost,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Clean,
        Kind::Crush,
        Kind::Vowel,
        Kind::Whisker,
        Kind::Thin,
        Kind::Saturate,
        Kind::Dark,
        Kind::Wobble,
        Kind::Ghost,
    ];

    pub fn from_param(value: f32) -> Self {
        Self::ALL[(value.round().max(0.0) as usize).min(8)]
    }
}

/// The vowels of the Vowel param, in its order.
pub const VOWELS: [Row; 5] = [Row::AA, Row::EH, Row::EE, Row::OH, Row::OO];

/// The pitch the tract is tuned for (C3): its targets move with the sung pitch, and
/// an echo has none, so the table's lowest row is used as it stands.
const VOWEL_F0: f32 = 130.81;

// Settings, each fixed by the life sheets and the agreed journey.
const CRUSH_BITS: u32 = 5;
const CRUSH_HOLD_AT_48K: f32 = 3.0;
const WHISKER_MATERIAL: Material = Material::String;
const WHISKER_DECAY: f64 = 1.2;
const THIN_LOW: f64 = 500.0;
const THIN_HIGH: f32 = 2500.0;
const SATURATE_DRIVE_DB: f32 = 24.0;
/// `Saturator` clips at ±2/3 for inputs beyond ±1; Saturate scales it to clip at ±1
/// with slope 1 at zero: in by 1/1.5, out by 1.5.
const SATURATOR_CLIP: f32 = 1.5;
/// Saturate's halfband pair: 27 taps, 60 dB (enough for the aliasing thresholds).
const SATURATE_TAPS: usize = 27;
const SATURATE_ATTENUATION: f64 = 60.0;
/// Saturate's delay in host samples: the pair (27 − 2 = 25 at 2×, 12.5 here) and ADAA's
/// half sample at 2× (0.25), rounded.
const SATURATE_LATENCY: usize = 13;
const DARK_CUTOFF: f32 = 1500.0;
const DARK_FEEDBACK: f32 = 2.0;
const GHOST_RT60: f32 = 1.5;
const GHOST_DAMPING: f32 = 4000.0;
const GHOST_LENGTHS: [f32; 4] = [0.0297, 0.0371, 0.0411, 0.0437];
const DC_CORNER: f64 = 10.0;

/// The trim (dB) that puts each life at its input's loudness on pink noise: where
/// the loudness match starts. Measured by `tests/lives.rs`, which fails if a value
/// is more than 1 dB off; Vowel's depends on the vowel.
pub fn static_trim_db(kind: Kind, vowel: usize) -> f32 {
    match kind {
        Kind::Clean => 0.0,
        Kind::Crush => STATIC_TRIMS[0],
        Kind::Vowel => VOWEL_TRIMS[vowel.min(4)],
        Kind::Whisker => STATIC_TRIMS[1],
        Kind::Thin => STATIC_TRIMS[2],
        Kind::Saturate => STATIC_TRIMS[3],
        Kind::Dark => STATIC_TRIMS[4],
        Kind::Wobble => STATIC_TRIMS[5],
        Kind::Ghost => STATIC_TRIMS[6],
    }
}

/// Crush, Whisker, Thin, Saturate, Dark, Wobble, Ghost.
pub const STATIC_TRIMS: [f32; 7] = [0.8, -2.4, 7.6, 6.2, 14.5, 0.6, 5.0];
/// Ah, Eh, Ee, Oh, Oo.
pub const VOWEL_TRIMS: [f32; 5] = [-10.0, -3.2, 6.1, -3.8, 4.7];

/// How much earlier a tap reads for this life, in samples, so the life's output
/// lands where a clean echo would.
pub fn latency(kind: Kind, sample_rate: f32) -> usize {
    match kind {
        Kind::Ghost => (GHOST_LENGTHS[0] * sample_rate).round() as usize,
        Kind::Saturate => SATURATE_LATENCY,
        _ => 0,
    }
}

/// A tap's lives: one of each, so any echo can be any life without allocating.
pub struct Lives {
    rate: f32,
    crush: LevelCrush,
    crush_hold: u32,
    targets: Targets,
    vowel: TractSetting,
    tracts: [Tract; 2],
    vowel_count: usize,
    whisker: [ModalBank; 2],
    whisker_lanes: usize,
    whisker_input: [f32; MAX_MODES],
    thin_high_pass: [Biquad; 2],
    thin_low_pass: [Svf; 2],
    thin_coefficients: SvfCoefficients,
    /// On the heap: built by value, the filter rings would pass through the 64 KiB
    /// stack with the rest of a tap.
    saturate: [Saturator; 2],
    saturate_up: Box<[Up; 2]>,
    saturate_down: Box<[Down; 2]>,
    saturate_gain: f32,
    saturate_inverse: f32,
    dark: [Ladder; 2],
    dark_coefficients: LadderCoefficients,
    chorus: Chorus,
    ghost: Fdn,
    /// 10 Hz high-passes after Crush, Wobble and Ghost.
    dc: [[Biquad; 2]; 3],
    dc_coefficients: Coefficients,
}

impl Lives {
    /// Allocates; call from `Plugin::new`.
    pub fn new(sample_rate: f32, vowel: usize, whisker_hz: f32) -> Self {
        let rate = sample_rate;
        let saturate_taps = halfband(SATURATE_TAPS, SATURATE_ATTENUATION);
        let targets = Targets::builtin();
        let high_pass = Coefficients::matched(
            Shape::HighPass {
                hz: THIN_LOW,
                q: core::f64::consts::FRAC_1_SQRT_2,
            },
            rate as f64,
        );
        let dc_coefficients = Coefficients::matched(
            Shape::HighPass {
                hz: DC_CORNER,
                q: core::f64::consts::FRAC_1_SQRT_2,
            },
            rate as f64,
        );
        let lanes = MAX_MODES.div_ceil(LANE);
        let mut lives = Self {
            rate,
            crush: LevelCrush::new(rate),
            crush_hold: (CRUSH_HOLD_AT_48K * rate / 48_000.0).round().max(1.0) as u32,
            vowel: targets.setting(VOWELS[vowel.min(4)], VOWEL_F0, 1.0),
            targets,
            tracts: Default::default(),
            vowel_count: 0,
            whisker: [ModalBank::new(lanes), ModalBank::new(lanes)],
            whisker_lanes: lanes,
            whisker_input: [0.0; MAX_MODES],
            thin_high_pass: [Biquad::new(high_pass), Biquad::new(high_pass)],
            thin_low_pass: Default::default(),
            thin_coefficients: SvfCoefficients {
                g: (core::f32::consts::PI * THIN_HIGH / rate).tan(),
                k: core::f32::consts::SQRT_2,
            },
            saturate: Default::default(),
            saturate_up: Box::new([Up::new(&saturate_taps), Up::new(&saturate_taps)]),
            saturate_down: Box::new([Down::new(&saturate_taps), Down::new(&saturate_taps)]),
            saturate_gain: nxs_dsp::db_to_gain(SATURATE_DRIVE_DB) / SATURATOR_CLIP,
            saturate_inverse: SATURATOR_CLIP / nxs_dsp::db_to_gain(SATURATE_DRIVE_DB),
            dark: Default::default(),
            dark_coefficients: LadderCoefficients::new(DARK_CUTOFF, DARK_FEEDBACK, rate),
            chorus: Chorus::new(rate, ChorusMode::One),
            ghost: Fdn::new(
                FdnSettings {
                    rt60: GHOST_RT60,
                    damping_hz: GHOST_DAMPING,
                    lengths: GHOST_LENGTHS,
                },
                rate,
            ),
            dc: [[Biquad::new(dc_coefficients); 2]; 3],
            dc_coefficients,
        };
        lives.tune_whisker(whisker_hz);
        lives
    }

    /// Sets the vowel (an index into [`VOWELS`]). Takes effect at the tract's next
    /// control block, gliding as Nyan Vocalist's does.
    pub fn set_vowel(&mut self, vowel: usize) {
        self.vowel = self.targets.setting(VOWELS[vowel.min(4)], VOWEL_F0, 1.0);
    }

    /// Tunes the whisker's modes to `hz`: every mode at note × its measured ratio,
    /// T60 = 1.2 s × its measured relative decay, equal amplitudes at unit energy.
    pub fn tune_whisker(&mut self, hz: f32) {
        let modes = WHISKER_MATERIAL.modes_at(hz as f64);
        let m = modes.as_slice();
        let a = 1.0 / (m.len() as f32).sqrt();
        for bank in &mut self.whisker {
            for k in 0..self.whisker_lanes * LANE {
                match m.get(k) {
                    Some(&(ratio, relative)) => {
                        // Modes above 0.45 of the rate are left silent.
                        let f = (hz as f64 * ratio) as f32;
                        let p = if f < 0.45 * self.rate {
                            modal::pole(f, (WHISKER_DECAY * relative) as f32, self.rate)
                        } else {
                            (0.0, 0.0)
                        };
                        let r = (p.0 * p.0 + p.1 * p.1).sqrt();
                        bank.set_pole(k, p);
                        bank.set_input(
                            k,
                            if r > 0.0 {
                                modal::unit_energy_gain(r) * a
                            } else {
                                0.0
                            },
                        );
                        bank.set_output(k, 1.0, 0.0);
                    }
                    None => {
                        bank.set_pole(k, (0.0, 0.0));
                        bank.set_input(k, 0.0);
                        bank.set_output(k, 0.0, 0.0);
                    }
                }
            }
        }
    }

    /// One stereo sample through `kind`.
    #[inline]
    pub fn tick(&mut self, kind: Kind, x: [f32; 2]) -> [f32; 2] {
        match kind {
            Kind::Clean => x,
            Kind::Crush => {
                let [l, r] = self.crush.tick(x, CRUSH_BITS, self.crush_hold);
                [self.dc[2][0].tick(l), self.dc[2][1].tick(r)]
            }
            Kind::Vowel => {
                if self.vowel_count == 0 {
                    for t in &mut self.tracts {
                        t.target(&self.vowel, self.rate);
                    }
                }
                self.vowel_count = (self.vowel_count + 1) % CONTROL_BLOCK;
                [
                    self.tracts[0].tick(x[0], 0.0, 0.0),
                    self.tracts[1].tick(x[1], 0.0, 0.0),
                ]
            }
            Kind::Whisker => {
                let lanes = 0..self.whisker_lanes;
                let n = self.whisker_lanes;
                self.whisker_input[..n].fill(x[0]);
                let l = self.whisker[0]
                    .tick(lanes.clone(), &self.whisker_input[..n])
                    .0;
                self.whisker_input[..n].fill(x[1]);
                let r = self.whisker[1].tick(lanes, &self.whisker_input[..n]).0;
                [l, r]
            }
            Kind::Thin => {
                let c = self.thin_coefficients;
                [0, 1].map(|i| {
                    self.thin_low_pass[i]
                        .tick(self.thin_high_pass[i].tick(x[i]), c)
                        .lp
                })
            }
            Kind::Saturate => {
                let (g, inverse) = (self.saturate_gain, self.saturate_inverse);
                [0, 1].map(|i| {
                    let (a, b) = self.saturate_up[i].process((x[i] * g) as f64);
                    let s = &mut self.saturate[i];
                    let (a, b) = (s.tick(a as f32) as f64, s.tick(b as f32) as f64);
                    let y = self.saturate_down[i].process(a, b);
                    y as f32 * inverse
                })
            }
            Kind::Dark => {
                let c = &self.dark_coefficients;
                [0, 1].map(|i| self.dark[i].tick(x[i], c))
            }
            Kind::Wobble => {
                let (l, r) = self.chorus.tick(x[0], x[1]);
                [self.dc[0][0].tick(l), self.dc[0][1].tick(r)]
            }
            Kind::Ghost => {
                let (l, r) = self.ghost.tick(0.5 * (x[0] + x[1]));
                [self.dc[1][0].tick(l), self.dc[1][1].tick(r)]
            }
        }
    }

    /// Once per block, after the samples: flushes what would otherwise decay into
    /// denormals.
    pub fn end_block(&mut self, kind: Kind) {
        match kind {
            Kind::Vowel => self.tracts.iter_mut().for_each(Tract::flush),
            Kind::Whisker => {
                for bank in &mut self.whisker {
                    bank.settle(0..self.whisker_lanes);
                }
            }
            Kind::Thin => self.thin_low_pass.iter_mut().for_each(Svf::flush),
            Kind::Dark => self.dark.iter_mut().for_each(Ladder::flush),
            Kind::Wobble => self.chorus.flush(),
            _ => {}
        }
    }

    /// Clears one life's state, as fresh, before it starts to play.
    pub fn clear(&mut self, kind: Kind) {
        match kind {
            Kind::Clean => {}
            Kind::Crush => {
                self.crush.reset();
                self.dc[2] = [Biquad::new(self.dc_coefficients); 2];
            }
            Kind::Vowel => {
                self.tracts.iter_mut().for_each(Tract::reset);
                self.vowel_count = 0;
            }
            Kind::Whisker => self.whisker.iter_mut().for_each(ModalBank::clear),
            Kind::Thin => {
                self.thin_high_pass.iter_mut().for_each(Biquad::reset);
                self.thin_low_pass = Default::default();
            }
            Kind::Saturate => {
                self.saturate = Default::default();
                self.saturate_up.iter_mut().for_each(Up::reset);
                self.saturate_down.iter_mut().for_each(Down::reset);
            }
            Kind::Dark => self.dark.iter_mut().for_each(Ladder::reset),
            Kind::Wobble => {
                self.chorus.reset();
                self.dc[0] = [Biquad::new(self.dc_coefficients); 2];
            }
            Kind::Ghost => {
                self.ghost.reset();
                self.dc[1] = [Biquad::new(self.dc_coefficients); 2];
            }
        }
    }

    /// Clears every life.
    pub fn clear_all(&mut self) {
        for k in Kind::ALL {
            self.clear(k);
        }
    }
}
