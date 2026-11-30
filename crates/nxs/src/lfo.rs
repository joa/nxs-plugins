//! The shared LFO param block.
//!
//! Every LFO in a plugin is one block, listed in `plugin.json` under `"lfos"`:
//!
//! ```json
//! "lfos": [{ "base": 39, "title": "LFO", "prefix": "LFO ", "rate": 0.8, "min": 0.3,
//!            "max": 20, "rateSync": "1/4", "shape": "triangle" }]
//! ```
//!
//! The packer (`scripts/lfo.mjs`) expands it into ten params at fixed offsets:
//!
//! | Offset | Param       | Plain value                                        |
//! |--------|-------------|----------------------------------------------------|
//! | +0     | Rate        | Hz                                                 |
//! | +1     | Sync        | 0 = off (Hz), 1 = on (note lengths)                |
//! | +2     | Rate (sync) | index into [`DIVISIONS`]: one cycle's length       |
//! | +3     | Retrigger   | 0 = free running, 1 = restart on every note        |
//! | +4     | Shape       | index into `nxs_dsp::lfo::Shape::ALL`              |
//! | +5     | Delay       | seconds after note-on before the LFO starts        |
//! | +6     | Fade In     | seconds from then to full depth                    |
//! | +7     | Phase       | start phase, degrees                               |
//! | +8     | Smooth      | 0..1: rounds off steps (square, S&H)               |
//! | +9     | Polarity    | 0 = bipolar (-1..1), 1 = unipolar (0..1)           |
//!
//! The kit shows +0..+4 on the LFO's first tab and +5..+9 on its second ("More").
//!
//! Synced and free running, the phase follows the song position while the transport
//! plays, so the LFO lands on the beat; stopped, it runs on at the synced rate.
//! [`LfoView`] shows the LFO's phase (one per voice) to the kit's LFO display.

use nxs_dsp::lfo::Shape;

use crate::{Host, SharedBuffer, Transport};

pub const RATE: u32 = 0;
pub const SYNC: u32 = 1;
pub const RATE_SYNC: u32 = 2;
pub const RETRIGGER: u32 = 3;
pub const SHAPE: u32 = 4;
pub const DELAY: u32 = 5;
pub const FADE: u32 = 6;
pub const PHASE: u32 = 7;
pub const SMOOTH: u32 = 8;
pub const POLARITY: u32 = 9;
/// Params in the block.
pub const COUNT: u32 = 10;

/// One cycle's length when synced, as (label, quarter notes). Longest first, so the
/// knob turns faster to the right as the Hz knob does.
///
/// The labels must match `DIVISIONS` in `scripts/lfo.mjs` (a test checks this).
pub const DIVISIONS: [(&str, f64); 16] = [
    ("8/1", 32.0),
    ("4/1", 16.0),
    ("2/1", 8.0),
    ("1/1", 4.0),
    ("1/2D", 3.0),
    ("1/2", 2.0),
    ("1/4D", 1.5),
    ("1/4", 1.0),
    ("1/4T", 2.0 / 3.0),
    ("1/8D", 0.75),
    ("1/8", 0.5),
    ("1/8T", 1.0 / 3.0),
    ("1/16D", 0.375),
    ("1/16", 0.25),
    ("1/16T", 1.0 / 6.0),
    ("1/32", 0.125),
];

/// What one block says right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LfoSettings {
    /// Cycles per second (synced rates converted at the song tempo).
    pub hz: f32,
    /// When synced: one cycle's length in quarter notes.
    pub period_quarters: Option<f64>,
    /// Restart the phase on every note.
    pub retrigger: bool,
    pub shape: Shape,
    /// Seconds after note-on before the LFO starts, and from then to full depth.
    pub delay: f32,
    pub fade: f32,
    /// The start phase, in cycles (0..1).
    pub phase_offset: f32,
    /// 0..1: how much of a cycle steps are smoothed over (up to a quarter).
    pub smooth: f32,
    /// Output 0..1 instead of -1..1.
    pub unipolar: bool,
}

impl LfoSettings {
    /// The one-pole coefficient that smooths the LFO, for a step of `seconds`.
    pub fn smoothing(&self, seconds: f32) -> f32 {
        let tau = self.smooth * 0.25 / self.hz.max(0.01);
        if tau <= 0.0 {
            1.0
        } else {
            1.0 - (-seconds / tau).exp()
        }
    }

    /// A bipolar value (-1..1) in this LFO's polarity.
    pub fn polarise(&self, value: f32) -> f32 {
        if self.unipolar {
            0.5 * (value + 1.0)
        } else {
            value
        }
    }
}

impl LfoSettings {
    /// Where a free-running synced LFO should be: locked to the song position while
    /// the transport plays (`None` when not synced or stopped).
    pub fn song_phase(&self, transport: &Transport) -> Option<f32> {
        let period = self.period_quarters?;
        let position = transport.position_quarters?;
        Some((position / period).rem_euclid(1.0) as f32)
    }
}

/// Where a plugin's LFO params start. Must match the block's `base` in `plugin.json`.
#[derive(Clone, Copy, Debug)]
pub struct LfoParams {
    pub base: u32,
}

impl LfoParams {
    pub const fn at(base: u32) -> Self {
        Self { base }
    }

    pub fn read(&self, host: &Host) -> LfoSettings {
        let param = |offset: u32| host.param(self.base + offset);
        let mut settings = LfoSettings {
            hz: param(RATE).max(0.0),
            period_quarters: None,
            retrigger: param(RETRIGGER) >= 0.5,
            shape: Shape::from_param(param(SHAPE)),
            delay: param(DELAY).clamp(0.0, 10.0),
            fade: param(FADE).clamp(0.0, 10.0),
            phase_offset: (param(PHASE) / 360.0).rem_euclid(1.0),
            smooth: param(SMOOTH).clamp(0.0, 1.0),
            unipolar: param(POLARITY) >= 0.5,
        };
        if param(SYNC) >= 0.5 {
            let index = (param(RATE_SYNC).round().max(0.0) as usize).min(DIVISIONS.len() - 1);
            let quarters = DIVISIONS[index].1;
            let quarters_per_second = host.transport().tempo_bpm.max(1.0) / 60.0;
            settings.hz = (quarters_per_second / quarters) as f32;
            settings.period_quarters = Some(quarters);
        }
        settings
    }
}

/// Floats per voice in an [`LfoView`]: 1 while the voice sounds (else 0), its phase, and
/// the LFO's output for it right now (after smoothing, polarity and fade-in).
pub const VIEW_FLOATS: usize = 3;

/// The exposed buffer `lfo-<base>`: each voice's LFO phase, for the kit's LFO display.
/// A plugin whose LFO is shared by all voices shows one slot. Silent slots are zeros.
pub struct LfoView {
    buffer: SharedBuffer,
}

impl LfoView {
    /// Call in `Plugin::new`.
    pub fn new(params: LfoParams, voices: usize) -> Self {
        let name = format!("lfo-{}", params.base);
        Self {
            buffer: SharedBuffer::expose(&name, voices * VIEW_FLOATS).0,
        }
    }

    /// Shows slot `slot`: `Some((phase, output))` while it sounds, `None` when silent.
    pub fn show(&mut self, slot: usize, now: Option<(f32, f32)>) {
        let at = slot * VIEW_FLOATS;
        if let Some(view) = self.buffer.as_mut_slice().get_mut(at..at + VIEW_FLOATS) {
            match now {
                Some((phase, output)) => {
                    view[0] = 1.0;
                    view[1] = phase;
                    view[2] = output;
                }
                None => view.fill(0.0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_the_packer() {
        let js = include_str!("../../../scripts/lfo.mjs");
        let start = js.find("DIVISIONS = [").expect("DIVISIONS in lfo.mjs");
        let list = &js[start..start + js[start..].find(']').unwrap()];
        let labels: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        let ours: Vec<&str> = DIVISIONS.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ours);
    }

    #[test]
    fn a_synced_quarter_at_120_bpm_is_two_hertz_and_locks_to_the_song() {
        let mut params = [0.0; COUNT as usize];
        params[SYNC as usize] = 1.0;
        params[RATE_SYNC as usize] = 7.0; // 1/4
        let transport = Transport {
            tempo_bpm: 120.0,
            samples_per_quarter: 24000.0,
            position_quarters: Some(10.25),
        };
        let host = Host::from_values(&params, transport);
        let settings = LfoParams::at(0).read(&host);
        assert_eq!(settings.hz, 2.0);
        assert!((settings.song_phase(&transport).unwrap() - 0.25).abs() < 1e-6);
        assert!(!settings.retrigger);
    }
}
