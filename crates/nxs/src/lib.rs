//! The bridge between a plugin and the NXS host.
//!
//! A plugin implements [`Plugin`] (and [`Instrument`] if it plays notes), then hands
//! its type to [`export_effect!`] or [`export_instrument!`]. The macro writes the
//! functions the host calls (`init`, `process`, `reset`, `noteOn`, ...). Plugin code
//! never touches raw pointers: it reads params and the transport through [`Host`] and
//! writes audio into the slices of [`Audio`].
//!
//! All `unsafe` code in the project lives in this crate.

mod buffers;
pub mod envelope;
mod exports;
mod host;
pub mod lfo;
mod state;

pub use buffers::{Scope, SharedBuffer};
pub use envelope::{EnvelopeParams, EnvelopeView};
pub use host::{Audio, Host, Transport};
pub use lfo::{LfoParams, LfoSettings, LfoView};
pub use state::State;

#[doc(hidden)]
pub use exports::Instance;

/// What every plugin implements.
pub trait Plugin: Sized + 'static {
    /// One more than the largest param id. Must match `plugin.json`.
    const NUM_PARAMS: i32;

    /// Builds the plugin. Called once from the host's `init`. Allocate everything here:
    /// `process` must not allocate.
    fn new(sample_rate: f32, host: &Host) -> Self;

    /// Renders one block. `audio.frames()` is anything from 1 to 4096 and can change on
    /// every call. Every output sample must be written, and must be finite.
    fn process(&mut self, host: &Host, audio: Audio<'_>);

    /// Clears tails and voices. Called when the transport stops and around offline
    /// renders, never after load.
    fn reset(&mut self) {}

    /// The device's custom state changed (or exists at load). Runs between blocks on
    /// the audio thread, so read what you need into memory you already own: no
    /// allocation. State written by the UI arrives here about once a second at most.
    fn state_changed(&mut self, _state: &State) {}
}

/// A plugin that plays notes.
pub trait Instrument: Plugin {
    /// `key` is 0..=127, `velocity` 1..=127 (never 0). Takes effect at block start.
    fn note_on(&mut self, key: u8, velocity: u8);

    /// Releases `key`.
    fn note_off(&mut self, key: u8);
}
