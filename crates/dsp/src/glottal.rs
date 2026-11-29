//! Band-limited LF glottal pulses as wavetables.
//!
//! Sampling the LF formula directly aliases: its closure is a sharp corner whose
//! harmonics run far past Nyquist, and at C6 the folded-back partials land in the
//! middle of the audible range. Instead we build, once in `new`, tables that hold only
//! the partials a given pitch can carry:
//!
//! ```text
//!                 pitch ───────────────────────────────►
//!  Rd 0.3 (tense) │ table: 1000 harmonics │ … │ table: 2 harmonics │
//!  Rd 0.5         │          ⋮            │   │                    │
//!  Rd 2.7 (soft)  │                       │   │                    │
//! ```
//!
//! Pitch levels are a quarter octave apart. A table is only ever used for pitches up
//! to the top of its own level, and it holds just the harmonics that stay below
//! Nyquist there, so nothing can alias. Moving to the next level only drops partials
//! between 0.41 and 0.49 of the sample rate (above 19.7 kHz at 48 kHz), where an LF
//! pulse is more than 60 dB down, so levels switch without a cross-fade. Between Rd
//! rows the oscillator does cross-fade, since those differ audibly: a tenseness sweep
//! never steps.

use crate::fft::fft;
use crate::lf::{LfPulse, LfShape, RD_MAX, RD_MIN};

/// Samples per table. Linear interpolation of a 2048-point table puts its error
/// products below −110 dB for the harmonics that survive at high pitch.
pub const TABLE_LEN: usize = 2048;
/// Rd rows, spaced evenly in log(Rd).
pub const RD_ROWS: usize = 12;
/// Pitch levels per octave.
const LEVELS_PER_OCTAVE: f64 = 4.0;
/// The lowest pitch with a dedicated level, Hz. Anything lower uses that table.
const LOWEST_F0: f64 = 20.0;
/// Harmonics stay below this fraction of the sample rate (a guard band below Nyquist).
const BAND_EDGE: f64 = 0.49;

/// The table bank for one sample rate.
pub struct GlottalTables {
    /// `rows × levels` tables of `TABLE_LEN + 1` samples (the last repeats the first,
    /// so interpolation never wraps).
    data: Vec<f32>,
    levels: usize,
    /// Levels per Hz doubling, and the level of LOWEST_F0, as a log2 mapping.
    sample_rate: f32,
    /// RMS of each Rd row at full bandwidth, to keep loudness steady across Rd.
    pub row_gain: [f32; RD_ROWS],
    /// Mean-square power of the first harmonics of each row, after `row_gain`, so a
    /// voice can predict its own loudness through any filter.
    harmonic_power: [[f32; HARMONICS]; RD_ROWS],
}

/// Harmonics whose power [`GlottalTables::harmonic_power`] knows.
pub const HARMONICS: usize = 64;

/// Where to read: the two Rd rows' tables at one pitch level, with their weights
/// (blend times loudness normalisation).
#[derive(Clone, Copy, Debug, Default)]
pub struct TableSlot {
    offsets: [usize; 2],
    weights: [f32; 2],
    /// The pitch level, for tests.
    pub level: usize,
}

impl GlottalTables {
    /// Builds every table for `sample_rate`. Allocates about 1.6 MB; call from `new`.
    pub fn new(sample_rate: f32) -> Self {
        let nyquist_room = BAND_EDGE * sample_rate as f64;
        // Levels until a table would hold fewer than one harmonic.
        let mut levels = 0;
        while LOWEST_F0 * 2f64.powf((levels + 1) as f64 / LEVELS_PER_OCTAVE) < nyquist_room {
            levels += 1;
        }
        let stride = TABLE_LEN + 1;
        let mut data = vec![0.0_f32; RD_ROWS * levels * stride];
        let mut row_gain = [1.0_f32; RD_ROWS];
        let mut harmonic_power = [[0.0_f32; HARMONICS]; RD_ROWS];

        let mut re = vec![0.0; TABLE_LEN];
        let mut im = vec![0.0; TABLE_LEN];
        for row in 0..RD_ROWS {
            // The pulse's harmonic spectrum, from a finely sampled period.
            let pulse = LfPulse::new(LfShape::from_rd(row_rd(row)));
            // 16384 points resolve the 1024 harmonics a table can hold; sampling the
            // closure corner errs by about (1024/16384)², 0.4 %, on partials already
            // 60 dB down.
            let fine = 1 << 14;
            let mut fre: Vec<f64> = (0..fine)
                .map(|i| pulse.at(i as f64 / fine as f64))
                .collect();
            let mut fim = vec![0.0; fine];
            fft(&mut fre, &mut fim);

            let mut full_power = 0.0;
            for level in 0..levels {
                // This table serves pitches up to the top of its level.
                let top_f0 = LOWEST_F0 * 2f64.powf((level + 1) as f64 / LEVELS_PER_OCTAVE);
                let harmonics =
                    ((nyquist_room / top_f0).floor() as usize).clamp(1, TABLE_LEN / 2 - 1);

                // Inverse DFT of the kept harmonics (conjugate trick: forward FFT of the
                // conjugate spectrum, conjugated again).
                re.fill(0.0);
                im.fill(0.0);
                for k in 1..=harmonics {
                    let scale = 1.0 / fine as f64;
                    re[k] = fre[k] * scale;
                    im[k] = -fim[k] * scale;
                    re[TABLE_LEN - k] = fre[k] * scale;
                    im[TABLE_LEN - k] = fim[k] * scale;
                }
                fft(&mut re, &mut im);
                let table = &mut data[(row * levels + level) * stride..][..stride];
                for (i, s) in table.iter_mut().take(TABLE_LEN).enumerate() {
                    *s = re[i] as f32;
                }
                table[TABLE_LEN] = table[0];
                if level == 0 {
                    full_power = re.iter().map(|x| x * x).sum::<f64>() / TABLE_LEN as f64;
                }
            }
            row_gain[row] = (1.0 / full_power.sqrt().max(1e-9)) as f32;
            // A cosine of amplitude 2|X_k|/N has a mean square of 2|X_k|²/N².
            for k in 1..=HARMONICS {
                let p = 2.0 * (fre[k] * fre[k] + fim[k] * fim[k]) / (fine as f64 * fine as f64);
                harmonic_power[row][k - 1] = (p / full_power.max(1e-18)) as f32;
            }
        }
        Self {
            data,
            levels,
            sample_rate,
            row_gain,
            harmonic_power,
        }
    }

    /// Chooses the tables for a pitch (Hz) and an Rd value. Call at control rate.
    pub fn slot(&self, f0: f32, rd: f32) -> TableSlot {
        // Level: quarter-octaves above LOWEST_F0. The table of level ⌊x⌋ holds only
        // partials that stay below Nyquist up to the top of that level.
        let x = (LEVELS_PER_OCTAVE as f32 * (f0.max(1.0) / LOWEST_F0 as f32).log2()).max(0.0);
        let level = (x.floor() as usize).min(self.levels - 1);
        // Row: position of Rd on the log grid.
        let y = ((rd.clamp(RD_MIN as f32, RD_MAX as f32).ln() - (RD_MIN as f32).ln())
            / ((RD_MAX / RD_MIN) as f32).ln())
            * (RD_ROWS - 1) as f32;
        let low = (y.floor() as usize).min(RD_ROWS - 1);
        let high = (low + 1).min(RD_ROWS - 1);
        let mix = y - low as f32;
        let offset = |row: usize| (row * self.levels + level) * (TABLE_LEN + 1);
        TableSlot {
            offsets: [offset(low), offset(high)],
            weights: [(1.0 - mix) * self.row_gain[low], mix * self.row_gain[high]],
            level,
        }
    }

    /// The pulse at `phase` (0..1), normalised to the same loudness for every Rd.
    #[inline]
    pub fn read(&self, slot: &TableSlot, phase: f32) -> f32 {
        let position = phase * TABLE_LEN as f32;
        let index = (position as usize).min(TABLE_LEN - 1);
        let fraction = position - index as f32;
        let tap = |offset: usize| {
            // A fixed-length slice lets the compiler drop the bounds checks below.
            let table = &self.data[offset..][..TABLE_LEN + 1];
            let (a, b) = (table[index], table[index + 1]);
            a + (b - a) * fraction
        };
        tap(slot.offsets[0]) * slot.weights[0] + tap(slot.offsets[1]) * slot.weights[1]
    }

    /// Mean-square power of harmonic `k` (1-based, up to [`HARMONICS`]) of the
    /// normalised pulse at this Rd, blending rows like [`GlottalTables::read`].
    pub fn harmonic_power(&self, rd: f32, k: usize) -> f32 {
        let y = ((rd.clamp(RD_MIN as f32, RD_MAX as f32).ln() - (RD_MIN as f32).ln())
            / ((RD_MAX / RD_MIN) as f32).ln())
            * (RD_ROWS - 1) as f32;
        let low = (y.floor() as usize).min(RD_ROWS - 1);
        let high = (low + 1).min(RD_ROWS - 1);
        let mix = y - low as f32;
        let k = k.clamp(1, HARMONICS) - 1;
        self.harmonic_power[low][k] * (1.0 - mix) + self.harmonic_power[high][k] * mix
    }

    /// Σ harmonic_power(rd, k)·gains[k−1]: the pulse's power through a filter whose
    /// power gain at each harmonic is given. One blend of two rows, no per-harmonic
    /// logarithms, so it is cheap enough to redo whenever Rd moves.
    pub fn power_through(&self, rd: f32, gains: &[f32]) -> f32 {
        let y = ((rd.clamp(RD_MIN as f32, RD_MAX as f32).ln() - (RD_MIN as f32).ln())
            / ((RD_MAX / RD_MIN) as f32).ln())
            * (RD_ROWS - 1) as f32;
        let low = (y.floor() as usize).min(RD_ROWS - 1);
        let high = (low + 1).min(RD_ROWS - 1);
        let mix = y - low as f32;
        let (a, b) = (&self.harmonic_power[low], &self.harmonic_power[high]);
        gains
            .iter()
            .take(HARMONICS)
            .enumerate()
            .map(|(k, g)| (a[k] * (1.0 - mix) + b[k] * mix) * g)
            .sum()
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }
}

/// The Rd value of a table row.
pub fn row_rd(row: usize) -> f64 {
    RD_MIN * (RD_MAX / RD_MIN).powf(row as f64 / (RD_ROWS - 1) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_match_the_formula_at_low_pitch() {
        // At the lowest level almost all harmonics are kept, so the table is the pulse.
        let tables = GlottalTables::new(48000.0);
        let pulse = LfPulse::new(LfShape::from_rd(row_rd(0)));
        let slot = tables.slot(10.0, RD_MIN as f32);
        let gain = tables.row_gain[0];
        let mut worst = 0.0_f64;
        for i in 0..200 {
            let t = i as f64 / 200.0;
            let error = (tables.read(&slot, t as f32) as f64 / gain as f64 - pulse.at(t)).abs();
            // Away from the closure corner, where band-limiting ripples are expected.
            if (t - pulse.shape.te).abs() > 0.02 {
                worst = worst.max(error);
            }
        }
        assert!(worst < 0.02, "worst {worst}");
    }

    #[test]
    fn harmonic_powers_add_up_to_the_pulse() {
        // The normalised pulse has unit power; the first 64 harmonics carry nearly all.
        let tables = GlottalTables::new(48000.0);
        for rd in [0.5, 1.0, 2.5] {
            let sum: f32 = (1..=HARMONICS).map(|k| tables.harmonic_power(rd, k)).sum();
            assert!(sum > 0.95 && sum <= 1.0001, "Rd {rd}: {sum}");
        }
    }

    #[test]
    fn every_pitch_gets_a_table_safe_for_it() {
        // The chosen level's table must be built for a top pitch at or above f0.
        let tables = GlottalTables::new(48000.0);
        for i in 0..400 {
            let f0 = 20.0 * 1.02_f32.powi(i);
            let level = tables.slot(f0, 1.0).level;
            let top_f0 = LOWEST_F0 * 2f64.powf((level + 1) as f64 / LEVELS_PER_OCTAVE);
            assert!(
                top_f0 >= f0 as f64 * 0.9999 || level == tables.levels - 1,
                "f0 {f0}"
            );
        }
    }
}
