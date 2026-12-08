//! BLIP: a short pitched pulse, the beeps and zaps between the drums.
//!
//! A sine and a band-limited square (PolyBLEP, `nxs_dsp::blep`) at one pitch, mixed
//! by Shape (0 = sine, 1 = square), under an exponential decay to −60 dB in Decay. A
//! half-millisecond rise keeps the square's first edge from being a step bigger than
//! the hit itself; the hit still starts on its sample.

use nxs_dsp::blep::BlepPhase;
use nxs_dsp::drums::parts::{Decay, Voice};
use nxs_dsp::sine;

/// Rise time at the start of each blip.
const RISE_SECONDS: f32 = 0.0005;
/// Output level, so a blip peaks like the other lanes' hits.
const LEVEL: f32 = 0.5;

#[derive(Clone, Copy, Debug)]
pub struct BlipSettings {
    pub hz: f32,
    /// Seconds to −60 dB.
    pub decay: f32,
    /// 0 sine .. 1 square.
    pub shape: f32,
}

impl Default for BlipSettings {
    fn default() -> Self {
        Self {
            hz: 1200.0,
            decay: 0.04,
            shape: 0.3,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Blip {
    phase: BlepPhase,
    shape: f32,
    level: Decay,
    rise: f32,
    rise_step: f32,
}

impl Voice for Blip {
    type Settings = BlipSettings;

    fn start(&mut self, s: &BlipSettings, rate: f32) {
        self.phase = BlepPhase::default();
        self.phase
            .set_frequency(s.hz.clamp(20.0, 0.45 * rate), rate);
        self.shape = s.shape.clamp(0.0, 1.0);
        self.level.start(s.decay, rate);
        self.rise = 0.0;
        self.rise_step = 1.0 / (RISE_SECONDS * rate).max(1.0);
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        if !self.level.is_active() {
            return 0.0;
        }
        self.phase.advance();
        let round = sine(self.phase.t);
        let square = 0.8 * self.phase.pulse(0.5);
        let wave = round + self.shape * (square - round);
        self.rise = (self.rise + self.rise_step).min(1.0);
        LEVEL * wave * self.rise * self.level.tick()
    }

    fn is_active(&self) -> bool {
        self.level.is_active()
    }

    fn stop(&mut self) {
        self.level.stop();
    }
}
