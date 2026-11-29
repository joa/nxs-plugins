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

pub mod env;
pub mod math;
pub mod osc;
pub mod smooth;

pub use env::{Adsr, AdsrSettings, Envelope};
pub use math::{db_to_gain, lerp, midi_to_hz};
pub use osc::{Phasor, SteppedSine, sine};
pub use smooth::Smoothed;
