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
//!
//! **Loop.** With `looping` on, a held key never settles on the sustain level: once the
//! decay's time is up the attack starts again from wherever the level is, so the
//! envelope cycles A, D, A, D ... until the key is released (then R as usual).
//!
//! Each voice also knows which stage it is in and how far through it, so a UI can show
//! where every voice is on the curve ([`Envelope::stage`], [`Envelope::progress`]).

/// Settings in seconds (attack, decay, release) and as a level (sustain, 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdsrSettings {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// Cycle attack and decay while the key is held, instead of holding the sustain.
    pub looping: bool,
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
    /// Stage lengths in samples, for looping and for showing progress.
    decay_samples: f32,
    release_samples: f32,
    /// Public so a test (or a plugin with its own loop switch) can set it directly.
    pub looping: bool,
}

impl Adsr {
    pub fn new(settings: AdsrSettings, sample_rate: f32) -> Self {
        let mut adsr = Self {
            attack_step: 1.0,
            decay_coefficient: 1.0,
            sustain: 1.0,
            release_coefficient: 1.0,
            decay_samples: 1.0,
            release_samples: 1.0,
            looping: false,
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
        self.decay_samples = samples(settings.decay);
        self.release_samples = samples(settings.release);
        self.looping = settings.looping;
    }
}

/// One voice's position on the curve.
#[derive(Clone, Copy, Debug, Default)]
pub struct Envelope {
    level: f32,
    stage: Stage,
    /// Samples spent in the current stage.
    elapsed: f32,
}

/// Where a voice is on the curve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

impl Stage {
    /// 0 idle, 1 attack, 2 decay, 3 sustain, 4 release (as the UI reads it).
    pub fn index(self) -> u8 {
        self as u8
    }
}

impl Envelope {
    /// Key down. Starts the attack from the current level, so re-triggering a voice
    /// that is still sounding never jumps.
    pub fn gate_on(&mut self) {
        self.enter(Stage::Attack);
    }

    /// Key up.
    pub fn gate_off(&mut self) {
        if self.stage != Stage::Idle {
            self.enter(Stage::Release);
        }
    }

    fn enter(&mut self, stage: Stage) {
        self.stage = stage;
        self.elapsed = 0.0;
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// How far through its stage the voice is, 0..1. The attack is linear, so its
    /// progress is the level itself; decay and release count their time (they get
    /// close to their target only at the end). Sustain and idle have no length: 0.
    pub fn progress(&self, adsr: &Adsr) -> f32 {
        match self.stage {
            Stage::Attack => self.level,
            Stage::Decay => (self.elapsed / adsr.decay_samples).min(1.0),
            Stage::Release => (self.elapsed / adsr.release_samples).min(1.0),
            Stage::Idle | Stage::Sustain => 0.0,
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
        self.elapsed += 1.0;
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += adsr.attack_step;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.enter(Stage::Decay);
                }
            }
            Stage::Decay => {
                self.level += (adsr.sustain - self.level) * adsr.decay_coefficient;
                if adsr.looping {
                    // Looping: the decay runs its full time, then the attack again.
                    if self.elapsed >= adsr.decay_samples {
                        self.enter(Stage::Attack);
                    }
                } else if (self.level - adsr.sustain).abs() < SILENT {
                    self.enter(Stage::Sustain);
                }
            }
            Stage::Sustain => {
                // Follows the Sustain knob, gently, so turning it doesn't click.
                self.level += (adsr.sustain - self.level) * 0.001;
                // A one-pole only approaches its target: land on it, or a Sustain of
                // 0 would leave the level on slow denormals for as long as the key is held.
                if (adsr.sustain - self.level).abs() < 1e-7 {
                    self.level = adsr.sustain;
                }
                // Loop switched on while a key is held: start cycling.
                if adsr.looping {
                    self.enter(Stage::Attack);
                }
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
                looping: false,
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
    fn looping_cycles_attack_and_decay_while_held_then_releases() {
        // Attack 10 ms, decay 40 ms: a cycle is a little under 50 ms, since the attack
        // restarts from the decayed level, not from 0.
        let mut curve = adsr(0.01, 0.04, 0.2, 0.05);
        curve.looping = true;
        let mut env = Envelope::default();
        env.gate_on();
        let mut attacks = 0;
        let mut last = env.stage();
        for _ in 0..500 {
            env.tick(&curve);
            if env.stage() == Stage::Attack && last != Stage::Attack {
                attacks += 1;
            }
            assert_ne!(env.stage(), Stage::Sustain, "a loop never holds");
            last = env.stage();
        }
        // 500 ms of 40 ms decays plus short re-attacks: about 10 restarts.
        assert!((9..=12).contains(&attacks), "{attacks} restarts");
        env.gate_off();
        assert_eq!(env.stage(), Stage::Release);
        run(&mut env, &curve, 200);
        assert!(!env.is_active());
    }

    #[test]
    fn progress_runs_through_each_stage() {
        let curve = adsr(0.01, 0.04, 0.5, 0.02);
        let mut env = Envelope::default();
        env.gate_on();
        run(&mut env, &curve, 5);
        assert_eq!(env.stage(), Stage::Attack);
        assert!((env.progress(&curve) - 0.5).abs() < 0.01);
        run(&mut env, &curve, 5 + 20);
        assert_eq!(env.stage(), Stage::Decay);
        assert!(
            (env.progress(&curve) - 0.5).abs() < 0.05,
            "{}",
            env.progress(&curve)
        );
        run(&mut env, &curve, 100);
        env.gate_off();
        run(&mut env, &curve, 10);
        assert!((env.progress(&curve) - 0.5).abs() < 0.05);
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
