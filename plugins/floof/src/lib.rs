//! Floof: a spectral smear and freeze for the melodic, melting side of electronic
//! music. A melody smears into a chord, a sound freezes into a pad, a tail shatters
//! into metallic shimmer.
//!
//! ```text
//!  in ─┬─► engine (STFT: Freeze, Blur, Smear, Shatter; latency N + R) ─► wet ─┐
//!      └─► delay N + R ──────────────────────────────────────────────► dry ──┴─ Mix ─► Output ─► Bypass ─► out
//! ```
//!
//! The engine is in `engine.rs`; the design, its sources and its measurements are in
//! `docs/floof/design.md`. Here: params, the dry path, Mix, Output, Bypass, and the
//! buffers the UI draws.
//!
//! - **The dry path is delayed by the latency**, so Mix blends two aligned signals and
//!   never combs, and Bypass compares sound, not timing.
//! - **Bypass** crossfades over 20 ms; fully bypassed, the output is the delayed input
//!   bit for bit.
//! - `reset()` (transport stop) returns everything to what `new` builds.

pub mod engine;
pub mod kernels;

use engine::{BANDS, Engine, Settings};
use kernels::Fast;
use nxs::{Audio, Host, Plugin, SharedBuffer};
use nxs_dsp::delay::DelayLine;
use nxs_dsp::{Smoothed, db_to_gain};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const BYPASS: u32 = 0;
    pub const FREEZE: u32 = 1;
    pub const SMEAR: u32 = 2;
    pub const SMEAR_SYNC: u32 = 3;
    pub const SMEAR_NOTE: u32 = 4;
    pub const TILT: u32 = 5;
    pub const BLUR: u32 = 6;
    pub const SHATTER: u32 = 7;
    pub const TRANSIENTS: u32 = 8;
    pub const MIX: u32 = 9;
    pub const OUTPUT: u32 = 10;
    pub const PRESET: u32 = 11;
}

const BYPASS_FADE_SECONDS: f32 = 0.02;
const SMOOTHING_SECONDS: f32 = 0.02;
/// Floats in the `state` buffer: freeze amount (0–1), trim (dB), transient (0/1).
pub const STATE_LEN: usize = 3;

pub struct Floof {
    rate: f32,
    engine: Engine<Fast>,
    dry: [DelayLine; 2],
    latency: usize,
    mix: Smoothed,
    output: Smoothed,
    bypass: Smoothed,
    wet: [Box<[f32]>; 2],
    live_view: SharedBuffer,
    wet_view: SharedBuffer,
    state_view: SharedBuffer,
}

/// The engine's settings from the host's params.
pub fn settings(host: &Host, sample_rate: f32) -> Settings {
    let smear = if host.param(params::SMEAR_SYNC) >= 0.5 {
        nxs::envelope::note_seconds(host.param(params::SMEAR_NOTE), host, sample_rate)
    } else {
        host.param(params::SMEAR)
    };
    Settings {
        freeze: host.param(params::FREEZE) >= 0.5,
        smear: smear.clamp(0.0, engine::T60_MAX),
        tilt: host.param(params::TILT).clamp(-1.0, 1.0),
        blur: host.param(params::BLUR).clamp(0.0, 2.0),
        shatter: host.param(params::SHATTER).clamp(0.0, 1.0),
        keep_transients: host.param(params::TRANSIENTS) < 0.5,
        spread_semitones: engine::SPREAD_SEMITONES,
    }
}

impl Floof {
    fn targets(host: &Host) -> (f32, f32, f32) {
        (
            host.param(params::MIX).clamp(0.0, 1.0),
            db_to_gain(host.param(params::OUTPUT)),
            if host.param(params::BYPASS) >= 0.5 {
                1.0
            } else {
                0.0
            },
        )
    }

    /// The latency, samples (the engine's N + R).
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// The engine, for measurements.
    #[doc(hidden)]
    pub fn engine(&self) -> &Engine<Fast> {
        &self.engine
    }
}

impl Plugin for Floof {
    const NUM_PARAMS: i32 = params::PRESET as i32 + 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let latency = engine::latency(sample_rate);
        let (mix, output, bypass) = Self::targets(host);
        Self {
            rate: sample_rate,
            engine: Engine::new(sample_rate, settings(host, sample_rate)),
            dry: [DelayLine::new(latency + 1), DelayLine::new(latency + 1)],
            latency,
            mix: Smoothed::new(mix, SMOOTHING_SECONDS, sample_rate),
            output: Smoothed::new(output, SMOOTHING_SECONDS, sample_rate),
            bypass: Smoothed::new(bypass, BYPASS_FADE_SECONDS / 3.0, sample_rate),
            wet: [
                vec![0.0; 4096].into_boxed_slice(),
                vec![0.0; 4096].into_boxed_slice(),
            ],
            live_view: SharedBuffer::expose("live", BANDS).0,
            wet_view: SharedBuffer::expose("wet", BANDS).0,
            state_view: SharedBuffer::expose("state", STATE_LEN).0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.frames();
        self.engine.set(settings(host, self.rate));
        let (mix, output, bypass) = Self::targets(host);
        self.mix.set_target(mix);
        self.output.set_target(output);
        self.bypass.set_target(bypass);

        let [wet_l, wet_r] = &mut self.wet;
        self.engine.process(
            [audio.in_left, audio.in_right],
            [&mut wet_l[..frames], &mut wet_r[..frames]],
        );
        for i in 0..frames {
            let input = [audio.in_left[i], audio.in_right[i]];
            let mix = self.mix.tick();
            let output = self.output.tick();
            let bypass = self.bypass.tick();
            for (c, out) in [&mut *audio.out_left, &mut *audio.out_right]
                .into_iter()
                .enumerate()
            {
                self.dry[c].push(input[c]);
                let dry = self.dry[c].at(self.latency);
                let processed = (mix * self.wet[c][i] + (1.0 - mix) * dry) * output;
                // Fully bypassed, the delayed input itself, bit for bit.
                let y = if bypass >= 1.0 {
                    dry
                } else {
                    processed + bypass * (dry - processed)
                };
                // Never send the host a non-finite sample (it disables the device).
                out[i] = if y.is_finite() { y } else { 0.0 };
            }
        }

        let s = &self.engine.state;
        self.live_view
            .as_mut_slice()
            .copy_from_slice(&s.display_live);
        self.wet_view.as_mut_slice().copy_from_slice(&s.display_wet);
        let view = self.state_view.as_mut_slice();
        view[0] = s.freeze_amount;
        view[1] = s.trim_db;
        view[2] = s.transient() as u8 as f32;
    }

    /// Back to what `new` builds for the params last read.
    fn reset(&mut self) {
        self.engine.reset();
        for line in &mut self.dry {
            line.reset();
        }
        for s in [&mut self.mix, &mut self.output, &mut self.bypass] {
            s.settle();
        }
        for buffer in [&mut self.live_view, &mut self.wet_view] {
            buffer.as_mut_slice().fill(engine::DISPLAY_FLOOR_DB);
        }
        self.state_view.as_mut_slice().fill(0.0);
        self.state_view.as_mut_slice()[0] = self.engine.state.freeze_amount;
    }
}

nxs::export_effect!(Floof);
