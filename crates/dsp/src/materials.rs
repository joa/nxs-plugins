//! The four materials, as measured. Nothing in this file is tuned by ear: every
//! frequency and every damping value is copied from the table cited above it, and the
//! only arithmetic is the conversion to ratios and decay times.
//!
//! A material is a list of modes. Each mode has a frequency ratio to the mode that
//! carries the pitch, and a decay time relative to that mode's own. The plugin puts
//! the pitch mode on the note and its decay on the Decay knob, and scales the rest:
//!
//! ```text
//!   mode k:  frequency = note × ratio[k]       T60 = Decay × decay[k]
//! ```
//!
//! Conversions used (σ: the amplitude's decay rate, so the amplitude falls as e^{−σt}):
//! - from a decay rate α in s⁻¹ (= σ): T60 = 3·ln 10 / α
//! - from a damping ratio ξ at frequency f: σ = ξ·2πf, so T60 = 3·ln 10 / (ξ·2πf)
//!
//! Where a mode comes as a doublet (two modes a few hertz apart, from an object that is
//! not perfectly round), both are kept: their beating is part of the sound. The pitch
//! then sits on the doublet's mean.

use std::f64::consts::{LN_10, TAU};

/// The most modes any material has.
pub const MAX_MODES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    String,
    Glass,
    Wood,
    Metal,
}

/// How a source gives a mode's decay.
#[derive(Clone, Copy, Debug)]
enum Damping {
    /// Decay rates α in s⁻¹: T60 = 3·ln 10 / α.
    Rate(&'static [f64]),
    /// Damping ratios ξ in %: T60 = 3·ln 10 / (ξ·2πf).
    RatioPercent(&'static [f64]),
    /// Rosewood's measured law at each frequency ([`wood_t60`]).
    WoodLaw,
}

/// One material's measured table: frequencies (Hz), damping, and the frequency its
/// pitch is taken from.
struct Table {
    hz: &'static [f64],
    damping: Damping,
    pitch_hz: f64,
    pitch_mode: usize,
}

/// K. Ege, A. Chaigne, "End conditions of piano strings", ISMA 2007, Barcelona
/// (arXiv:1101.4511), table in "Damping factors", p. 7: a piano string on a rigid
/// frame, "isolated string" rows. Frequencies fₙ (Hz) and damping factors αₙ (s⁻¹,
/// "inverse of decay times").
const STRING: Table = Table {
    hz: &[810.0, 1621.0, 2433.0, 3247.0, 4064.0, 4886.0],
    damping: Damping::Rate(&[0.43, 1.38, 6.24, 1.12, 1.97, 5.24]),
    pitch_hz: 810.0,
    pitch_mode: 0,
};

/// F. Ablitzer, "Peak-picking method for identifying natural frequencies and damping
/// ratios from free vibration measurements", Acta Acustica 10 (2026) 18, Table 1,
/// microphone columns: a stemmed wineglass struck with a small hammer. ωₙ/2π (Hz) and
/// ξₙ (%). The pitch sits on the first doublet's mean.
const GLASS: Table = Table {
    hz: &[
        674.2, 678.3, 1756.0, 1769.7, 3345.7, 3361.2, 5296.2, 5305.0, 7377.7, 7396.9,
    ],
    damping: Damping::RatioPercent(&[
        0.043, 0.028, 0.025, 0.027, 0.027, 0.027, 0.037, 0.037, 0.085, 0.087,
    ]),
    pitch_hz: (674.2 + 678.3) / 2.0,
    pitch_mode: 0,
};

/// Frequencies: K. Murata, K. Matsumoto, M. Nakamura, "Vibration Performance of
/// Xylophone Bars and Study of Alternatives Involving Satoyama Hardwood Species",
/// Mokuzai Gakkaishi 69(4) (2023) 147–154, Table 3, p. 151: a rectangular rosewood
/// bar struck at its centre, so only the symmetric bending modes 1, 3 and 5 sound.
/// Decay: rosewood's measured law ([`wood_t60`]).
const WOOD: Table = Table {
    hz: &[925.2, 4430.0, 9169.0],
    damping: Damping::WoodLaw,
    pitch_hz: 925.2,
    pitch_mode: 0,
};

/// M. Carvalho, V. Debut, J. Antunes, "Physical modelling techniques for the
/// dynamical characterization and sound synthesis of historical bells", Heritage
/// Science 9 (2021) 157, Table 1, experimental columns: an 18th-century carillon bell
/// (Mafra, bronze). Hum, prime, tierce, quint and nominal, each a doublet: frequency
/// (Hz) and damping (%). The pitch is the prime's (the doublet's mean), as the
/// table's own ratios are.
const METAL: Table = Table {
    hz: &[
        1487.6, 1490.8, 2891.8, 2898.1, 3593.8, 3594.0, 4854.4, 4855.9, 6048.2, 6060.8,
    ],
    damping: Damping::RatioPercent(&[0.02, 0.02, 0.03, 0.02, 0.04, 0.04, 0.02, 0.03, 0.03, 0.03]),
    pitch_hz: (2891.8 + 2898.1) / 2.0,
    pitch_mode: 2,
};

/// A material's modes as the plugin plays them: (frequency ratio to the note, T60
/// relative to the pitch mode's). Fixed size, so building one never allocates.
#[derive(Clone, Copy, Debug)]
pub struct Modes {
    pub modes: [(f64, f64); MAX_MODES],
    pub len: usize,
}

impl Modes {
    pub fn as_slice(&self) -> &[(f64, f64)] {
        &self.modes[..self.len]
    }
}

impl Material {
    pub const ALL: [Material; 4] = [
        Material::String,
        Material::Glass,
        Material::Wood,
        Material::Metal,
    ];

    pub fn from_param(v: f32) -> Self {
        Self::ALL[(v.round().clamp(0.0, 3.0)) as usize]
    }

    fn table(self) -> &'static Table {
        match self {
            Material::String => &STRING,
            Material::Glass => &GLASS,
            Material::Wood => &WOOD,
            Material::Metal => &METAL,
        }
    }

    /// The measured modes as the source gives them: (frequency in Hz, T60 in s).
    pub fn measured(self) -> Modes {
        let t = self.table();
        let mut out = Modes {
            modes: [(0.0, 0.0); MAX_MODES],
            len: t.hz.len(),
        };
        for (k, &hz) in t.hz.iter().enumerate() {
            out.modes[k] = (hz, t60(t.damping, k, hz));
        }
        out
    }

    /// The frequency the pitch is taken from (Hz), in the source's table.
    pub fn pitch_hz(self) -> f64 {
        self.table().pitch_hz
    }

    /// The mode that carries the pitch (the Decay knob sets its T60).
    pub fn pitch_mode(self) -> usize {
        self.table().pitch_mode
    }

    /// Each mode's (frequency ratio to the pitch, T60 relative to the pitch mode's),
    /// as measured.
    pub fn modes(self) -> Modes {
        let mut m = self.measured();
        let reference = m.modes[self.pitch_mode()].1;
        let pitch = self.pitch_hz();
        for mode in &mut m.modes[..m.len] {
            *mode = (mode.0 / pitch, mode.1 / reference);
        }
        m
    }

    /// The modes for a note at `note_hz`. The same as [`Material::modes`], except for
    /// wood: damping in wood is a property of the material and the frequency, not of
    /// one bar, so its relative decays follow the law at the frequencies played.
    pub fn modes_at(self, note_hz: f64) -> Modes {
        let mut m = self.modes();
        if let Damping::WoodLaw = self.table().damping {
            let reference = wood_t60(note_hz);
            for mode in &mut m.modes[..m.len] {
                mode.1 = wood_t60(note_hz * mode.0) / reference;
            }
        }
        m
    }
}

fn t60(damping: Damping, k: usize, hz: f64) -> f64 {
    match damping {
        Damping::Rate(alpha) => 3.0 * LN_10 / alpha[k],
        Damping::RatioPercent(xi) => 3.0 * LN_10 / (xi[k] / 100.0 * TAU * hz),
        Damping::WoodLaw => wood_t60(hz),
    }
}

/// Rosewood's T60 at `hz`, from the measured damping law of L. Brancheriau, C.
/// Kouchade, I. Brémaud, "Internal friction measurement of tropical species by various
/// acoustic methods", J. Wood Sci. 56 (2010) 371–379, p. 378: a Madagascar rosewood
/// beam in free bending, n = 88 points, "α = 6 × 10⁻⁶f² − 9 × 10⁻¹⁴f⁴", which the
/// authors say holds "only within the 40–5500 Hz interval". Outside it we hold the
/// value at the nearest edge rather than extrapolate (above about 8.2 kHz the law
/// would turn negative).
pub fn wood_t60(hz: f64) -> f64 {
    let f = hz.clamp(40.0, 5500.0);
    let alpha = 6e-6 * f * f - 9e-14 * f.powi(4);
    3.0 * LN_10 / alpha
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_consistent() {
        for m in Material::ALL {
            let modes = m.modes();
            let modes = modes.as_slice();
            let (r, t) = modes[m.pitch_mode()];
            assert!((t - 1.0).abs() < 1e-12, "{m:?}");
            assert!((r - 1.0).abs() < 0.01, "{m:?}: pitch mode ratio {r}");
            assert!(
                modes
                    .iter()
                    .all(|&(r, t)| r > 0.0 && t > 0.0 && t.is_finite())
            );
        }
    }

    #[test]
    fn the_string_decays_as_published() {
        // 1/α₁ = 2.3 s, the paper's own figure for the isolated string.
        let modes = Material::String.measured();
        assert!((modes.modes[0].1 / (3.0 * LN_10) - 2.3).abs() < 0.05);
    }

    #[test]
    fn wood_law_holds_its_edges() {
        assert_eq!(wood_t60(9000.0), wood_t60(5500.0));
        assert!(
            wood_t60(925.2) > 1.0 && wood_t60(925.2) < 1.5,
            "{}",
            wood_t60(925.2)
        );
    }
}
