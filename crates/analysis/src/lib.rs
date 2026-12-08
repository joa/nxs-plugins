//! Offline audio measurements, for tests and benchmarks. Never part of a plugin's wasm.
//!
//! Everything here answers one question about a rendered signal, in units a person can
//! check against a reference:
//!
//! - [`formants`]: where the vocal-tract resonances are (Hz) and how wide (Hz), by LPC,
//!   the same way Praat's "To Formant (burg)" does it.
//! - [`aliasing`]: how much energy sits off the harmonic series of a known pitch (dB).
//! - [`offgrid`]: aliasing in dBFS for any known set of partials (detuned unison).
//! - [`stereo`]: mono-sum loss, per band and per moment, and channel correlation.
//! - [`spectral`]: where a noise's energy sits (centre of gravity, spectral peak).
//! - [`distortion`]: a waveshaper's fingerprint: harmonic levels, slope, even/odd,
//!   intermodulation, crest factor and DC.
//! - [`sweep`]: frequency response and harmonic distortion from one exponential sweep.
//! - [`echoes`]: the loudness of each echo of a delay, and the depth of a null.
//! - [`lag`]: how many samples one signal trails another, by cross-correlation.
//! - [`clicks`]: how far broadband transients rise above the steady sound (dB).
//! - [`loudness`]: loudness (LUFS), loudness range and true peak (dBTP), validated
//!   against EBU Tech 3341 and 3342.
//! - [`tone`]: one steady tone's frequency in cents, its AM and its sidebands.
//! - [`texture`]: spectral flatness, autocorrelation (repetition) and pre-echo.
//! - [`wav`]: reading and writing WAV files, so renders can be listened to and
//!   cross-checked in other tools.
//!
//! The code favours clarity over speed: it runs in tests, not on the audio thread.

pub mod aliasing;
pub mod clicks;
pub mod distortion;
pub mod echoes;
pub use nxs_dsp::fft;
pub mod formants;
pub mod harmonics;
pub mod key;
pub mod lag;
pub mod loudness;
pub mod lpc;
pub mod modes;
pub mod offgrid;
pub mod onsets;
pub mod partials;
pub mod pluck;
pub mod resample;
pub mod rhythm;
pub mod spectral;
pub mod stereo;
pub mod sweep;
pub mod synth;
pub mod texture;
pub mod tone;
pub mod wav;

pub use aliasing::{Aliasing, aliasing};
pub use clicks::{Clicks, clicks};
pub use formants::{Formant, FormantSettings, formants, formants_of_partials, harmonic_formants};
pub use loudness::{LoudnessReport, loudness, loudness_range};
pub use offgrid::{OffGrid, off_grid, saw_partials};
pub use wav::{read_wav, read_wav_channels, read_wav_stereo, write_wav, write_wav_stereo};

/// Root-mean-square level.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Largest absolute sample.
pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Power ratio in decibels, with a floor so silence doesn't give `-inf`.
pub fn power_db(ratio: f64) -> f64 {
    10.0 * ratio.max(1e-30).log10()
}

/// Distance between two frequencies in semitones (positive if `measured` is higher).
pub fn semitones(measured: f64, reference: f64) -> f64 {
    12.0 * (measured / reference).log2()
}

/// Deterministic white noise in −0.5..0.5 (an LCG), for analyser tests.
pub fn noise_signal(seed: u32, len: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(2654435761).wrapping_add(1);
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        })
        .collect()
}
