//! Schroedinger.
//!
//! Starts as a gain effect: the input, scaled by the Gain knob.

use nxs::{Audio, Host, Plugin};
use nxs_dsp::{Smoothed, db_to_gain};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const GAIN: u32 = 0;
}

pub struct Schroedinger {
    gain: Smoothed,
}

impl Plugin for Schroedinger {
    const NUM_PARAMS: i32 = 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let gain = db_to_gain(host.param(params::GAIN));
        Self {
            gain: Smoothed::new(gain, 0.02, sample_rate),
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.gain.set_target(db_to_gain(host.param(params::GAIN)));
        for i in 0..audio.frames() {
            let gain = self.gain.tick();
            audio.out_left[i] = audio.in_left[i] * gain;
            audio.out_right[i] = audio.in_right[i] * gain;
        }
    }

    /// Called when the transport stops and around offline renders. Everything that
    /// shapes the output goes back to what `new()` builds, so the next play sounds like
    /// a fresh instance (and like a render): here, no glide left over from before.
    fn reset(&mut self) {
        self.gain.settle();
    }
}

nxs::export_effect!(Schroedinger);
