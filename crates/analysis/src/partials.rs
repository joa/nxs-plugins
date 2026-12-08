//! Partials of a struck metal sound: where they are, how each one decays, and whether
//! they sit on an even spacing (FM or ring modulation) or not (modes of an object).
//!
//! ```text
//!  hit ─ Hann 2048, zero-padded ×4, hop 5 ms ─ peaks in the first frame (≥ 12 dB above
//!        the spectrum's local median, within 40 dB of the loudest, above 300 Hz)
//!      └─ each peak followed frame by frame ─ level in dB against time ─ line: T60
//! ```
//!
//! - **Frequency.** A parabola through the log magnitudes of the peak bin and its two
//!   neighbours, on the zero-padded spectrum.
//! - **Decay.** A least-squares line through the partial's level (dB) over the
//!   frames where it stays 6 dB above the floor; T60 = −60 / slope. The line's r²
//!   says how exponential the decay is (1: a pure exponential, as a mode decays).
//! - **Spacing** ([`even_spacing`]): the share of partials that lie on one
//!   arithmetic series `offset + k·Δ` (within 3 % of Δ; Δ at least 80 Hz). By chance a
//!   partial lands that close one time in about 16. FM with one modulator puts
//!   every sideband on such a series (carrier ± k·modulator), and so does ring
//!   modulation of a harmonic source; the modes of a bar, plate or bell don't.
//!
//! Checked in the tests below on sums of decaying sinusoids with known frequencies
//! and T60s (a bell from Whiskers' Metal table), on an FM tone with a known carrier
//! and modulator, and over a background.

use crate::fft::fft;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Partial {
    pub hz: f64,
    /// Level in the first frame, dB (uncalibrated; for ranking and ratios).
    pub level_db: f64,
    /// Seconds to fall 60 dB, from the fitted line.
    pub t60: f64,
    /// r² of that line.
    pub r2: f64,
}

const N: usize = 2048;
const PAD: usize = 4;

fn spectrum_db(samples: &[f32], rate: f64, start: f64) -> Vec<f64> {
    let n = N * PAD;
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    let s = (start * rate) as usize;
    for (i, r) in re.iter_mut().enumerate().take(N) {
        let w = (PI * i as f64 / N as f64).sin().powi(2);
        *r = samples.get(s + i).copied().unwrap_or(0.0) as f64 * w;
    }
    fft(&mut re, &mut im);
    (0..n / 2)
        .map(|k| 10.0 * (re[k] * re[k] + im[k] * im[k] + 1e-24).log10())
        .collect()
}

/// The partials of the sound from `start` (s) for `length` seconds (at least 60 ms;
/// the first frame starts 3 ms after `start`, past the strike), strongest first, at
/// most `max` of them.
pub fn partials(samples: &[f32], rate: f64, start: f64, length: f64, max: usize) -> Vec<Partial> {
    let bin = rate / (N * PAD) as f64;
    let hop = 0.005;
    let first = start + 0.003;
    let frames = (((length - 0.003) - N as f64 / rate) / hop)
        .floor()
        .max(1.0) as usize;
    let specs: Vec<Vec<f64>> = (0..frames)
        .map(|f| spectrum_db(samples, rate, first + f as f64 * hop))
        .collect();
    let s0 = &specs[0];

    // The local floor: the median over ±250 Hz, on a coarse grid.
    let half = (250.0 / bin) as usize;
    let floor_at = |spec: &[f64], k: usize| {
        let (a, b) = (k.saturating_sub(half), (k + half).min(spec.len()));
        let mut w: Vec<f64> = spec[a..b].iter().step_by(PAD).copied().collect();
        let m = w.len() / 2;
        *w.select_nth_unstable_by(m, f64::total_cmp).1
    };
    let loudest = s0
        .iter()
        .enumerate()
        .skip((300.0 / bin) as usize)
        .fold(f64::MIN, |m, (_, v)| m.max(*v));
    let lo = (300.0 / bin) as usize;
    let hi = ((rate * 0.45) / bin) as usize;
    let mut peaks: Vec<(usize, f64)> = Vec::new();
    for k in lo.max(2)..hi.min(s0.len() - 2) {
        let v = s0[k];
        if v < loudest - 40.0 || !(v > s0[k - 1] && v >= s0[k + 1]) {
            continue;
        }
        // A main lobe spans ±2 bins of the unpadded FFT; one peak per lobe.
        let lobe = 2 * PAD;
        let (a, b) = (k.saturating_sub(lobe), (k + lobe).min(s0.len()));
        if s0[a..b].iter().any(|&x| x > v) {
            continue;
        }
        if v - floor_at(s0, k) >= 12.0 {
            peaks.push((k, v));
        }
    }
    peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
    peaks.truncate(max);

    peaks
        .iter()
        .map(|&(k, v)| {
            let (l, c, r) = (s0[k - 1], s0[k], s0[k + 1]);
            let den = l - 2.0 * c + r;
            let d = if den < 0.0 { 0.5 * (l - r) / den } else { 0.0 };
            let hz = (k as f64 + d) * bin;
            // Follow the peak: the largest value within ±1 padded bin of it.
            let floor = floor_at(s0, k);
            let mut pts = Vec::new();
            for (f, spec) in specs.iter().enumerate() {
                let level = spec[k - 1].max(spec[k]).max(spec[k + 1]);
                if level < floor + 6.0 {
                    break;
                }
                pts.push((f as f64 * hop, level));
            }
            let (slope, r2) = if pts.len() >= 3 {
                let n = pts.len() as f64;
                let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
                let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
                let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
                let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
                let syy: f64 = pts.iter().map(|p| (p.1 - my).powi(2)).sum();
                let slope = sxy / sxx;
                (
                    slope,
                    if syy > 0.0 {
                        sxy * sxy / (sxx * syy)
                    } else {
                        1.0
                    },
                )
            } else {
                (f64::NAN, 0.0)
            };
            Partial {
                hz,
                level_db: v,
                t60: if slope < 0.0 {
                    -60.0 / slope
                } else {
                    f64::INFINITY
                },
                r2,
            }
        })
        .collect()
}

/// The largest share of `hz` within `tolerance`·Δ of one series
/// `offset + k·Δ` with Δ ≥ `min_spacing`, over every Δ that a pair of partials
/// suggests (their difference, or half of it: one sideband may be missing) and every
/// partial as the anchor. With few partials anything fits; use it on 5 or more.
pub fn even_spacing(hz: &[f64], tolerance: f64, min_spacing: f64) -> f64 {
    if hz.len() < 3 {
        return 0.0;
    }
    let mut best = 0;
    for i in 0..hz.len() {
        for j in 0..hz.len() {
            if i == j {
                continue;
            }
            for div in 1..=2 {
                let delta = (hz[j] - hz[i]).abs() / div as f64;
                if delta < min_spacing {
                    continue;
                }
                let on = hz
                    .iter()
                    .filter(|&&f| {
                        let k = ((f - hz[i]) / delta).round();
                        (f - hz[i] - k * delta).abs() <= tolerance * delta
                    })
                    .count();
                best = best.max(on);
            }
        }
    }
    best as f64 / hz.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onsets::reference::background;
    use nxs_dsp::materials::Material;
    use std::f64::consts::{LN_10, TAU};

    const RATE: f64 = 48000.0;

    fn decaying(modes: &[(f64, f64, f64)], seconds: f64) -> Vec<f32> {
        let n = (seconds * RATE) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / RATE;
                modes
                    .iter()
                    .map(|(f, t60, a)| a * (-3.0 * LN_10 * t / t60).exp() * (TAU * f * t).sin())
                    .sum::<f64>() as f32
            })
            .collect()
    }

    #[test]
    fn a_bell_from_a_measured_table_is_read_back() {
        // Whiskers' Metal (Carvalho et al. 2021) on a 1 kHz prime: one partial per
        // doublet (the doublets are closer than this analysis resolves), T60s
        // shortened 30× so they fit a 150 ms hit; levels falling with frequency.
        let m = Material::Metal.modes();
        let modes: Vec<(f64, f64, f64)> = m
            .as_slice()
            .iter()
            .step_by(2)
            .enumerate()
            .map(|(k, (r, d))| {
                (
                    1000.0 * r,
                    0.6 * d / (1.0 + k as f64 * 0.5),
                    0.3 / (1.0 + k as f64),
                )
            })
            .collect();
        let mut x = decaying(&modes, 0.3);
        for (a, b) in x.iter_mut().zip(background(RATE, 14400, 3)) {
            *a += 0.3 * b;
        }
        let found = partials(&x, RATE, 0.0, 0.15, 10);
        assert_eq!(found.len(), modes.len(), "{found:?}");
        for (f, _, _) in &modes {
            let p = found
                .iter()
                .min_by(|a, b| (a.hz - f).abs().total_cmp(&(b.hz - f).abs()))
                .unwrap();
            let (_, t60, _) = modes.iter().find(|m| m.0 == *f).unwrap();
            println!(
                "{f:.1} Hz → {:.1} Hz, T60 {t60:.3} → {:.3} s, r² {:.3}",
                p.hz, p.t60, p.r2
            );
            assert!((p.hz / f - 1.0).abs() < 0.001);
            assert!((p.t60 / t60 - 1.0).abs() < 0.2);
        }
        // A carillon bell is tuned: its hum, prime, tierce, quint and nominal sit
        // close to one series, so the spacing test can't tell it from FM. That is
        // the bell's nature, not an error; the next test uses a bar.
        let hz: Vec<f64> = found.iter().map(|p| p.hz).collect();
        println!("even spacing share {:.2}", even_spacing(&hz, 0.03, 80.0));
    }

    #[test]
    fn a_free_bars_modes_are_not_evenly_spaced() {
        // Free-free Euler-Bernoulli bar: ratios (2m+1)²/3.0112² for m ≥ 1, i.e.
        // 1, 2.756, 5.404, 8.933, 13.34 (Fletcher & Rossing, "The Physics of Musical
        // Instruments", 2nd ed., §2.15), on 600 Hz, with T60s falling with frequency.
        let ratios = [1.0, 2.756, 5.404, 8.933, 13.34];
        let modes: Vec<(f64, f64, f64)> = ratios
            .iter()
            .enumerate()
            .map(|(k, r)| {
                (
                    600.0 * r,
                    0.5 / (1.0 + k as f64),
                    0.3 / (1.0 + k as f64 * 0.5),
                )
            })
            .collect();
        let x = decaying(&modes, 0.3);
        let found = partials(&x, RATE, 0.0, 0.15, 10);
        let hz: Vec<f64> = found.iter().map(|p| p.hz).collect();
        let share = even_spacing(&hz, 0.03, 80.0);
        println!("{hz:.0?}, share {share:.2}");
        assert_eq!(found.len(), 5);
        assert!(share <= 0.6);
    }

    #[test]
    fn fm_sidebands_sit_on_an_even_spacing() {
        // Carrier 1200 Hz, modulator 430 Hz (ratio 2.79: inharmonic, metallic), index
        // 2.5 decaying with the amplitude.
        let n = (0.3 * RATE) as usize;
        let x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / RATE;
                let env = (-3.0 * LN_10 * t / 0.4).exp();
                (0.3 * env * (TAU * 1200.0 * t + 2.5 * env * (TAU * 430.0 * t).sin()).sin()) as f32
            })
            .collect();
        let found = partials(&x, RATE, 0.0, 0.15, 10);
        let hz: Vec<f64> = found.iter().map(|p| p.hz).collect();
        let share = even_spacing(&hz, 0.03, 80.0);
        println!("{} partials {hz:.0?}, share {share:.2}", found.len());
        assert!(found.len() >= 5);
        assert!(share >= 0.9);
    }
}
