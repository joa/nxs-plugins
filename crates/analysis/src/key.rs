//! Key: which of the 24 major and minor keys a piece of audio is in.
//!
//! This is the Krumhansl–Schmuckler key-finding algorithm (Krumhansl, "Cognitive
//! Foundations of Musical Pitch", 1990, ch. 4), run on audio instead of a score:
//!
//! 1. A chroma vector: how much of the sound's spectrum falls on each of the 12
//!    pitch classes (C, C♯, …, B), from 55 Hz to 4 kHz, summed over the whole signal.
//!    Each frequency also credits the pitches it would be the 2nd, 3rd and 4th
//!    harmonic of, weighted 0.6^(h−1) (the harmonic weighting of Gómez's HPCP, 2006,
//!    "Tonal description of music audio signals", PhD thesis, UPF). Without it, a
//!    major chord's 3rd and 5th harmonics (its fifth and third) pull the chroma
//!    towards the dominant: a C major cadence of ordinary harmonic tones read as G
//!    major.
//! 2. Its correlation with the probe-tone profiles of Krumhansl and Kessler (1982,
//!    "Tracing the dynamic changes in perceived tonal organization in a spatial
//!    representation of musical keys", Psychological Review 89): how well each pitch
//!    class was judged to fit a major or a minor key context. Rotated to each of the
//!    12 tonics, that is 24 candidates.
//! 3. The key is the best correlated candidate.
//!
//! It knows nothing about the plugin that made the audio: it listens to pitch classes
//! only. Validated in the tests below on cadences in all 24 keys.

use nxs_dsp::fft::{blackman_harris, power_spectrum};

/// Krumhansl & Kessler (1982) probe-tone ratings, tonic first.
pub const MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
pub const MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Harmonics credited per frequency, and the weight per step (Gómez 2006).
const HARMONICS: usize = 4;
const HARMONIC_WEIGHT: f64 = 0.6;

pub const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    /// Pitch class of the tonic, 0 = C.
    pub tonic: usize,
    pub minor: bool,
    /// Correlation with the winning profile, −1..1.
    pub score: f64,
    /// How far the winner is ahead of the runner-up (correlation difference).
    pub margin: f64,
}

impl Key {
    pub fn name(&self) -> String {
        format!(
            "{} {}",
            NAMES[self.tonic],
            if self.minor { "minor" } else { "major" }
        )
    }
}

/// The chroma vector of `samples`: spectral magnitude per pitch class (A4 = 440 Hz).
pub fn chroma(samples: &[f32], rate: f64) -> [f64; 12] {
    const N: usize = 8192;
    let window = blackman_harris(N);
    let mut chroma = [0.0; 12];
    let mut start = 0;
    while start + N <= samples.len() {
        let power = power_spectrum(&samples[start..start + N], &window, N);
        for (bin, &p) in power.iter().enumerate().skip(1) {
            let hz = bin as f64 * rate / N as f64;
            if !(55.0..=4000.0).contains(&hz) {
                continue;
            }
            for h in 1..=HARMONICS {
                let pitch = 69.0 + 12.0 * (hz / h as f64 / 440.0).log2();
                let class = (pitch.round() as i64).rem_euclid(12) as usize;
                chroma[class] += p.sqrt() * HARMONIC_WEIGHT.powi(h as i32 - 1);
            }
        }
        start += N / 2;
    }
    chroma
}

/// The key of `samples`.
pub fn key(samples: &[f32], rate: f64) -> Key {
    key_of_chroma(&chroma(samples, rate))
}

pub fn key_of_chroma(chroma: &[f64; 12]) -> Key {
    let mut scores: Vec<(f64, usize, bool)> = Vec::with_capacity(24);
    for tonic in 0..12 {
        for (minor, profile) in [(false, &MAJOR_PROFILE), (true, &MINOR_PROFILE)] {
            let rotated: [f64; 12] = core::array::from_fn(|pc| profile[(pc + 12 - tonic) % 12]);
            scores.push((correlation(chroma, &rotated), tonic, minor));
        }
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    Key {
        tonic: scores[0].1,
        minor: scores[0].2,
        score: scores[0].0,
        margin: scores[0].0 - scores[1].0,
    }
}

fn correlation(a: &[f64; 12], b: &[f64; 12]) -> f64 {
    let ma = a.iter().sum::<f64>() / 12.0;
    let mb = b.iter().sum::<f64>() / 12.0;
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        ab += (a[i] - ma) * (b[i] - mb);
        aa += (a[i] - ma).powi(2);
        bb += (b[i] - mb).powi(2);
    }
    if aa == 0.0 || bb == 0.0 {
        0.0
    } else {
        ab / (aa * bb).sqrt()
    }
}

/// A cadence in a key, for tests: I–IV–V–I (minor: i–iv–V–i, the V major as in
/// harmonic minor), each chord 0.5 s of tones with `harmonics` harmonics (amplitude
/// 1/h) around octave 4.
pub fn cadence(tonic: usize, minor: bool, harmonics: usize, rate: f64) -> Vec<f32> {
    let third = if minor { 3 } else { 4 };
    let chords: [[i32; 3]; 4] = [
        [0, third, 7],
        [5, 5 + third, 12],
        [7, 11, 14],
        [0, third, 7],
    ];
    let len = (rate * 0.5) as usize;
    let mut out = Vec::with_capacity(4 * len);
    for chord in chords {
        for i in 0..len {
            let t = i as f64 / rate;
            let mut s = 0.0;
            for &step in &chord {
                let hz = 261.63 * 2f64.powf((tonic as i32 + step) as f64 / 12.0);
                for h in 1..=harmonics {
                    s += (std::f64::consts::TAU * hz * h as f64 * t).sin() / h as f64;
                }
            }
            out.push((0.1 * s) as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_key_of_cadences_in_all_24_keys() {
        // Pure sines, ordinary harmonic tones and bright ones.
        for harmonics in [1, 6, 12] {
            for (tonic, name) in NAMES.iter().enumerate() {
                for minor in [false, true] {
                    let k = key(&cadence(tonic, minor, harmonics, 48000.0), 48000.0);
                    assert_eq!(
                        (k.tonic, k.minor),
                        (tonic, minor),
                        "{} {minor}, {harmonics} harmonics: got {}",
                        name,
                        k.name()
                    );
                }
            }
        }
    }

    #[test]
    fn profiles_pick_their_own_key() {
        // The profile itself, as a chroma, is its own key with correlation 1.
        let chroma: [f64; 12] = core::array::from_fn(|pc| MINOR_PROFILE[(pc + 12 - 9) % 12]);
        let k = key_of_chroma(&chroma);
        assert_eq!((k.tonic, k.minor), (9, true));
        assert!((k.score - 1.0).abs() < 1e-12);
    }
}
