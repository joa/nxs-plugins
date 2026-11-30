//! The device curves behind the types, with the constants they are built from.
//! Sources and the reasons for each value: docs/cat-a-pult.md, "Curves".

use nxs_dsp::shaper::{Rail, Table, Triode, TriodeStage, diode};

/// Diode clipper, k = 2·R·Is/Vt with Yeh, Abel & Smith's values (DAFx-07):
/// R = 2.2 kΩ, Is = 2.52 nA, Vt = 45.3 mV (thermal voltage times the emission
/// coefficient).
pub const DIODE_K: f64 = 2.0 * 2200.0 * 2.52e-9 / 45.3e-3;

/// 12AX7 fit from Dempwolf & Zölzer (DAFx-11), Table 1.
pub const TWELVE_AX7: Triode = Triode {
    g: 2.242e-3,
    c: 3.40,
    mu: 103.2,
    gamma: 1.26,
    gg: 6.177e-4,
    cg: 9.901,
    xi: 1.314,
    ig0: 8.025e-8,
};

/// A cold-biased 12AX7 preamp stage: 250 V supply, 100 kΩ plate load, 6.8 kΩ cathode
/// resistor (bypassed), driven from 33 kΩ.
///
/// Not the textbook 1.5 kΩ: biased that hot, the stage clips both halves alike and
/// measured within 2–6 dB of the diode (docs/cat-a-pult.md, "Fingerprints"). Biased
/// cold, the negative half reaches cutoff long before the positive half draws grid
/// current, and that asymmetry, the even harmonics people call warm, survives full
/// drive.
pub const PREAMP: TriodeStage = TriodeStage {
    tube: TWELVE_AX7,
    supply: 250.0,
    plate_load: 100e3,
    cathode_resistor: 6.8e3,
    source_resistance: 33e3,
};

/// Bias of the folder, radians: enough asymmetry for audible even harmonics, small
/// enough that the folds stay nearly evenly spaced.
pub const FOLD_BIAS: f64 = 0.2;

/// Crush's converter rails: symmetric, with a narrow knee so the clip itself adds no
/// fizz of its own on top of the quantiser's steps.
pub const CRUSH_RAIL: Rail = Rail {
    high: 1.0,
    low: 1.0,
    knee: 0.1,
};

/// Grid of the tabulated curves: fine steps where the knees are (|u| ≤ 8), coarse out
/// to 256, which full drive on a +6 dBFS band reaches. Beyond it the curves continue
/// straight; both are flat or nearly so out there. About 4 100 points: the triode's
/// table, two nested circuit solves per point, is the slowest part of `init`.
const FINE: f64 = 8.0;
const FINE_STEP: f64 = 1.0 / 128.0;
const OUTER: f64 = 256.0;
const COARSE_STEP: f64 = 0.25;

pub fn warmth_table() -> Table {
    Table::new(PREAMP.curve(), FINE, FINE_STEP, OUTER, COARSE_STEP)
}

pub fn drive_table() -> Table {
    Table::new(diode(DIODE_K), FINE, FINE_STEP, OUTER, COARSE_STEP)
}
