//! The ADSR envelope every voice uses.
//!
//! ```text
//!  1 |    /\
//!    |   /  \___________          A  attack:  linear rise from the current level to 1
//!  S |  /               \         D  decay:   exponential fall to the sustain level S
//!    | /                 \        S  sustain: held while the key is down
//!  0 |/                   \___    R  release: exponential fall to 0 after the key is up
//!      A   D      S       R
//! ```
//!
//! The work is split in two:
//! - [`Adsr`] is *the curve*: the four settings turned into per-sample rates. All voices
//!   share one and the plugin updates it once per block from its params.
//! - [`Envelope`] is *one voice's position* on that curve.
//!
//! Decay and release are exponential, like analog envelopes: they cover the distance to
//! their target down to -60 dB (a factor of 1000) in the given time. A voice counts as
//! silent once it is below -80 dB.

/// Settings in seconds (attack, decay, release) and as a level (sustain, 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdsrSettings {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// The shortest time any stage takes. Anything shorter clicks.
pub const MIN_SECONDS: f32 = 0.001;
/// Below this a releasing voice is silent (-80 dB).
const SILENT: f32 = 1e-4;
/// How much of the distance decay and release cover in their time (-60 dB).
const TIME_DEPTH: f32 = 1e-3;

/// The curve shared by all voices, as per-sample rates.
#[derive(Clone, Copy, Debug)]
pub struct Adsr {
    attack_step: f32,
    decay_coefficient: f32,
    sustain: f32,
    release_coefficient: f32,
}

impl Adsr {
    pub fn new(settings: AdsrSettings, sample_rate: f32) -> Self {
        let mut adsr = Self {
            attack_step: 1.0,
            decay_coefficient: 1.0,
            sustain: 1.0,
            release_coefficient: 1.0,
        };
        adsr.set(settings, sample_rate);
        adsr
    }

    /// Updates the curve. Cheap enough to call every block.
    pub fn set(&mut self, settings: AdsrSettings, sample_rate: f32) {
        let samples = |seconds: f32| seconds.max(MIN_SECONDS) * sample_rate;
        // A one-pole step that shrinks a distance by TIME_DEPTH over `seconds`.
        let coefficient = |seconds: f32| 1.0 - TIME_DEPTH.powf(1.0 / samples(seconds));

        self.attack_step = 1.0 / samples(settings.attack);
        self.decay_coefficient = coefficient(settings.decay);
        self.sustain = settings.sustain.clamp(0.0, 1.0);
        self.release_coefficient = coefficient(settings.release);
    }
}

/// One voice's position on the curve.
#[derive(Clone, Copy, Debug, Default)]
pub struct Envelope {
    level: f32,
    stage: Stage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

impl Envelope {
    /// Key down. Starts the attack from the current level, so re-triggering a voice
    /// that is still sounding never jumps.
    pub fn gate_on(&mut self) {
        self.stage = Stage::Attack;
    }

    /// Key up.
    pub fn gate_off(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }

    /// Silences immediately.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// True while the key is held (attack, decay or sustain).
    pub fn is_gated(&self) -> bool {
        matches!(self.stage, Stage::Attack | Stage::Decay | Stage::Sustain)
    }

    /// True while the envelope makes any sound at all.
    pub fn is_active(&self) -> bool {
        self.stage != Stage::Idle
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Moves one sample along the curve and returns the new level in 0..1.
    pub fn tick(&mut self, adsr: &Adsr) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += adsr.attack_step;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                self.level += (adsr.sustain - self.level) * adsr.decay_coefficient;
                if (self.level - adsr.sustain).abs() < SILENT {
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => {
                // Follows the Sustain knob, gently, so turning it doesn't click.
                self.level += (adsr.sustain - self.level) * 0.001;
            }
            Stage::Release => {
                self.level -= self.level * adsr.release_coefficient;
                if self.level < SILENT {
                    self.reset();
                }
            }
        }
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 1000.0; // one sample per millisecond keeps the numbers readable

    fn adsr(attack: f32, decay: f32, sustain: f32, release: f32) -> Adsr {
        Adsr::new(
            AdsrSettings {
                attack,
                decay,
                sustain,
                release,
            },
            RATE,
        )
    }

    fn run(env: &mut Envelope, adsr: &Adsr, samples: usize) -> f32 {
        for _ in 0..samples {
            env.tick(adsr);
        }
        env.level()
    }

    #[test]
    fn attack_is_linear_and_takes_its_time() {
        let curve = adsr(0.1, 0.1, 1.0, 0.1);
        let mut env = Envelope::default();
        env.gate_on();
        assert!((run(&mut env, &curve, 50) - 0.5).abs() < 1e-3);
        assert!((run(&mut env, &curve, 50) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn decay_reaches_sustain() {
        let curve = adsr(0.001, 0.1, 0.5, 0.1);
        let mut env = Envelope::default();
        env.gate_on();
        run(&mut env, &curve, 1);
        // After the decay time, 1/1000 of the distance to sustain is left.
        assert!((run(&mut env, &curve, 100) - 0.5).abs() < 1e-3);
        assert!(env.is_gated());
    }

    #[test]
    fn release_ends_silent_and_idle() {
        let curve = adsr(0.001, 0.001, 1.0, 0.1);
        let mut env = Envelope::default();
        env.gate_on();
        run(&mut env, &curve, 10);
        env.gate_off();
        assert!(run(&mut env, &curve, 100) < 2e-3);
        run(&mut env, &curve, 100);
        assert_eq!(env.level(), 0.0);
        assert!(!env.is_active());
    }

    #[test]
    fn retrigger_starts_from_current_level() {
        let curve = adsr(0.01, 0.01, 1.0, 0.01);
        let mut env = Envelope::default();
        env.gate_on();
        run(&mut env, &curve, 5);
        env.gate_off();
        let before = run(&mut env, &curve, 1);
        env.gate_on();
        assert!(env.tick(&curve) > before);
    }
}
