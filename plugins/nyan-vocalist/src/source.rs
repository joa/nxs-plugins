//! The glottal source: what the vocal folds put into the tract.
//!
//! ```text
//!  pitch ─ vibrato ─ jitter ─► phase ──► LF wavetable (Rd) ─ × shimmer ─┬─► voiced
//!                                │                                      │
//!                                └─ open/closed ─► × white noise ───────┴─► breath
//! ```
//!
//! Perturbations are in the units voice science reports, so the knobs mean what a
//! clinician's analysis (Praat, MDVP) would measure on the output:
//!
//! - **Jitter (local, %)**: mean absolute difference between consecutive periods,
//!   divided by the mean period. Each period gets an independent Gaussian offset of
//!   standard deviation σ; consecutive differences then have mean |Δ| = 2σ/√π, so
//!   σ = jitter·√π/2.
//! - **Shimmer (local, %)**: the same measure for the peak amplitude of each period.
//! - **Vibrato**: a sine on log-pitch at `rate` Hz with a peak deviation of `depth`
//!   cents, faded in over the first 300 ms of a note as singers do.

use core::f32::consts::{PI, TAU};
use nxs_dsp::Noise;
use nxs_dsp::glottal::{GlottalTables, TableSlot};

/// Settings that change at control rate.
#[derive(Clone, Copy, Debug)]
pub struct SourceSettings {
    /// LF shape parameter (0.3 pressed … 2.7 breathy).
    pub rd: f32,
    /// Jitter and shimmer, as fractions (0.01 = 1 %).
    pub jitter: f32,
    pub shimmer: f32,
    /// Breath noise level relative to the voiced pulse, 0..1.
    pub breath: f32,
    pub vibrato_rate: f32,
    pub vibrato_cents: f32,
}

/// One voice's source state.
#[derive(Clone, Copy, Debug)]
pub struct Source {
    phase: f32,
    vibrato_phase: f32,
    /// Seconds since the note began (for the vibrato fade-in).
    age: f32,
    /// Multipliers for the current period.
    period_scale: f32,
    amplitude: f32,
    /// Phase increment per sample, ramped linearly across each control block so the
    /// vibrato is smooth without a sine and an exponential on every sample.
    increment: f32,
    increment_step: f32,
    fresh: bool,
    slot: TableSlot,
    noise: Noise,
}

/// What the source produced for one sample.
#[derive(Clone, Copy, Debug)]
pub struct SourceOut {
    /// The voiced pulse (glottal flow derivative).
    pub voiced: f32,
    /// Aspiration noise, louder while the glottis is open.
    pub breath: f32,
    /// True during the open phase (used to modulate frication in voiced fricatives).
    pub open: bool,
}

const VIBRATO_FADE_SECONDS: f32 = 0.3;

impl Source {
    pub fn new(seed: u32) -> Self {
        Self {
            phase: 0.0,
            vibrato_phase: 0.0,
            age: 0.0,
            period_scale: 1.0,
            amplitude: 1.0,
            increment: 0.0,
            increment_step: 0.0,
            fresh: true,
            slot: TableSlot::default(),
            noise: Noise::new(seed),
        }
    }

    /// A new note from silence: start the cycle and the vibrato fresh.
    pub fn restart(&mut self) {
        self.phase = 0.0;
        self.vibrato_phase = 0.0;
        self.age = 0.0;
        self.fresh = true;
    }

    /// The pitch actually sung this instant (vibrato applied), Hz.
    pub fn sung_pitch(&self, f0: f32, s: &SourceSettings) -> f32 {
        let fade = (self.age / VIBRATO_FADE_SECONDS).min(1.0);
        let cents = s.vibrato_cents * fade * (TAU * self.vibrato_phase).sin();
        f0 * fast_exp2(cents / 1200.0)
    }

    /// Control-rate update for the next `samples` samples: advances the vibrato, sets
    /// the pitch ramp, and picks the wavetables for the pitch and tenseness.
    pub fn prepare(
        &mut self,
        tables: &GlottalTables,
        f0: f32,
        s: &SourceSettings,
        samples: usize,
        sample_rate: f32,
    ) {
        let dt = samples as f32 / sample_rate;
        self.age += dt;
        self.vibrato_phase = (self.vibrato_phase + s.vibrato_rate * dt).fract();

        // Ramp to the pitch due at the end of this block.
        let target = self.sung_pitch(f0, s) / sample_rate;
        if self.fresh {
            self.increment = target;
            self.fresh = false;
        }
        self.increment_step = (target - self.increment) / samples as f32;

        // Choose by the highest pitch vibrato and jitter can reach, so no partial ever
        // crosses Nyquist.
        let reach = fast_exp2(s.vibrato_cents / 1200.0) * (1.0 + 3.0 * s.jitter);
        self.slot = tables.slot(f0 * reach, s.rd);
    }

    /// One sample.
    #[inline]
    pub fn tick(&mut self, tables: &GlottalTables, s: &SourceSettings) -> SourceOut {
        self.increment += self.increment_step;
        self.phase += self.increment * self.period_scale;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            if self.phase >= 1.0 {
                self.phase = 0.0; // only at absurd pitches; never in range
            }
            self.new_period(s);
        }

        let voiced = tables.read(&self.slot, self.phase) * self.amplitude;
        // Klatt (1980): aspiration is halved during the closed phase. The open phase
        // is roughly the first 60 % of the cycle for a modal voice.
        let open = self.phase < 0.6;
        let breath = if s.breath > 0.0 {
            self.noise.white() * s.breath * if open { 1.0 } else { 0.5 }
        } else {
            0.0
        };
        SourceOut {
            voiced,
            breath,
            open,
        }
    }

    /// Draws this period's jitter and shimmer.
    fn new_period(&mut self, s: &SourceSettings) {
        let half_sqrt_pi = 0.5 * PI.sqrt();
        let jitter = (s.jitter * half_sqrt_pi * self.noise.gaussian()).clamp(-0.2, 0.2);
        let shimmer = (s.shimmer * half_sqrt_pi * self.noise.gaussian()).clamp(-0.5, 0.5);
        // A longer period is a lower pitch.
        self.period_scale = 1.0 / (1.0 + jitter);
        self.amplitude = 1.0 + shimmer;
    }
}

/// 2^x for |x| < 1 (vibrato range), accurate to about 1e-5.
#[inline]
fn fast_exp2(x: f32) -> f32 {
    // Taylor series of e^{x ln 2}; five terms cover ±1 octave.
    let y = x * core::f32::consts::LN_2;
    1.0 + y * (1.0 + y * (0.5 + y * (1.0 / 6.0 + y * (1.0 / 24.0 + y * (1.0 / 120.0)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> SourceSettings {
        SourceSettings {
            rd: 1.0,
            jitter: 0.0,
            shimmer: 0.0,
            breath: 0.0,
            vibrato_rate: 5.5,
            vibrato_cents: 0.0,
        }
    }

    /// Period lengths from rising zero crossings of the voiced output.
    fn periods(jitter: f32) -> Vec<f32> {
        let rate = 48000.0;
        let tables = GlottalTables::new(rate);
        let mut s = settings();
        s.jitter = jitter;
        let mut source = Source::new(7);
        let mut starts = Vec::new();
        let mut last_phase = 0.0;
        for i in 0..rate as usize * 4 {
            if i % 16 == 0 {
                source.prepare(&tables, 200.0, &s, 16, rate);
            }
            source.tick(&tables, &s);
            if source.phase < last_phase {
                starts.push(i as f32 - source.phase / (200.0 / rate));
            }
            last_phase = source.phase;
        }
        starts.windows(2).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn jitter_knob_reads_as_local_jitter() {
        for target in [0.005, 0.01, 0.02] {
            let p = periods(target);
            let mean = p.iter().sum::<f32>() / p.len() as f32;
            let local = p.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>()
                / (p.len() - 1) as f32
                / mean;
            assert!(
                (local / target - 1.0).abs() < 0.15,
                "target {target}, measured {local}"
            );
        }
    }

    #[test]
    fn vibrato_reaches_its_depth_after_the_fade() {
        let s = SourceSettings {
            vibrato_cents: 50.0,
            ..settings()
        };
        let mut source = Source::new(1);
        source.age = 1.0;
        source.vibrato_phase = 0.25;
        let cents = 1200.0 * (source.sung_pitch(440.0, &s) / 440.0).log2();
        assert!((cents - 50.0).abs() < 0.1, "{cents}");
    }
}
