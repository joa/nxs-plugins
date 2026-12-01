//! One singing voice: source, articulation, tract and envelope.
//!
//! ```text
//!            note ─► pitch glide ─────────────┐
//!                                             ▼
//!  phoneme/step ─► articulation ─► targets ─► tract ◄─ source (LF pulse + breath)
//!                  (onset, diphthong,  │        │
//!                   morph smoothing)   │        └─► × envelope × velocity ─► out
//!                                      └─► telemetry (formants, mouth)
//! ```
//!
//! Control-rate work (targets, smoothing, glide, wavetable choice) runs every
//! [`CONTROL_BLOCK`] samples; the per-sample loop only runs the source and filters.
//! On a held vowel almost nothing changes, so the control work also skips what is
//! already settled: a target is only rebuilt when what it depends on changes, and
//! once the smoothed tract has arrived the filters' coefficients are left alone.

use crate::phonemes::{Class, Phoneme, Row, Targets};
use crate::phrase::Step;
use crate::source::{Source, SourceSettings};
use crate::tract::{CONTROL_BLOCK, FORMANTS, LogSetting, PowerResponse, Tract, TractSetting};
use nxs_dsp::glottal::GlottalTables;
use nxs_dsp::{Adsr, Envelope, Noise, midi_to_hz};

/// How long a diphthong takes from its first target to its second, seconds. About a
/// syllable at a moderate singing tempo; the first 30 % holds the start vowel.
pub const DIPHTHONG_SECONDS: f32 = 0.28;
const DIPHTHONG_HOLD: f32 = 0.3;
/// Consonant release: how fast the tract moves from an onset into its vowel, seconds
/// (to 95 %). Articulators move at about this speed in running speech.
pub const RELEASE_SECONDS: f32 = 0.035;
/// The fastest any articulation may complete (95 %), seconds. Faster than this, moving
/// the resonances is itself a broadband transient: measured on AA/EE/OO switches at
/// C4, the high band rises 3 dB above the steady sound at 15 ms, 6 dB at 10 ms and
/// 12 dB at 5 ms, and 0.1 dB at 20 ms. Real articulators are no faster.
pub const FASTEST_SECONDS: f32 = 0.020;
/// Smoothing that close to its target (in log units, 0.001 %) counts as arrived.
const SETTLED: f32 = 1e-5;
/// The fastest any resonance may move, in natural-log units per second (45 ≈ 65
/// octaves a second). Faster, the sweep itself is a broadband transient: measured on
/// AA/EE/OO switches at C4 with Morph at 20 ms, the high band rose 2.8 dB over the
/// steady sound at 83 and 60, and stayed below it at 45 and 35. Short moves still
/// finish in the Morph time; only big ones (AA to EE is 1.2 octaves in F2) are
/// stretched, as real articulators are.
const MAX_SPEED: f32 = 45.0;

/// Per-block settings shared by every voice.
#[derive(Clone, Copy, Debug)]
pub struct VoiceSettings {
    pub source: SourceSettings,
    /// Time for a phoneme change to complete (95 %), seconds.
    pub morph: f32,
    /// Time for a legato pitch change to complete (95 %), seconds.
    pub glide: f32,
    /// Tract length ratio.
    pub tract: f32,
    /// Phoneme used when no phrase step is given.
    pub phoneme: Phoneme,
    /// One-pole coefficients per control block for `morph`, `glide` and the fixed
    /// articulation times, computed once per audio block.
    pub rates: Rates,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rates {
    pub morph: f32,
    pub glide: f32,
    pub release: f32,
    pub onset: f32,
    pub diphthong: f32,
}

impl Rates {
    pub fn new(morph: f32, glide: f32, sample_rate: f32) -> Self {
        let dt = CONTROL_BLOCK as f32 / sample_rate;
        let morph = morph.max(FASTEST_SECONDS);
        Self {
            morph: approach(dt, morph),
            glide: approach(dt, glide),
            release: approach(dt, RELEASE_SECONDS),
            // Into a consonant: as fast as articulation goes, since it has to be
            // reached within the onset.
            onset: approach(dt, FASTEST_SECONDS),
            // A diphthong's trajectory carries its own timing; smooth lightly on top.
            diphthong: approach(dt, morph.min(0.03)),
        }
    }
}

/// Where the articulation is: an optional onset, then the nucleus.
#[derive(Clone, Copy, Debug)]
struct Gesture {
    step: Step,
    /// Seconds since the gesture started (the onset's start, if there is one).
    age: f32,
    /// Onset length, seconds.
    onset: f32,
    /// True if the phoneme follows the Phoneme param rather than a phrase step.
    follows_param: bool,
}

/// What the articulation wants this control tick, before looking up any numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    rows: (Row, Row),
    /// Blend from `rows.0` to `rows.1` (diphthongs), 0..1.
    blend: f32,
    mouth: [f32; 3],
    rate: f32,
}

/// The last target built, and what it was built from.
#[derive(Clone, Copy, Debug)]
struct Cached {
    rows: (Row, Row),
    blend: f32,
    f0: f32,
    tract: f32,
    rd: f32,
    target: LogSetting,
    /// The target's response at the harmonics, for loudness at any Rd.
    response: PowerResponse,
    /// The gain that brings this target, at `rd`, to the reference loudness.
    gain: f32,
}

/// Every phoneme at every pitch is normalised to the loudness of this one: an AA at C4
/// with a modal voice (Rd 1). Without it, a vowel whose F1 sits on the fundamental
/// (F1 tuning at the top of the range) comes out over 14 dB louder than the same vowel
/// an octave down, and would slam into the soft clip.
///
/// Each target's gain is exact for that target, and the gain moves between targets
/// exactly like the formants do: the same one-pole, the same rate, in the log domain,
/// so the two arrive together. What was measured and rejected on the way:
/// - a gain computed from the *moving* tract: it swings as formants cross harmonics
///   (0.5 to 1.3 within 30 ms), a fast tremolo;
/// - a gain slower than the formants (0.3 s): a quiet vowel's high gain carries into a
///   loud one (OO→AA in 20 ms peaked 2.5× high and hit the soft clip);
/// - a "never above the current tract's need" ceiling: its corrections step, and the
///   steps click.
pub const LOUDNESS_REFERENCE: (Phoneme, f32, f32) = (Phoneme::AA, 261.63, 1.0);

/// The tract's coefficients follow the smoothed setting until it arrives, get one
/// last update, and are then held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Coefficients {
    Moving,
    Landing,
    Held,
}

/// What a voice reports to the UI.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceView {
    pub f0: f32,
    pub formants: [f32; 4],
    pub bandwidths: [f32; 4],
    pub mouth: [f32; 3],
    pub nasality: f32,
    pub frication: f32,
    pub phoneme: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Voice {
    pub key: u8,
    /// Order of note-ons, for stealing the oldest.
    pub started: u64,
    gain: f32,
    envelope: Envelope,
    source: Source,
    tract: Tract,
    gesture: Gesture,
    /// Current and target pitch, as log2(Hz).
    pitch: f32,
    pitch_target: f32,
    /// The pitch jumped (a sounding voice was taken over without a glide): the
    /// loudness gain must jump with it, or the voice plays at the old pitch's gain until
    /// the smoothing catches up (measured: 5 dB loud for 20 ms when C4 became D5).
    snap_loudness: bool,
    cached: Option<Cached>,
    /// The smoothed setting (None until the first control tick of a note).
    smoothed: Option<LogSetting>,
    coefficients: Coefficients,
    setting: TractSetting,
    mouth: [f32; 3],
    /// Loudness gain, smoothed, and its per-sample ramp (value, step).
    loudness: f32,
    loudness_ramp: (f32, f32),

    frication_noise: Noise,
    /// What the voice's noise (jitter, shimmer, breath, frication) was seeded with, so
    /// `reset` can start it over.
    seed: u32,
}

impl Voice {
    pub fn new(seed: u32) -> Self {
        let step = Step {
            onset: None,
            nucleus: Phoneme::AA,
        };
        Self {
            key: 0,
            started: 0,
            gain: 0.0,
            envelope: Envelope::default(),
            source: Source::new(seed),
            tract: Tract::default(),
            gesture: Gesture {
                step,
                age: 0.0,
                onset: 0.0,
                follows_param: true,
            },
            pitch: 8.0,
            pitch_target: 8.0,
            snap_loudness: false,
            cached: None,
            smoothed: None,
            coefficients: Coefficients::Moving,
            setting: TractSetting {
                formants: [700.0, 1200.0, 2500.0, 3500.0, 4500.0],
                bandwidths: [80.0; FORMANTS],
                nasal_pole: (270.0, 100.0),
                nasal_zero: (270.0, 100.0),
                voicing: 1.0,
                frication: 0.0,
                bands: [(4000.0, 1000.0, 0.0); 2],
            },
            mouth: [0.0; 3],
            loudness: 1.0,
            loudness_ramp: (1.0, 0.0),

            frication_noise: Noise::new(seed.wrapping_mul(2_654_435_761).max(1)),
            seed,
        }
    }

    /// Where the voice is on its envelope (for the UI).
    pub fn envelope(&self) -> &Envelope {
        &self.envelope
    }

    pub fn is_active(&self) -> bool {
        self.envelope.is_active()
    }

    pub fn is_gated(&self) -> bool {
        self.envelope.is_gated()
    }

    /// Starts a note. With `glide`, a sounding voice slides to the new pitch; without,
    /// it jumps. `retrigger` re-attacks the envelope (from its current level, so a
    /// sounding voice never clicks). `step` is the phrase step, or `None` to follow
    /// the Phoneme param. `onset` is the onset's length in seconds.
    pub fn start(
        &mut self,
        key: u8,
        velocity: u8,
        step: Option<Step>,
        onset: f32,
        glide: bool,
        retrigger: bool,
    ) {
        let was_active = self.envelope.is_active();
        self.key = key;
        // Velocity on a gentle curve: pp is about −20 dB, ff is 0 dB.
        let v = velocity as f32 / 127.0;
        self.gain = 0.1 + 0.9 * v * v;
        self.pitch_target = midi_to_hz(key as f32).log2();
        if !was_active {
            self.pitch = self.pitch_target;
        }
        self.snap_loudness = was_active && !glide;
        if !was_active {
            self.source.restart();
            self.tract.reset();
            self.smoothed = None;
            self.coefficients = Coefficients::Moving;
        }
        if retrigger || !was_active {
            self.envelope.gate_on();
        }
        let follows_param = step.is_none();
        let step = step.unwrap_or(self.gesture.step);
        self.gesture = Gesture {
            step,
            age: 0.0,
            onset: if step.onset.is_some() { onset } else { 0.0 },
            follows_param,
        };
    }

    pub fn release(&mut self) {
        self.envelope.gate_off();
    }

    /// Moves to another phrase step mid-note (the Step param changed): legato, with
    /// the new step's onset sung as a consonant between the two vowels.
    pub fn change_step(&mut self, step: Step) {
        self.gesture = Gesture {
            step,
            age: 0.0,
            onset: step.onset.map_or(0.0, |p| p.onset_seconds()),
            follows_param: false,
        };
    }

    /// Glides to another key without restarting anything (mono: returning to a held
    /// note).
    pub fn glide_to(&mut self, key: u8) {
        self.key = key;
        self.pitch_target = midi_to_hz(key as f32).log2();
    }

    /// As new: a note after a reset must sound like the first note of a fresh
    /// instance, so the noise starts its sequence over and nothing of the last note
    /// (the period's jitter, the cached target, the loudness, the gesture) is left.
    pub fn reset(&mut self) {
        *self = Self::new(self.seed);
    }

    /// Control-rate update: articulation, smoothing, glide, wavetables.
    pub fn control(
        &mut self,
        targets: &Targets,
        tables: &GlottalTables,
        s: &VoiceSettings,
        sample_rate: f32,
    ) {
        if !self.tract.is_finite() {
            // Should never happen; if it does, start the filters again rather than
            // leave the voice silent (the output stage already hides the bad samples).
            self.tract.reset();
            self.smoothed = None;
            self.coefficients = Coefficients::Moving;
        }
        let first = self.smoothed.is_none();
        let dt = CONTROL_BLOCK as f32 / sample_rate;
        if self.gesture.follows_param {
            self.gesture.step = Step {
                onset: None,
                nucleus: s.phoneme,
            };
        }
        self.gesture.age += dt;

        // Pitch: exponential glide in log-pitch, 95 % in the Glide time.
        self.pitch += (self.pitch_target - self.pitch) * s.rates.glide;
        let f0 = self.pitch.exp2();

        let plan = self.plan(s);
        let (target, target_gain) = self.target(targets, tables, &plan, f0, s, sample_rate);
        let (moved, share) = self.smooth_towards(&target, plan.mouth, plan.rate, dt);

        self.source
            .prepare(tables, f0, &s.source, CONTROL_BLOCK, sample_rate);

        // Coefficients: follow while moving; one exact update on arrival; then hold.
        if moved > SETTLED {
            self.coefficients = Coefficients::Moving;
        }
        match self.coefficients {
            Coefficients::Moving => {
                self.setting = self.smoothed.unwrap_or(target).to_setting();
                self.tract.target(&self.setting, sample_rate);
                if moved <= SETTLED {
                    self.coefficients = Coefficients::Landing;
                }
            }
            Coefficients::Landing => {
                self.tract.hold();
                self.coefficients = Coefficients::Held;
            }
            Coefficients::Held => {}
        }
        let snap = first || std::mem::take(&mut self.snap_loudness);
        self.update_loudness(target_gain, snap, plan.rate * share);
    }

    /// Moves the loudness gain towards the target's, slowly (about 0.3 s to 95 %), and
    /// sets the per-sample ramp for the coming block.
    fn update_loudness(&mut self, target_gain: f32, snap: bool, rate: f32) {
        if snap {
            self.loudness = target_gain;
            self.loudness_ramp = (target_gain, 0.0);
            return;
        }
        // In the log domain, with the articulation's own one-pole: gain and formants
        // cover the same fraction of the way on every tick, so they arrive together.
        self.loudness *= (target_gain / self.loudness.max(1e-9)).powf(rate);
        self.loudness_ramp.1 = (self.loudness - self.loudness_ramp.0) / CONTROL_BLOCK as f32;
    }

    /// Which rows to blend and how fast to move, from the gesture alone.
    fn plan(&self, s: &VoiceSettings) -> Plan {
        let g = &self.gesture;
        if let Some(onset) = g.step.onset
            && g.age < g.onset
        {
            return Plan {
                rows: onset.rows(),
                blend: 0.0,
                mouth: onset.mouth(),
                rate: s.rates.onset,
            };
        }
        let nucleus = g.step.nucleus;
        let age = g.age - g.onset;
        // Out of an onset, the release is fast; between nuclei, Morph decides.
        let rate = if g.step.onset.is_some() && age < 2.0 * RELEASE_SECONDS {
            s.rates.release
        } else {
            s.rates.morph
        };
        if nucleus.class() != Class::Diphthong {
            return Plan {
                rows: nucleus.rows(),
                blend: 0.0,
                mouth: nucleus.mouth(),
                rate,
            };
        }
        // Diphthong: hold, then a raised-cosine move from start to end.
        let progress =
            ((age / DIPHTHONG_SECONDS - DIPHTHONG_HOLD) / (1.0 - DIPHTHONG_HOLD)).clamp(0.0, 1.0);
        let blend = 0.5 - 0.5 * (core::f32::consts::PI * progress).cos();
        // Both diphthongs glide towards a high front vowel (the "y" in eye and boy).
        let (m, end) = (nucleus.mouth(), Phoneme::EE.mouth());
        Plan {
            rows: nucleus.rows(),
            blend,
            mouth: [0, 1, 2].map(|i| m[i] + (end[i] - m[i]) * blend),
            rate: s.rates.diphthong.max(rate),
        }
    }

    /// The target for a plan and the gain that normalises its loudness, rebuilt only
    /// if something they depend on changed.
    fn target(
        &mut self,
        targets: &Targets,
        tables: &GlottalTables,
        plan: &Plan,
        f0: f32,
        s: &VoiceSettings,
        sample_rate: f32,
    ) -> (LogSetting, f32) {
        let (tract, rd) = (s.tract, s.source.rd);
        let gain_of = |response: &PowerResponse| {
            let power = response.total(tables.power_through(rd, response.gains()));
            (targets.reference_power() / power.max(1e-12))
                .sqrt()
                .min(100.0)
        };
        if let Some(c) = &mut self.cached
            && c.rows == plan.rows
            && c.blend == plan.blend
            && c.f0 == f0
            && c.tract == tract
        {
            if c.rd != rd {
                // Only the tenseness moved: the source changed, but no formant crossed a
                // harmonic. Follow the new loudness at once (Rd itself glides over
                // 30 ms), or a pressed voice would play for a moment at a breathy
                // voice's gain (measured: +13 dB in the high band for a full sweep).
                let gain = gain_of(&c.response);
                self.loudness *= gain / c.gain.max(1e-12);
                c.rd = rd;
                c.gain = gain;
            }
            return (c.target, c.gain);
        }
        let a = targets.log_setting(plan.rows.0, f0, tract);
        let target = if plan.blend > 0.0 {
            a.blend(&targets.log_setting(plan.rows.1, f0, tract), plan.blend)
        } else {
            a
        };
        let response = PowerResponse::new(&target.to_setting(), f0, sample_rate);
        let gain = gain_of(&response);
        self.cached = Some(Cached {
            rows: plan.rows,
            blend: plan.blend,
            f0,
            tract,
            rd,
            target,
            response,
            gain,
        });
        (target, gain)
    }

    /// One smoothing step (a one-pole in log-frequency, speed-limited). Returns the
    /// largest change it made and the share of the one-pole's step it took (1 unless
    /// the speed limit held it back), so the loudness can keep in step.
    fn smooth_towards(
        &mut self,
        target: &LogSetting,
        mouth: [f32; 3],
        rate: f32,
        dt: f32,
    ) -> (f32, f32) {
        let Some(current) = &mut self.smoothed else {
            self.smoothed = Some(*target);
            self.mouth = mouth;
            return (f32::INFINITY, 1.0); // first tick of a note: the coefficients must be set
        };
        // The one-pole's step for the fastest-moving resonance frequency; if it would
        // move faster than the limit, every coordinate takes the same smaller share, so
        // the vowel still travels in a straight line and nothing gets ahead.
        let fastest = (0..LogSetting::FREQUENCIES.len())
            .map(|i| LogSetting::FREQUENCIES[i])
            .map(|i| ((target.log[i] - current.log[i]) * rate).abs())
            .fold(0.0_f32, f32::max);
        let limit = MAX_SPEED * dt;
        let share = if fastest > limit {
            limit / fastest
        } else {
            1.0
        };
        let rate = rate * share;

        for (m, t) in self.mouth.iter_mut().zip(mouth) {
            *m += (t - *m) * rate;
        }
        let mut moved = 0.0_f32;
        for (x, y) in current
            .log
            .iter_mut()
            .zip(target.log)
            .chain(current.lin.iter_mut().zip(target.lin))
        {
            let step = (y - *x) * rate;
            if (y - *x).abs() <= SETTLED {
                *x = y; // arrive exactly
            } else {
                *x += step;
            }
            moved = moved.max(step.abs());
        }
        (moved, share)
    }

    /// One sample.
    #[inline]
    pub fn tick(&mut self, tables: &GlottalTables, adsr: &Adsr, s: &VoiceSettings) -> f32 {
        let src = self.source.tick(tables, &s.source);
        // Klatt (1980): in voiced fricatives the frication noise is modulated by the
        // voicing, louder while the glottis is open.
        let noise = if self.tract.fricating() {
            self.frication_noise.white() * if src.open { 1.0 } else { 0.6 }
        } else {
            0.0
        };
        let out = self.tract.tick(src.voiced, src.breath, noise);
        self.loudness_ramp.0 += self.loudness_ramp.1;
        out * self.envelope.tick(adsr) * self.gain * self.loudness_ramp.0
    }

    pub fn flush(&mut self) {
        self.tract.flush();
    }

    pub fn view(&self) -> VoiceView {
        let s = &self.setting;
        let nasal = (s.nasal_pole.0 / s.nasal_zero.0).ln().abs() * 2.0;
        VoiceView {
            f0: self.pitch.exp2(),
            formants: [s.formants[0], s.formants[1], s.formants[2], s.formants[3]],
            bandwidths: [
                s.bandwidths[0],
                s.bandwidths[1],
                s.bandwidths[2],
                s.bandwidths[3],
            ],
            mouth: self.mouth,
            nasality: nasal.min(1.0),
            frication: s.frication.min(1.0),
            phoneme: self.sounding_phoneme() as u8 as f32,
        }
    }

    /// The phoneme being heard right now (the onset while it lasts).
    pub fn sounding_phoneme(&self) -> Phoneme {
        match self.gesture.step.onset {
            Some(onset) if self.gesture.age < self.gesture.onset => onset,
            _ => self.gesture.step.nucleus,
        }
    }

    /// The loudness gain now (for tests).
    #[doc(hidden)]
    pub fn loudness(&self) -> f32 {
        self.loudness_ramp.0
    }

    /// The current, smoothed tract setting (for tests and telemetry).
    pub fn setting(&self) -> &TractSetting {
        &self.setting
    }
}

/// The one-pole coefficient that covers 95 % of a step in `time` seconds when applied
/// every `dt` seconds.
pub fn approach(dt: f32, time: f32) -> f32 {
    // 95 % = three time constants.
    let tau = (time / 3.0).max(1e-4);
    1.0 - (-dt / tau).exp()
}
