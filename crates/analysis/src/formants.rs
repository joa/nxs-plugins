//! Formant measurement by LPC, following Praat's "To Formant (burg)".
//!
//! ```text
//! signal ─ resample to 2·max_formant ─ pre-emphasis ─┬─ Gaussian frame ─ Burg LPC ─ roots ─ formants
//!                                                    └─ … every `step` seconds …
//! ```
//!
//! Each frame gives a list of resonances; the result is the median over all frames of
//! each formant number, which is robust to the odd frame where a pole goes missing.
//!
//! Limits (the same as Praat's): LPC needs several harmonics under each formant. When
//! the pitch is above about a third of F1 (C5 = 523 Hz, F1 of /i/ ≈ 300 Hz) the poles
//! lock onto harmonics instead, and no audio-only method can see a formant that sits
//! below the fundamental. Tests at high pitch therefore check the filter itself.

use crate::harmonics::partials;
use crate::lpc::{burg, discrete_all_pole, predictor_roots};
use crate::resample::resample;
use std::f64::consts::PI;

/// One resonance: centre frequency and -3 dB bandwidth, both in Hz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Formant {
    pub frequency: f64,
    pub bandwidth: f64,
}

/// Praat's defaults for an adult voice, apart from `max_formant`.
#[derive(Clone, Copy, Debug)]
pub struct FormantSettings {
    /// Formants to find below `max_formant` (Praat: 5).
    pub count: usize,
    /// Highest formant of interest, Hz (Praat: 5000 for men, 5500 for women).
    pub max_formant: f64,
    /// Effective window length in seconds; the Gaussian is twice as long (Praat: 0.025).
    pub window: f64,
    /// Pre-emphasis corner in Hz (Praat: 50).
    pub pre_emphasis: f64,
    /// Poles wider than this aren't counted as formants, Hz.
    pub max_bandwidth: f64,
}

impl Default for FormantSettings {
    fn default() -> Self {
        Self {
            count: 5,
            max_formant: 5500.0,
            window: 0.025,
            pre_emphasis: 50.0,
            max_bandwidth: 1000.0,
        }
    }
}

/// The median formants of a steady stretch of voice. Formant `i` of the result is the
/// median of formant `i` over every frame that had one.
pub fn formants(samples: &[f32], sample_rate: f64, settings: FormantSettings) -> Vec<Formant> {
    let frames = formant_track(samples, sample_rate, settings);
    let mut result = Vec::new();
    for i in 0..settings.count {
        let mut f: Vec<f64> = frames
            .iter()
            .filter_map(|fr| fr.get(i))
            .map(|x| x.frequency)
            .collect();
        let mut b: Vec<f64> = frames
            .iter()
            .filter_map(|fr| fr.get(i))
            .map(|x| x.bandwidth)
            .collect();
        // A formant number that most frames lack is noise, not a formant.
        if f.len() * 2 < frames.len() || f.is_empty() {
            break;
        }
        result.push(Formant {
            frequency: median(&mut f),
            bandwidth: median(&mut b),
        });
    }
    result
}

/// Formants of a steady, periodic note of known approximate pitch, by discrete
/// all-pole modelling of its harmonics (see [`discrete_all_pole`]).
///
/// Unlike frame-based LPC this doesn't drift towards harmonics, so it is the measure
/// to use on synthesised notes (no vibrato or jitter). It needs a stretch of about a
/// second, and at least `2·count` harmonics below `max_formant` to be well determined:
/// above about C5 for an adult voice it isn't, and nothing that only sees the audio is.
pub fn harmonic_formants(
    samples: &[f32],
    sample_rate: f64,
    f0: f64,
    s: FormantSettings,
) -> Vec<Formant> {
    let (_, list) = partials(samples, sample_rate, f0, s.max_formant - 50.0);
    let points: Vec<(f64, f64)> = list.iter().map(|p| (p.frequency, p.power)).collect();
    formants_of_partials(&points, s)
}

/// The same fit on given (Hz, power) points, e.g. harmonics already divided by a known
/// source spectrum (inverse filtering), which leaves only the tract to model.
pub fn formants_of_partials(points: &[(f64, f64)], s: FormantSettings) -> Vec<Formant> {
    let rate = 2.0 * s.max_formant;
    // The same +6 dB/octave pre-emphasis as the frame analysis (none if 0).
    let alpha = if s.pre_emphasis > 0.0 {
        (-2.0 * PI * s.pre_emphasis / rate).exp()
    } else {
        0.0
    };
    let points: Vec<(f64, f64)> = points
        .iter()
        .filter(|(hz, _)| *hz < s.max_formant - 50.0)
        .map(|&(hz, power)| {
            let w = 2.0 * PI * hz / rate;
            let emphasis = 1.0 - 2.0 * alpha * w.cos() + alpha * alpha;
            (w, power * emphasis)
        })
        .collect();
    let a = discrete_all_pole(&points, 2 * s.count);
    let mut found: Vec<Formant> = predictor_roots(&a)
        .into_iter()
        .filter(|r| r.im > 0.0)
        .map(|r| Formant {
            frequency: r.arg() * rate / (2.0 * PI),
            bandwidth: -r.abs().ln() * rate / PI,
        })
        .filter(|f| f.frequency > 50.0 && f.frequency < s.max_formant - 50.0)
        .filter(|f| f.bandwidth > 0.0 && f.bandwidth < s.max_bandwidth)
        .collect();
    found.sort_by(|a, b| a.frequency.total_cmp(&b.frequency));
    found
}

/// Formants of every frame, lowest first.
pub fn formant_track(samples: &[f32], sample_rate: f64, s: FormantSettings) -> Vec<Vec<Formant>> {
    let rate = 2.0 * s.max_formant;
    let mut x = resample(samples, sample_rate, rate);

    // Pre-emphasis: +6 dB/octave above `pre_emphasis`, so higher formants get poles too.
    let alpha = (-2.0 * PI * s.pre_emphasis / rate).exp();
    for i in (1..x.len()).rev() {
        x[i] -= alpha * x[i - 1];
    }

    let length = (2.0 * s.window * rate).round() as usize;
    let step = (s.window / 4.0 * rate).round().max(1.0) as usize;
    let window = gaussian(length);
    let order = 2 * s.count;

    let mut frames = Vec::new();
    let mut start = 0;
    while start + length <= x.len() {
        let frame: Vec<f64> = x[start..start + length]
            .iter()
            .zip(&window)
            .map(|(a, w)| a * w)
            .collect();
        let a = burg(&frame, order);
        let mut found: Vec<Formant> = predictor_roots(&a)
            .into_iter()
            .filter(|r| r.im > 0.0)
            .map(|r| Formant {
                frequency: r.arg() * rate / (2.0 * PI),
                bandwidth: -r.abs().ln() * rate / PI,
            })
            .filter(|f| f.frequency > 50.0 && f.frequency < s.max_formant - 50.0)
            .filter(|f| f.bandwidth < s.max_bandwidth)
            .collect();
        found.sort_by(|a, b| a.frequency.total_cmp(&b.frequency));
        frames.push(found);
        start += step;
    }
    frames
}

/// Praat's Gaussian window: exp(−12·(t/T − ½)²), edges at e^{−3}.
fn gaussian(n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let t = (i as f64 + 0.5) / n as f64 - 0.5;
            (-12.0 * t * t).exp()
        })
        .collect()
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{Resonance, pulse_vowel};

    fn vowel(f: [f64; 3]) -> [Resonance; 5] {
        [
            Resonance::new(f[0], 60.0),
            Resonance::new(f[1], 90.0),
            Resonance::new(f[2], 150.0),
            Resonance::new(3500.0, 200.0),
            Resonance::new(4500.0, 250.0),
        ]
    }

    /// The analyser's own accuracy on vowels with exactly known formants (Peterson &
    /// Barney's men's /ɑ i u/). This is the error budget behind the plugin tests'
    /// tolerances: DAP stays within 2 % wherever F1 is clearly above f0.
    #[test]
    fn harmonic_formants_are_accurate_while_f1_is_above_f0() {
        for f in [
            [730.0, 1090.0, 2440.0],
            [270.0, 2290.0, 3010.0],
            [300.0, 870.0, 2240.0],
        ] {
            for f0 in [98.0, 130.81, 196.0, 261.63] {
                if f[0] < 1.3 * f0 {
                    continue; // F1 at or below the fundamental: not observable from audio
                }
                let x = pulse_vowel(f0, &vowel(f), 48000.0, 1.5);
                let found = harmonic_formants(&x[12000..], 48000.0, f0, FormantSettings::default());
                for (want, got) in f.iter().zip(&found) {
                    let error = (got.frequency / want - 1.0).abs();
                    assert!(error < 0.02, "f0 {f0}: want {want} got {}", got.frequency);
                }
            }
        }
    }

    /// Frame LPC (Praat's method) is the right tool for recordings, which aren't
    /// perfectly periodic, but it is biased towards harmonics: within 6 % at C3.
    #[test]
    fn frame_formants_are_close_at_low_pitch() {
        let f = [730.0, 1090.0, 2440.0];
        let x = pulse_vowel(130.81, &vowel(f), 48000.0, 1.0);
        let found = formants(&x, 48000.0, FormantSettings::default());
        for (want, got) in f.iter().zip(&found) {
            assert!(
                (got.frequency / want - 1.0).abs() < 0.06,
                "want {want} got {}",
                got.frequency
            );
        }
    }
}
