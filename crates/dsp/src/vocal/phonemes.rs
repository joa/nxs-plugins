//! The phonemes Nyan Vocalist sings, and the vocal-tract target for each.
//!
//! Every acoustic number lives in `data/vocal/targets.csv`, with its source. The DSP and the
//! tests read the same file, so a change to the table changes both at once (see
//! `data/README.md`). This module only says *how* targets are used:
//!
//! | Class               | Phonemes        | Behaviour                                          |
//! |---------------------|-----------------|----------------------------------------------------|
//! | vowel               | AA EH EE OH OO  | one static target                                  |
//! | diphthong           | AY OY           | a trajectory from a start target to an end target  |
//! | nasal               | MM NN           | oral formants plus a nasal pole–zero pair          |
//! | voiced fricative    | ZZ VV           | reduced voicing plus noise through parallel bands  |
//!
//! Targets are given at three pitches (C3, C4, C5) because singers change their
//! vowels with pitch; in between they are interpolated in log-frequency against
//! log-pitch. Above the top of the table, F1 follows the voice up (formant tuning):
//! a soprano opens the jaw so F1 stays just above f0 instead of falling below it
//! (Sundberg 1975; Joliveau, Smith & Wolfe 2004).

use super::tract::{BAND, BANDS, FORMANTS, LogSetting, NASAL, TractSetting};

/// The phonemes, in the order of the Phoneme param's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phoneme {
    AA,
    EH,
    EE,
    OH,
    OO,
    AY,
    OY,
    MM,
    NN,
    ZZ,
    VV,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Vowel,
    Diphthong,
    Nasal,
    Fricative,
}

impl Phoneme {
    pub const ALL: [Phoneme; 11] = [
        Phoneme::AA,
        Phoneme::EH,
        Phoneme::EE,
        Phoneme::OH,
        Phoneme::OO,
        Phoneme::AY,
        Phoneme::OY,
        Phoneme::MM,
        Phoneme::NN,
        Phoneme::ZZ,
        Phoneme::VV,
    ];

    /// From the Phoneme param's plain value (already snapped by the host).
    pub fn from_param(value: f32) -> Self {
        Self::ALL[(value.round().max(0.0) as usize).min(Self::ALL.len() - 1)]
    }

    pub fn code(self) -> &'static str {
        [
            "AA", "EH", "EE", "OH", "OO", "AY", "OY", "MM", "NN", "ZZ", "VV",
        ][self as usize]
    }

    /// From a two-letter code, any case.
    pub fn from_code(code: &[u8]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.code().as_bytes().eq_ignore_ascii_case(code))
    }

    pub fn class(self) -> Class {
        match self {
            Phoneme::AA | Phoneme::EH | Phoneme::EE | Phoneme::OH | Phoneme::OO => Class::Vowel,
            Phoneme::AY | Phoneme::OY => Class::Diphthong,
            Phoneme::MM | Phoneme::NN => Class::Nasal,
            Phoneme::ZZ | Phoneme::VV => Class::Fricative,
        }
    }

    pub fn is_consonant(self) -> bool {
        matches!(self.class(), Class::Nasal | Class::Fricative)
    }

    /// The table rows a phoneme uses: one, or start and end for a diphthong.
    pub fn rows(self) -> (Row, Row) {
        let one = |r| (r, r);
        match self {
            Phoneme::AA => one(Row::AA),
            Phoneme::EH => one(Row::EH),
            Phoneme::EE => one(Row::EE),
            Phoneme::OH => one(Row::OH),
            Phoneme::OO => one(Row::OO),
            Phoneme::AY => (Row::AyStart, Row::AyEnd),
            Phoneme::OY => (Row::OyStart, Row::OyEnd),
            Phoneme::MM => one(Row::MM),
            Phoneme::NN => one(Row::NN),
            Phoneme::ZZ => one(Row::ZZ),
            Phoneme::VV => one(Row::VV),
        }
    }

    /// How long a consonant onset lasts before the vowel, seconds. Murmur and
    /// frication durations for syllable-initial consonants in sung (slow) syllables;
    /// see `data/README.md` for their source.
    pub fn onset_seconds(self) -> f32 {
        match self {
            Phoneme::MM => 0.080,
            Phoneme::NN => 0.070,
            Phoneme::ZZ => 0.100,
            Phoneme::VV => 0.080,
            _ => 0.0,
        }
    }

    /// The mouth shape the UI draws: (jaw opening 0..1, lip rounding 0..1, lips
    /// closed 0..1). Visual only; it plays no part in the sound.
    pub fn mouth(self) -> [f32; 3] {
        match self {
            Phoneme::AA => [1.0, 0.1, 0.0],
            Phoneme::EH => [0.65, 0.0, 0.0],
            Phoneme::EE => [0.3, 0.0, 0.0],
            Phoneme::OH => [0.65, 0.75, 0.0],
            Phoneme::OO => [0.3, 1.0, 0.0],
            Phoneme::AY => [0.8, 0.0, 0.0],
            Phoneme::OY => [0.6, 0.6, 0.0],
            Phoneme::MM => [0.0, 0.2, 1.0],
            Phoneme::NN => [0.15, 0.0, 0.0],
            Phoneme::ZZ => [0.12, 0.0, 0.0],
            Phoneme::VV => [0.1, 0.0, 0.6],
        }
    }
}

/// Rows of `data/vocal/targets.csv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Row {
    AA,
    EH,
    EE,
    OH,
    OO,
    AyStart,
    AyEnd,
    OyStart,
    OyEnd,
    MM,
    NN,
    ZZ,
    VV,
}

impl Row {
    pub const ALL: [Row; 13] = [
        Row::AA,
        Row::EH,
        Row::EE,
        Row::OH,
        Row::OO,
        Row::AyStart,
        Row::AyEnd,
        Row::OyStart,
        Row::OyEnd,
        Row::MM,
        Row::NN,
        Row::ZZ,
        Row::VV,
    ];

    pub fn name(self) -> &'static str {
        [
            "AA", "EH", "EE", "OH", "OO", "AY.start", "AY.end", "OY.start", "OY.end", "MM", "NN",
            "ZZ", "VV",
        ][self as usize]
    }
}

/// The pitches the table is given at: C3, C4, C5.
pub const TABLE_PITCHES: [f32; 3] = [130.81, 261.63, 523.25];
pub const PITCH_NAMES: [&str; 3] = ["C3", "C4", "C5"];

/// One row of the table at one pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    /// F1..F4 and B1..B4, Hz.
    pub formants: [f32; 4],
    pub bandwidths: [f32; 4],
    /// Nasal pole and zero (Hz, Hz); equal for oral sounds.
    pub nasal_pole: (f32, f32),
    pub nasal_zero: (f32, f32),
    /// Voicing and frication amplitudes, dB re a vowel's voicing.
    pub voicing_db: f32,
    pub frication_db: f32,
    /// Frication bands (Hz, Hz, dB).
    pub bands: [(f32, f32, f32); BANDS],
}

/// The fifth formant sits this far above F4, with this much more bandwidth. Above F4
/// the formants matter little for vowel identity; one resonance keeps the upper
/// spectrum natural. (Sundberg 1995 puts F5 about 1 kHz above F3 in sung vowels, which
/// for the table's F3/F4 is close to 1.15·F4.)
pub const F5_RATIO: f32 = 1.15;
pub const B5_RATIO: f32 = 1.2;
/// Where the nasal pole sits when nothing is nasal (Klatt 1980's FNP default).
pub const ORAL_NASAL: (f32, f32) = (270.0, 100.0);

/// The whole table: every row at every table pitch.
#[derive(Clone, Debug)]
pub struct Targets {
    entries: [[Entry; 3]; Row::ALL.len()],
    /// The same entries as log-domain settings (F5/B5 still unset), so a target at
    /// any pitch costs a few additions instead of logs and exponentials.
    logs: [[LogSetting; 3]; Row::ALL.len()],
    /// Mean-square output of the loudness reference (see `voice::LOUDNESS_REFERENCE`)
    /// through its tract, for a unit-power pulse. Set by [`Targets::calibrate`].
    reference_power: f32,
}

impl Targets {
    /// The table shipped with the plugin.
    pub fn builtin() -> Self {
        Self::parse(include_str!("../../data/vocal/targets.csv"))
            .expect("data/vocal/targets.csv is valid (tested)")
    }

    /// Parses the CSV. Lines starting with `#` are comments. Columns:
    /// `row,pitch,F1,F2,F3,F4,B1,B2,B3,B4,FNP,BNP,FNZ,BNZ,AV,AF,FA,BA,GA,FB,BB,GB,source`
    /// The nasal and frication columns may be empty for oral sounds.
    pub fn parse(csv: &str) -> Result<Self, String> {
        let mut entries: [[Option<Entry>; 3]; Row::ALL.len()] = [[None; 3]; Row::ALL.len()];
        for (number, line) in csv.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("row,") {
                continue;
            }
            let cells: Vec<&str> = line.split(',').map(str::trim).collect();
            let at = |i: usize| cells.get(i).copied().unwrap_or("");
            let fail = |what: &str| format!("targets.csv line {}: {what}", number + 1);
            let num = |i: usize| -> Result<f32, String> {
                at(i)
                    .parse::<f32>()
                    .map_err(|_| fail(&format!("column {} is not a number", i + 1)))
            };
            let opt = |i: usize, default: f32| -> Result<f32, String> {
                if at(i).is_empty() {
                    Ok(default)
                } else {
                    num(i)
                }
            };

            let row = Row::ALL
                .iter()
                .position(|r| r.name() == at(0))
                .ok_or_else(|| fail("unknown row"))?;
            let pitch = PITCH_NAMES
                .iter()
                .position(|p| *p == at(1))
                .ok_or_else(|| fail("pitch must be C3, C4 or C5"))?;
            let entry = Entry {
                formants: [num(2)?, num(3)?, num(4)?, num(5)?],
                bandwidths: [num(6)?, num(7)?, num(8)?, num(9)?],
                nasal_pole: (opt(10, ORAL_NASAL.0)?, opt(11, ORAL_NASAL.1)?),
                nasal_zero: (
                    opt(12, opt(10, ORAL_NASAL.0)?)?,
                    opt(13, opt(11, ORAL_NASAL.1)?)?,
                ),
                voicing_db: opt(14, 0.0)?,
                frication_db: opt(15, -120.0)?,
                bands: [
                    (opt(16, 4000.0)?, opt(17, 1000.0)?, opt(18, -120.0)?),
                    (opt(19, 6000.0)?, opt(20, 1000.0)?, opt(21, -120.0)?),
                ],
            };
            let f = entry.formants;
            if !(f[0] < f[1] && f[1] < f[2] && f[2] < f[3]) {
                return Err(fail("formants must rise F1 < F2 < F3 < F4"));
            }
            if entries[row][pitch].replace(entry).is_some() {
                return Err(fail("duplicate row and pitch"));
            }
        }
        let mut out = [[Entry::silent(); 3]; Row::ALL.len()];
        for (r, row) in Row::ALL.iter().enumerate() {
            for p in 0..3 {
                out[r][p] = entries[r][p].ok_or_else(|| {
                    format!(
                        "targets.csv: {} at {} is missing",
                        row.name(),
                        PITCH_NAMES[p]
                    )
                })?;
            }
        }
        let logs = out.map(|row| row.map(|e| e.log_setting()));
        Ok(Self {
            entries: out,
            logs,
            reference_power: 1.0,
        })
    }

    /// Computes the loudness reference for this sample rate and these source tables:
    /// the power of `reference` = (phoneme, f0, Rd) sung through its tract.
    pub fn calibrate(
        &mut self,
        tables: &crate::GlottalTables,
        sample_rate: f32,
        reference: (Phoneme, f32, f32),
    ) {
        let (phoneme, f0, rd) = reference;
        let setting = self.setting(phoneme.rows().0, f0, 1.0);
        self.reference_power = super::tract::predicted_power(&setting, f0, sample_rate, |k| {
            tables.harmonic_power(rd, k)
        });
    }

    pub fn reference_power(&self) -> f32 {
        self.reference_power
    }

    /// The table value itself.
    pub fn entry(&self, row: Row, pitch_index: usize) -> &Entry {
        &self.entries[row as usize][pitch_index]
    }

    /// The tract setting for `row` sung at `f0`, with the tract scaled by `length`
    /// (1 = as measured; 1.2 = a 20 % longer tract, all resonances 1/1.2 as high).
    ///
    /// The same rules as [`Targets::reference_setting`], computed in the log domain.
    pub fn log_setting(&self, row: Row, f0: f32, length: f32) -> LogSetting {
        let e = &self.logs[row as usize];
        // Position on the table's pitch axis in octaves: 0 at C3, 1 at C4, 2 at C5.
        let x = (f0.max(1.0) / TABLE_PITCHES[0]).log2().clamp(0.0, 2.0);
        let (i, t) = if x < 1.0 { (0, x) } else { (1, x - 1.0) };
        let mut s = e[i].blend(&e[i + 1], t);

        // A longer tract lowers every resonance by the same ratio.
        let shift = -length.ln();
        for k in [0, 1, 2, 3, NASAL, NASAL + 2, BAND, BAND + 2] {
            s.log[k] += shift;
        }
        s.log[4] = s.log[3] + F5_RATIO.ln();
        s.log[FORMANTS + 4] = s.log[FORMANTS + 3] + B5_RATIO.ln();

        // F1 tuning (see track_f0), in logs: ln F1' = ln f0 + ln(1 + (F1/f0)^24)/24.
        let ln_f0 = f0.max(1.0).ln();
        let above = s.log[0] - ln_f0;
        if above < core::f32::consts::LN_2 {
            s.log[0] = ln_f0 + (24.0 * above).exp().ln_1p() / 24.0;
        }
        // Keep the order strict after tuning F1 (a tuned F1 may approach F2 at the top).
        let gap = 1.08_f32.ln();
        for k in 1..FORMANTS {
            s.log[k] = s.log[k].max(s.log[k - 1] + gap);
        }
        s
    }

    /// The tract setting for `row` at `f0`, in Hz.
    pub fn setting(&self, row: Row, f0: f32, length: f32) -> TractSetting {
        self.log_setting(row, f0, length).to_setting()
    }

    /// The rules written out plainly in Hz: the reference the fast version is tested
    /// against.
    pub fn reference_setting(&self, row: Row, f0: f32, length: f32) -> TractSetting {
        let e = &self.entries[row as usize];
        // Position on the table's pitch axis in octaves: 0 at C3, 1 at C4, 2 at C5.
        let x = (f0.max(1.0) / TABLE_PITCHES[0]).log2().clamp(0.0, 2.0);
        let (i, t) = if x < 1.0 { (0, x) } else { (1, x - 1.0) };
        let log_lerp = |a: f32, b: f32| (a.ln() + (b.ln() - a.ln()) * t).exp();
        let lin = |a: f32, b: f32| a + (b - a) * t;
        let (a, b) = (&e[i], &e[i + 1]);
        let scale = 1.0 / length;

        let mut formants = [0.0; FORMANTS];
        let mut bandwidths = [0.0; FORMANTS];
        for k in 0..4 {
            formants[k] = log_lerp(a.formants[k], b.formants[k]) * scale;
            bandwidths[k] = log_lerp(a.bandwidths[k], b.bandwidths[k]);
        }
        formants[4] = formants[3] * F5_RATIO;
        bandwidths[4] = bandwidths[3] * B5_RATIO;
        formants[0] = track_f0(formants[0], f0);
        // Keep the order strict after tuning F1 (a tuned F1 may approach F2 at the top).
        for k in 1..FORMANTS {
            formants[k] = formants[k].max(formants[k - 1] * 1.08);
        }

        let db = |x: f32| {
            if x <= -119.0 {
                0.0
            } else {
                10f32.powf(x / 20.0)
            }
        };
        let mut bands = [(0.0, 0.0, 0.0); BANDS];
        for (k, band) in bands.iter_mut().enumerate() {
            *band = (
                log_lerp(a.bands[k].0, b.bands[k].0) * scale,
                log_lerp(a.bands[k].1, b.bands[k].1),
                lin(db(a.bands[k].2), db(b.bands[k].2)),
            );
        }
        TractSetting {
            formants,
            bandwidths,
            nasal_pole: (
                log_lerp(a.nasal_pole.0, b.nasal_pole.0) * scale,
                log_lerp(a.nasal_pole.1, b.nasal_pole.1),
            ),
            nasal_zero: (
                log_lerp(a.nasal_zero.0, b.nasal_zero.0) * scale,
                log_lerp(a.nasal_zero.1, b.nasal_zero.1),
            ),
            voicing: lin(db(a.voicing_db), db(b.voicing_db)),
            frication: lin(db(a.frication_db), db(b.frication_db)),
            bands,
        }
    }
}

impl Entry {
    fn log_setting(&self) -> LogSetting {
        let db = |x: f32| {
            if x <= -119.0 {
                0.0
            } else {
                10f32.powf(x / 20.0)
            }
        };
        let mut s = LogSetting::from_setting(&TractSetting {
            formants: [
                self.formants[0],
                self.formants[1],
                self.formants[2],
                self.formants[3],
                self.formants[3],
            ],
            bandwidths: [
                self.bandwidths[0],
                self.bandwidths[1],
                self.bandwidths[2],
                self.bandwidths[3],
                self.bandwidths[3],
            ],
            nasal_pole: self.nasal_pole,
            nasal_zero: self.nasal_zero,
            voicing: db(self.voicing_db),
            frication: db(self.frication_db),
            bands: [
                (self.bands[0].0, self.bands[0].1, db(self.bands[0].2)),
                (self.bands[1].0, self.bands[1].1, db(self.bands[1].2)),
            ],
        });
        s.lin = [
            db(self.voicing_db),
            db(self.frication_db),
            db(self.bands[0].2),
            db(self.bands[1].2),
        ];
        s
    }

    const fn silent() -> Self {
        Self {
            formants: [0.0; 4],
            bandwidths: [0.0; 4],
            nasal_pole: (0.0, 0.0),
            nasal_zero: (0.0, 0.0),
            voicing_db: 0.0,
            frication_db: 0.0,
            bands: [(0.0, 0.0, 0.0); BANDS],
        }
    }
}

/// F1 tuning: when the fundamental climbs to F1, singers raise F1 with it so the
/// strongest resonance keeps boosting the fundamental. Joliveau, Smith & Wolfe (2004)
/// found R1 "approximately equal to f0", "consistently slightly higher", once f0 passes
/// the low-pitch R1. A smooth maximum of F1 and f0, so nothing jumps as the pitch
/// crosses over:
///
/// ```text
/// F1' = (F1^p + f0^p)^(1/p),  p = 24
/// ```
///
/// With p = 24 the knee is narrow: F1 moves by less than 1 % while it is at least 7 %
/// above f0 (which is how the table's tuned C5 rows are written), and sits 3 % above f0
/// when the two meet.
pub fn track_f0(f1: f32, f0: f32) -> f32 {
    const P: f32 = 24.0;
    let floor = f0.max(1.0);
    let ratio = f1 / floor;
    if ratio > 2.0 {
        return f1; // far from the knee (and 2^24 keeps the power finite below it)
    }
    floor * (ratio.powf(P) + 1.0).powf(1.0 / P)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_table_is_complete_and_ordered() {
        let t = Targets::builtin();
        for row in Row::ALL {
            for (p, name) in PITCH_NAMES.iter().enumerate() {
                let e = t.entry(row, p);
                assert!(
                    e.bandwidths.iter().all(|&b| b > 0.0),
                    "{} {name}",
                    row.name()
                );
            }
        }
    }

    #[test]
    fn codes_round_trip() {
        for p in Phoneme::ALL {
            assert_eq!(Phoneme::from_code(p.code().as_bytes()), Some(p));
            assert_eq!(Phoneme::from_param(p as usize as f32), p);
        }
        assert_eq!(Phoneme::from_code(b"ee"), Some(Phoneme::EE));
    }

    #[test]
    fn f1_tuning_leaves_low_notes_alone_and_lifts_high_ones() {
        assert!((track_f0(730.0, 130.8) / 730.0 - 1.0).abs() < 1e-4);
        assert!((track_f0(300.0, 130.8) / 300.0 - 1.0).abs() < 0.01);
        assert!(
            (track_f0(560.0, 523.25) / 560.0 - 1.0).abs() < 0.01,
            "table C5 rows are kept"
        );
        // Far below f0, F1 rides on f0.
        assert!((track_f0(300.0, 523.25) / 523.25 - 1.0).abs() < 1e-3);
        assert!((track_f0(523.25, 523.25) / 523.25 - 1.029).abs() < 1e-3);
    }

    #[test]
    fn table_pitches_give_table_values() {
        let t = Targets::builtin();
        for (p, &f0) in TABLE_PITCHES.iter().enumerate() {
            let e = t.entry(Row::AA, p);
            let s = t.setting(Row::AA, f0, 1.0);
            for k in 1..4 {
                assert!((s.formants[k] / e.formants[k] - 1.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn the_log_domain_targets_match_the_plain_rules() {
        let t = Targets::builtin();
        for row in Row::ALL {
            for f0 in [100.0, 130.81, 200.0, 261.63, 400.0, 523.25, 800.0, 1046.5] {
                for length in [0.8, 1.0, 1.3] {
                    let fast = t.setting(row, f0, length);
                    let plain = t.reference_setting(row, f0, length);
                    for k in 0..FORMANTS {
                        assert!(
                            (fast.formants[k] / plain.formants[k] - 1.0).abs() < 2e-3,
                            "{} {f0} F{}",
                            row.name(),
                            k + 1
                        );
                        assert!((fast.bandwidths[k] / plain.bandwidths[k] - 1.0).abs() < 2e-3);
                    }
                    assert!((fast.nasal_zero.0 / plain.nasal_zero.0 - 1.0).abs() < 2e-3);
                }
            }
        }
    }

    #[test]
    fn a_longer_tract_lowers_every_resonance() {
        let t = Targets::builtin();
        let a = t.setting(Row::EH, 200.0, 1.0);
        let b = t.setting(Row::EH, 200.0, 1.25);
        for k in 1..FORMANTS {
            assert!((b.formants[k] * 1.25 / a.formants[k] - 1.0).abs() < 1e-3);
        }
    }
}
