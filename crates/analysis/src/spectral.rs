//! Where a sound's energy sits: the numbers phonetics papers report for noises.
//!
//! - [`centroid`]: the spectral centre of gravity (the power-weighted mean frequency,
//!   "CoG" or first spectral moment; Forrest, Weismer, Milenkovic & Dougall,
//!   "Statistical analysis of word-initial voiceless obstruents", JASA 84(1), 1988).
//! - [`peak`]: the frequency of the strongest region of a smoothed spectrum, which is
//!   how a fricative's "spectral peak" is read (Jongman, Wayland & Wong 2000).
//! - [`share_above`]: the part of the power above a frequency.
//! - [`crossing_frequency`]: the frequency of a near-sinusoid from its rising zero
//!   crossings, interpolated between samples.
//!
//! All spectra are Hann-windowed power spectra of the whole slice, zero-padded to a
//! power of two; frequencies are in Hz.

use crate::fft::fft;
use std::f64::consts::PI;

/// One-sided power spectrum and its bin width.
fn spectrum(samples: &[f32], sample_rate: f64) -> (Vec<f64>, f64) {
    let n = samples.len().next_power_of_two().max(1024);
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    let len = samples.len();
    for (i, &s) in samples.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / len.max(2) as f64).cos();
        re[i] = s as f64 * w;
    }
    fft(&mut re, &mut im);
    let power = (0..=n / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect();
    (power, sample_rate / n as f64)
}

/// Spectral centre of gravity between `band.0` and `band.1` Hz.
pub fn centroid(samples: &[f32], sample_rate: f64, band: (f64, f64)) -> f64 {
    let (power, bin) = spectrum(samples, sample_rate);
    let (mut weighted, mut total) = (0.0, 0.0);
    for (k, p) in power.iter().enumerate() {
        let f = k as f64 * bin;
        if f >= band.0 && f <= band.1 {
            weighted += f * p;
            total += p;
        }
    }
    if total > 0.0 { weighted / total } else { 0.0 }
}

/// Frequency of the strongest point of the spectrum between `band.0` and `band.1`
/// Hz, after smoothing it over `smoothing` Hz (a moving average of the power), so a
/// noise's random ripple doesn't decide the peak.
pub fn peak(samples: &[f32], sample_rate: f64, band: (f64, f64), smoothing: f64) -> f64 {
    let (power, bin) = spectrum(samples, sample_rate);
    let half = ((smoothing / bin) / 2.0).round().max(0.0) as usize;
    let (mut best, mut best_f) = (-1.0, 0.0);
    for k in 0..power.len() {
        let f = k as f64 * bin;
        if f < band.0 || f > band.1 {
            continue;
        }
        let lo = k.saturating_sub(half);
        let hi = (k + half).min(power.len() - 1);
        let mean = power[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64;
        if mean > best {
            best = mean;
            best_f = f;
        }
    }
    best_f
}

/// Share of the power (20 Hz up to Nyquist) that lies above `hz`, 0..1.
pub fn share_above(samples: &[f32], sample_rate: f64, hz: f64) -> f64 {
    let (power, bin) = spectrum(samples, sample_rate);
    let (mut above, mut total) = (0.0, 0.0);
    for (k, p) in power.iter().enumerate() {
        let f = k as f64 * bin;
        if f < 20.0 {
            continue;
        }
        total += p;
        if f > hz {
            above += p;
        }
    }
    if total > 0.0 { above / total } else { 0.0 }
}

/// Frequency of a near-sinusoid from its rising zero crossings, Hz (0 if fewer than
/// two crossings).
pub fn crossing_frequency(samples: &[f32], sample_rate: f64) -> f64 {
    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        let (a, b) = (samples[i - 1] as f64, samples[i] as f64);
        if a <= 0.0 && b > 0.0 {
            crossings.push(i as f64 - 1.0 + -a / (b - a));
        }
    }
    if crossings.len() < 2 {
        return 0.0;
    }
    (crossings.len() - 1) as f64 * sample_rate / (crossings[crossings.len() - 1] - crossings[0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise_signal;

    const RATE: f64 = 48000.0;

    fn sine(hz: f64, seconds: f64) -> Vec<f32> {
        (0..(RATE * seconds) as usize)
            .map(|i| (2.0 * PI * hz * i as f64 / RATE).sin() as f32)
            .collect()
    }

    #[test]
    fn centroid_of_a_sine_is_its_frequency_and_of_two_the_power_mean() {
        assert!((centroid(&sine(250.0, 0.5), RATE, (20.0, 24000.0)) - 250.0).abs() < 2.0);
        // Equal amplitudes at 1 and 3 kHz: the mean is 2 kHz.
        let two: Vec<f32> = sine(1000.0, 0.5)
            .iter()
            .zip(sine(3000.0, 0.5))
            .map(|(a, b)| a + b)
            .collect();
        assert!((centroid(&two, RATE, (20.0, 24000.0)) - 2000.0).abs() < 10.0);
        // White noise: the middle of the band.
        let noise = noise_signal(3, 1 << 16);
        assert!((centroid(&noise, RATE, (0.0, 24000.0)) - 12000.0).abs() < 300.0);
    }

    #[test]
    fn peak_finds_the_louder_of_two_tones_and_the_middle_of_a_resonance() {
        let two: Vec<f32> = sine(1500.0, 0.5)
            .iter()
            .zip(sine(4800.0, 0.5))
            .map(|(a, b)| 0.3 * a + b)
            .collect();
        assert!((peak(&two, RATE, (20.0, 20000.0), 50.0) - 4800.0).abs() < 50.0);
        // Noise through a 5 kHz resonance (bandwidth 500 Hz): the smoothed peak is there.
        let mut x: Vec<f64> = noise_signal(5, 1 << 16).iter().map(|&s| s as f64).collect();
        crate::synth::resonate(&mut x, crate::synth::Resonance::new(5000.0, 500.0), RATE);
        let x: Vec<f32> = x.iter().map(|&s| s as f32).collect();
        assert!((peak(&x, RATE, (20.0, 20000.0), 400.0) - 5000.0).abs() < 150.0);
    }

    #[test]
    fn share_above_splits_two_tones() {
        let two: Vec<f32> = sine(500.0, 0.5)
            .iter()
            .zip(sine(5000.0, 0.5))
            .map(|(a, b)| a + b)
            .collect();
        assert!((share_above(&two, RATE, 1600.0) - 0.5).abs() < 0.01);
    }

    #[test]
    fn crossing_frequency_of_a_sine() {
        assert!((crossing_frequency(&sine(45.3, 1.0), RATE) - 45.3).abs() < 0.01);
    }
}
