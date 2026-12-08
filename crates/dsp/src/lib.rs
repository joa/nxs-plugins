//! Shared DSP building blocks for nxs plugins.
//!
//! Everything in here is plain, safe Rust with no knowledge of the NXS host. That keeps
//! it easy to read and lets `cargo test` run it natively. The host glue lives in the
//! `nxs` crate.
//!
//! Rules every type here follows, because `process` runs on the audio thread:
//! - no allocation after construction,
//! - every method works for any block size,
//! - outputs stay finite for finite inputs.

pub mod apu;
pub mod biquad;
pub mod blep;
pub mod capture;
pub mod chorus;
pub mod compressor;
pub mod crossover;
pub mod crush;
pub mod delay;
pub mod drums;
pub mod env;
pub mod excite;
pub mod fdn;
pub mod fft;
pub mod glottal;
pub mod halfband;
pub mod hash;
pub mod ladder;
pub mod latency;
pub mod level_match;
pub mod lf;
pub mod lfo;
pub mod limiter;
pub mod loudness;
pub mod materials;
pub mod math;
pub mod minblep;
pub mod modal;
pub mod noise;
pub mod osc;
pub mod oversample;
pub mod phase;
pub mod rfft;
pub mod saturate;
pub mod shaper;
pub mod simd;
pub mod smooth;
pub mod soft_square;
pub mod spectrum;
pub mod stft;
pub mod svf;
pub mod true_peak;
pub mod vocal;

pub use env::{Adsr, AdsrSettings, Envelope, Stage as EnvelopeStage};
pub use glottal::GlottalTables;
pub use loudness::{KWeighting, LoudnessMeter};
pub use math::{db_to_gain, lerp, midi_to_hz};
pub use noise::Noise;
pub use osc::{Phasor, SteppedSine, sine};
pub use saturate::{Saturator, TanhAdaa};
pub use smooth::Smoothed;
pub use svf::{Svf, SvfCoefficients};
pub use true_peak::TruePeak;
