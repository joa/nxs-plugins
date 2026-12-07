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
//!
//! A block with `"loop": true` in `plugin.json` has a ninth param, Loop (+8: 0 = off,
//! 1 = on), read by [`EnvelopeParams::looping`].
//!
//! [`EnvelopeView`] shows the voices to the UI: the kit's envelope draws a marker on
//! the curve for every sounding voice, where it is right now.

use nxs_dsp::{Adsr, AdsrSettings, Envelope};

use crate::{Host, SharedBuffer};

pub const ATTACK: u32 = 0;
pub const DECAY: u32 = 1;
pub const SUSTAIN: u32 = 2;
pub const RELEASE: u32 = 3;
pub const SYNC: u32 = 4;
pub const ATTACK_SYNC: u32 = 5;
pub const DECAY_SYNC: u32 = 6;
pub const RELEASE_SYNC: u32 = 7;
/// Only in a block with `"loop": true`.
pub const LOOP: u32 = 8;
/// Params in the block (one more, [`LOOP`], with `"loop": true`).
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

/// The length in seconds, at the song tempo, of the note length a param holds: its
/// plain value is an index into [`DIVISIONS`] (a param with `"choices": "divisions"`
/// in `plugin.json`, or an envelope's synced time).
pub fn note_seconds(index: f32, host: &Host, sample_rate: f32) -> f32 {
    let seconds_per_quarter = host.transport().samples_per_quarter / sample_rate as f64;
    let index = (index.round().max(0.0) as usize).min(DIVISIONS.len() - 1);
    (DIVISIONS[index].1 * seconds_per_quarter) as f32
}

/// Where a plugin's envelope params start. Must match `envelope.base` in `plugin.json`.
#[derive(Clone, Copy, Debug)]
pub struct EnvelopeParams {
    pub base: u32,
    /// The block has a Loop param (`"loop": true` in `plugin.json`).
    pub has_loop: bool,
}

impl EnvelopeParams {
    pub const fn at(base: u32) -> Self {
        Self {
            base,
            has_loop: false,
        }
    }

    /// The same block, with its Loop param at `base + 8`.
    pub const fn looping(self) -> Self {
        Self {
            has_loop: true,
            ..self
        }
    }

    /// Ids the block takes: 8, or 9 with Loop.
    pub const fn count(&self) -> u32 {
        if self.has_loop { COUNT + 1 } else { COUNT }
    }

    /// The current settings, with synced times converted to seconds at the song tempo.
    pub fn read(&self, host: &Host, sample_rate: f32) -> AdsrSettings {
        let param = |offset: u32| host.param(self.base + offset);
        let sustain = param(SUSTAIN);
        let looping = self.has_loop && param(LOOP) >= 0.5;

        if param(SYNC) < 0.5 {
            return AdsrSettings {
                attack: param(ATTACK),
                decay: param(DECAY),
                sustain,
                release: param(RELEASE),
                looping,
            };
        }

        let synced = |offset: u32| note_seconds(param(offset), host, sample_rate);
        AdsrSettings {
            attack: synced(ATTACK_SYNC),
            decay: synced(DECAY_SYNC),
            sustain,
            release: synced(RELEASE_SYNC),
            looping,
        }
    }
}

/// Floats per voice in an [`EnvelopeView`]: stage (0 idle, 1 A, 2 D, 3 S, 4 R),
/// progress through it (0..1) and level (0..1).
pub const VIEW_FLOATS: usize = 3;

/// The exposed buffer `env-<base>` that lets the kit's envelope show where each voice
/// is on its curve. One slot per voice; an idle slot is all zeros, so in silence the
/// buffer stops changing and the UI with it.
pub struct EnvelopeView {
    buffer: SharedBuffer,
}

impl EnvelopeView {
    /// Call in `Plugin::new` (the host only takes buffers during `init`).
    pub fn new(params: EnvelopeParams, voices: usize) -> Self {
        let name = format!("env-{}", params.base);
        Self {
            buffer: SharedBuffer::expose(&name, voices * VIEW_FLOATS).0,
        }
    }

    /// Shows voice `slot` (call for every slot, sounding or not, once per block or
    /// control chunk).
    pub fn show(&mut self, slot: usize, envelope: &Envelope, adsr: &Adsr) {
        let at = slot * VIEW_FLOATS;
        if let Some(view) = self.buffer.as_mut_slice().get_mut(at..at + VIEW_FLOATS) {
            if envelope.is_active() {
                view[0] = envelope.stage().index() as f32;
                view[1] = envelope.progress(adsr);
                view[2] = envelope.level();
            } else {
                view.fill(0.0);
            }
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

    #[test]
    fn a_whole_note_at_120_bpm_is_two_seconds_and_indices_are_clamped() {
        let transport = Transport {
            tempo_bpm: 120.0,
            samples_per_quarter: 24000.0,
            position_quarters: None,
        };
        let host = Host::from_values(&[], transport);
        assert_eq!(note_seconds(14.0, &host, 48000.0), 2.0);
        assert_eq!(note_seconds(-3.0, &host, 48000.0), 0.0);
        assert_eq!(note_seconds(99.0, &host, 48000.0), 8.0);
    }
}
