//! The shared ADSR param block.
//!
//! Every plugin that generates voices has one. In `plugin.json` it is a single entry,
//! `"envelope": { "base": 2, ... }`, which the packer (`scripts/envelope.mjs`) expands
//! into eight params at fixed offsets from `base`:
//!
//! | Offset | Param         | Plain value                                 |
//! |--------|---------------|---------------------------------------------|
//! | +0     | Attack        | seconds                                     |
//! | +1     | Decay         | seconds                                     |
//! | +2     | Sustain       | level 0..1                                  |
//! | +3     | Release       | seconds                                     |
//! | +4     | Sync          | 0 = off (seconds), 1 = on (note lengths)    |
//! | +5     | Attack (sync) | index into [`DIVISIONS`]                    |
//! | +6     | Decay (sync)  | index into [`DIVISIONS`]                    |
//! | +7     | Release (sync)| index into [`DIVISIONS`]                    |
//!
//! Keeping separate params for synced times means switching Sync on and off never
//! loses either setting.

use nxs_dsp::AdsrSettings;

use crate::Host;

pub const ATTACK: u32 = 0;
pub const DECAY: u32 = 1;
pub const SUSTAIN: u32 = 2;
pub const RELEASE: u32 = 3;
pub const SYNC: u32 = 4;
pub const ATTACK_SYNC: u32 = 5;
pub const DECAY_SYNC: u32 = 6;
pub const RELEASE_SYNC: u32 = 7;
/// Params in the block.
pub const COUNT: u32 = 8;

/// Note lengths for synced times, as (label, length in quarter notes).
/// "T" is a triplet (2/3 of the length), "D" dotted (1.5 times). `1/1` is a whole note.
///
/// The labels must match `DIVISIONS` in `scripts/envelope.mjs` (a test checks this).
pub const DIVISIONS: [(&str, f64); 17] = [
    ("0", 0.0),
    ("1/64", 1.0 / 16.0),
    ("1/32", 1.0 / 8.0),
    ("1/16T", 1.0 / 4.0 * 2.0 / 3.0),
    ("1/16", 1.0 / 4.0),
    ("1/16D", 1.0 / 4.0 * 1.5),
    ("1/8T", 1.0 / 2.0 * 2.0 / 3.0),
    ("1/8", 1.0 / 2.0),
    ("1/8D", 1.0 / 2.0 * 1.5),
    ("1/4T", 2.0 / 3.0),
    ("1/4", 1.0),
    ("1/4D", 1.5),
    ("1/2", 2.0),
    ("1/2D", 3.0),
    ("1/1", 4.0),
    ("2/1", 8.0),
    ("4/1", 16.0),
];

/// Where a plugin's envelope params start. Must match `envelope.base` in `plugin.json`.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeParams {
    pub base: u32,
}

impl EnvelopeParams {
    pub const fn at(base: u32) -> Self {
        Self { base }
    }

    /// The current settings, with synced times converted to seconds at the song tempo.
    pub fn read(&self, host: &Host, sample_rate: f32) -> AdsrSettings {
        let param = |offset: u32| host.param(self.base + offset);
        let sustain = param(SUSTAIN);

        if param(SYNC) < 0.5 {
            return AdsrSettings {
                attack: param(ATTACK),
                decay: param(DECAY),
                sustain,
                release: param(RELEASE),
            };
        }

        let seconds_per_quarter = host.transport().samples_per_quarter / sample_rate as f64;
        let synced = |offset: u32| {
            let index = (param(offset).round().max(0.0) as usize).min(DIVISIONS.len() - 1);
            (DIVISIONS[index].1 * seconds_per_quarter) as f32
        };
        AdsrSettings {
            attack: synced(ATTACK_SYNC),
            decay: synced(DECAY_SYNC),
            sustain,
            release: synced(RELEASE_SYNC),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Transport;

    #[test]
    fn labels_match_the_packer() {
        let js = include_str!("../../../scripts/envelope.mjs");
        let start = js.find("DIVISIONS = [").expect("DIVISIONS in envelope.mjs");
        let list = &js[start..start + js[start..].find(']').unwrap()];
        let labels: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        let ours: Vec<&str> = DIVISIONS.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ours);
    }

    #[test]
    fn synced_quarter_at_120_bpm_is_half_a_second() {
        let mut params = [0.0; COUNT as usize];
        params[SYNC as usize] = 1.0;
        params[ATTACK_SYNC as usize] = 10.0; // 1/4
        params[SUSTAIN as usize] = 0.5;
        let transport = Transport {
            tempo_bpm: 120.0,
            samples_per_quarter: 24000.0,
            position_quarters: None,
        };
        let settings = EnvelopeParams::at(0).read(&Host::from_values(&params, transport), 48000.0);
        assert_eq!(settings.attack, 0.5);
        assert_eq!(settings.sustain, 0.5);
        assert_eq!(settings.decay, 0.0);
    }
}
