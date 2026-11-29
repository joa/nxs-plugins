//! Reference signals with exactly known properties, to check the analysers against.

use std::f64::consts::PI;

/// A formant to synthesise: centre and bandwidth in Hz.
#[derive(Clone, Copy, Debug)]
pub struct Resonance {
    pub frequency: f64,
    pub bandwidth: f64,
}

impl Resonance {
    pub const fn new(frequency: f64, bandwidth: f64) -> Self {
        Self {
            frequency,
            bandwidth,
        }
    }
}

/// A textbook vowel with exactly known formants, shaped like a real voice:
///
/// ```text
/// impulses at f0 ─ glottal low-pass (−12 dB/oct) ─ formant resonators ─ lip radiation (+6 dB/oct)
/// ```
///
/// The glottal low-pass is Klatt's (1980) RGP, a resonator at 0 Hz with a 100 Hz
/// bandwidth; radiation is a first difference. The net −6 dB/octave slope is what the
/// analysers' pre-emphasis expects to undo.
///
/// Impulses fall on the nearest sample, which jitters the period by up to one sample;
/// at 48 kHz that is far below anything the formant analysis can see.
pub fn pulse_vowel(f0: f64, formants: &[Resonance], sample_rate: f64, seconds: f64) -> Vec<f32> {
    let n = (seconds * sample_rate) as usize;
    let period = sample_rate / f0;
    let mut x: Vec<f64> = vec![0.0; n];
    let mut next = 0.0;
    for (i, s) in x.iter_mut().enumerate() {
        if i as f64 >= next {
            *s = 1.0;
            next += period;
        }
    }
    resonate(&mut x, Resonance::new(0.0, 100.0), sample_rate);
    for r in formants {
        resonate(&mut x, *r, sample_rate);
    }
    for i in (1..x.len()).rev() {
        x[i] -= x[i - 1];
    }
    let peak = x.iter().fold(0.0_f64, |m, s| m.max(s.abs())).max(1e-12);
    x.iter().map(|s| (s / peak * 0.5) as f32).collect()
}

/// Klatt's digital resonator, in place.
pub fn resonate(x: &mut [f64], r: Resonance, sample_rate: f64) {
    let t = 1.0 / sample_rate;
    let c = -(-2.0 * PI * r.bandwidth * t).exp();
    let b = 2.0 * (-PI * r.bandwidth * t).exp() * (2.0 * PI * r.frequency * t).cos();
    let a = 1.0 - b - c;
    let (mut y1, mut y2) = (0.0, 0.0);
    for s in x.iter_mut() {
        let y = a * *s + b * y1 + c * y2;
        y2 = y1;
        y1 = y;
        *s = y;
    }
}

/// A sawtooth summed from its harmonics below Nyquist (perfectly band-limited), and the
/// naive one (a ramp that jumps), to calibrate the aliasing measure.
pub fn sawtooth(f0: f64, sample_rate: f64, seconds: f64, band_limited: bool) -> Vec<f32> {
    let n = (seconds * sample_rate) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 / sample_rate;
            if band_limited {
                let harmonics = (sample_rate / 2.0 / f0).floor() as usize;
                let sum: f64 = (1..=harmonics)
                    .map(|k| (2.0 * PI * k as f64 * f0 * t).sin() / k as f64)
                    .sum();
                (sum * 0.3) as f32
            } else {
                let phase = (f0 * t).fract();
                ((phase - 0.5) * 0.9) as f32
            }
        })
        .collect()
}
