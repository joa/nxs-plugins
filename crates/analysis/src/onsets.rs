//! Onsets: when each hit starts, to a fraction of a millisecond, even inside fast rolls.
//!
//! [`crate::pluck::onsets`] finds the hits of a loop in 1 ms frames and waits 50 ms
//! after each, so it can't see a roll (a 1/64 note at 180 BPM is 20.8 ms). This one is
//! a spectral flux with a short window and a fine hop, after Böck & Widmer's
//! SuperFlux ("Maximum filter vibrato suppression for onset detection", DAFx 2013):
//!
//! ```text
//!  x ─ hop 32 (0.67 ms at 48 kHz) ─┬─ 40–300 Hz:  Hann 2048, 8 log bands  ─┐
//!                                  ├─ 0.3–2 kHz:  Hann 512, 12 log bands  ─┼─ L = log(1 + γ·|X| / median|X|)
//!                                  └─ 2–18 kHz:   Hann 128, 16 log bands  ─┘
//!       └─ flux(i) = Σ_bands max(0, L_i[b] − max(L_{i−lag}[b−1..b+1])), lag = half a window
//!            └─ peaks: a local maximum over ±3 ms, above 2 × the moving median + a floor
//! ```
//!
//! **When an onset is.** Frame `i − lag` starts half a window before frame `i`, so the
//! flux of a click is largest when the click sits at the centre of frame `i`'s window
//! (where the Hann weight is 1 and the earlier frame's is 0). The onset time is that
//! frame's centre, refined by a parabola through the peak and its neighbours. A hit
//! with a slow attack peaks a little later than its first sample; the tests state how
//! much for each kind of hit (`bias`), and the rhythm statistics built on top only
//! compare hits with each other or with a grid fitted to them, where a constant bias
//! cancels.
//!
//! **Why bands and a maximum filter.** Bands make a loud low note count as much as a
//! quiet bright hat; comparing against the largest of three neighbouring bands one
//! lag earlier stops a held note that wobbles in pitch from reading as new onsets.
//!
//! Validated in the tests below on hits with known start times (clicks, noise
//! bursts, a kick with a pitch drop, a metallic hit) over a noise-and-chord
//! background, including accelerating rolls down to 10 ms between hits, and in
//! `examples/onsets_validate.rs` through an MP3 round trip.

use crate::fft::fft;
use std::f64::consts::PI;

/// Settings of the detector. The defaults were set on the synthetic hits of the tests
/// (never on music); see the module notes.
#[derive(Clone, Copy, Debug)]
pub struct OnsetSettings {
    /// Hop, samples at 48 kHz (scaled with the rate).
    pub hop: usize,
    /// Band groups, each with its own window.
    pub groups: [Group; 3],
    /// Log compression of each band's RMS magnitude against its median over the
    /// signal: L = ln(1 + γ·|X| / median|X|).
    pub gamma: f64,
    /// A peak must be the largest flux within this many seconds either side.
    pub max_window: f64,
    /// The moving median runs from `mean_before` before to `mean_after` after (seconds).
    pub mean_before: f64,
    pub mean_after: f64,
    /// A peak must exceed `ratio` times the moving median plus `floor`. The floor is
    /// absolute: bands are measured against their own median, so a steady noise
    /// floor gives the same flux at any level.
    pub ratio: f64,
    pub floor: f64,
    /// Two onsets are never closer than this (seconds); the stronger one stays.
    pub min_gap: f64,
}

impl Default for OnsetSettings {
    fn default() -> Self {
        Self {
            hop: 32,
            groups: [
                Group {
                    low_hz: 40.0,
                    high_hz: 300.0,
                    window: 2048,
                    bands: 8,
                },
                Group {
                    low_hz: 300.0,
                    high_hz: 2000.0,
                    window: 512,
                    bands: 12,
                },
                Group {
                    low_hz: 2000.0,
                    high_hz: 18000.0,
                    window: 128,
                    bands: 16,
                },
            ],
            gamma: 0.3,
            max_window: 0.003,
            mean_before: 0.1,
            mean_after: 0.03,
            ratio: 2.0,
            floor: 4.0,
            min_gap: 0.005,
        }
    }
}

/// Bands from `low_hz` to `high_hz`, analysed with a window of `window` samples at
/// 48 kHz (scaled with the rate).
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub low_hz: f64,
    pub high_hz: f64,
    pub window: usize,
    pub bands: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    /// Seconds from the first sample.
    pub time: f64,
    /// The flux at the peak, in units of the track's mean flux (for ranking).
    pub strength: f64,
}

/// The detection function: one flux value per hop, and the time of each value (the
/// centre of its window, in seconds).
pub struct Flux {
    pub values: Vec<f64>,
    pub hop_seconds: f64,
    /// Time of `values[0]`.
    pub first: f64,
}

impl Flux {
    pub fn time(&self, i: f64) -> f64 {
        self.first + i * self.hop_seconds
    }
}

/// The band edges, in FFT bins, of `bands` log-spaced bands from `low_hz` to `high_hz`;
/// bands narrower than a bin share bins with their neighbours rather than vanish.
fn band_edges(bands: usize, low_hz: f64, high_hz: f64, n: usize, rate: f64) -> Vec<(usize, usize)> {
    let bin = rate / n as f64;
    let high = high_hz.min(rate * 0.49);
    (0..bands)
        .map(|b| {
            let f0 = low_hz * (high / low_hz).powf(b as f64 / bands as f64);
            let f1 = low_hz * (high / low_hz).powf((b + 1) as f64 / bands as f64);
            let k0 = (f0 / bin).floor() as usize;
            let k1 = ((f1 / bin).ceil() as usize).max(k0 + 1).min(n / 2);
            (k0.min(n / 2 - 1), k1)
        })
        .collect()
}

/// The spectral flux of `samples` (mono).
///
/// Each band group has its own window, all centred on the same instants, so a click
/// peaks in every group at the same hop. Low bands need a long window: under a
/// window shorter than a bass note's period, the note's magnitude flickers with its
/// phase and reads as a stream of onsets.
pub fn flux(samples: &[f32], rate: f64, s: &OnsetSettings) -> Flux {
    let scale = rate / 48000.0;
    let hop = ((s.hop as f64 * scale).round() as usize).max(1);
    let longest = s
        .groups
        .iter()
        .map(|g| ((g.window as f64 * scale).round() as usize).next_power_of_two())
        .max()
        .unwrap_or(256);
    let half = longest / 2;
    let frames = samples.len().saturating_sub(longest) / hop + 1;
    let at = |i: isize| -> f64 {
        if i < 0 || i as usize >= samples.len() {
            0.0
        } else {
            samples[i as usize] as f64
        }
    };

    let mut values = vec![0.0; frames];
    for g in &s.groups {
        let n = ((g.window as f64 * scale).round() as usize).next_power_of_two();
        let lag = (n / 2).div_ceil(hop);
        let window: Vec<f64> = (0..n)
            .map(|i| (PI * i as f64 / n as f64).sin().powi(2))
            .collect();
        let edges = band_edges(g.bands, g.low_hz, g.high_hz, n, rate);
        let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
        // Each band's RMS magnitude per frame.
        let mut mags: Vec<Vec<f64>> = Vec::with_capacity(frames);
        for f in 0..frames {
            // Frame f is centred on sample f·hop + half, whatever its length.
            let start = (f * hop + half) as isize - (n / 2) as isize;
            for i in 0..n {
                re[i] = at(start + i as isize) * window[i];
                im[i] = 0.0;
            }
            fft(&mut re, &mut im);
            mags.push(
                edges
                    .iter()
                    .map(|&(k0, k1)| {
                        let e: f64 = (k0..k1).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
                        (e / (k1 - k0) as f64).sqrt()
                    })
                    .collect(),
            );
        }
        // Compress relative to each band's median over the whole signal: what is
        // usually there stays near the linear part of the log, so the flicker of a
        // steady noise floor stays small, and a hit above it counts in decibels.
        let medians: Vec<f64> = (0..edges.len())
            .map(|b| {
                let mut column: Vec<f64> = mags.iter().map(|m| m[b]).collect();
                column.sort_by(f64::total_cmp);
                column
                    .get(column.len() / 2)
                    .copied()
                    .unwrap_or(0.0)
                    .max(1e-9)
            })
            .collect();
        let logs: Vec<Vec<f64>> = mags
            .iter()
            .map(|m| {
                m.iter()
                    .zip(&medians)
                    .map(|(x, med)| (1.0 + s.gamma * x / med).ln())
                    .collect()
            })
            .collect();
        for i in lag..frames {
            let (now, before) = (&logs[i], &logs[i - lag]);
            let mut sum = 0.0;
            for b in 0..now.len() {
                let lo = b.saturating_sub(1);
                let hi = (b + 1).min(now.len() - 1);
                let reference = before[lo..=hi].iter().fold(f64::MIN, |m, &v| m.max(v));
                sum += (now[b] - reference).max(0.0);
            }
            values[i] += sum;
        }
    }
    Flux {
        values,
        hop_seconds: hop as f64 / rate,
        first: half as f64 / rate,
    }
}

/// The onsets of `samples` (mono), in time order.
pub fn onsets(samples: &[f32], rate: f64, s: &OnsetSettings) -> Vec<Onset> {
    let flux = flux(samples, rate, s);
    peaks(&flux, s)
}

/// Picks the onsets from a detection function.
pub fn peaks(flux: &Flux, s: &OnsetSettings) -> Vec<Onset> {
    let v = &flux.values;
    if v.is_empty() {
        return Vec::new();
    }
    let frames = |seconds: f64| (seconds / flux.hop_seconds).round().max(1.0) as usize;
    let (wmax, before, after) = (
        frames(s.max_window),
        frames(s.mean_before),
        frames(s.mean_after),
    );
    let mean_all = v.iter().sum::<f64>() / v.len() as f64;
    if mean_all <= 0.0 {
        return Vec::new();
    }

    // The moving median, on a coarse grid (every `step` hops) to keep it cheap.
    let step = (before / 8).max(1);
    let coarse: Vec<f64> = (0..v.len().div_ceil(step))
        .map(|c| {
            let i = c * step;
            let (a, b) = (i.saturating_sub(before), (i + after + 1).min(v.len()));
            let mut w = v[a..b].to_vec();
            let mid = w.len() / 2;
            *w.select_nth_unstable_by(mid, f64::total_cmp).1
        })
        .collect();

    let mut found: Vec<Onset> = Vec::new();
    for i in 1..v.len() - 1 {
        let lo = i.saturating_sub(wmax);
        let hi = (i + wmax).min(v.len() - 1);
        // The first of equal maxima wins, so a flat top gives one peak.
        if v[lo..i].iter().any(|&x| x >= v[i]) || v[i + 1..=hi].iter().any(|&x| x > v[i]) {
            continue;
        }
        let median = coarse[(i / step).min(coarse.len() - 1)];
        if v[i] < s.ratio * median + s.floor {
            continue;
        }
        // Parabola through the peak and its neighbours.
        let (l, c, r) = (v[i - 1], v[i], v[i + 1]);
        let den = l - 2.0 * c + r;
        let delta = if den < 0.0 {
            (0.5 * (l - r) / den).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let onset = Onset {
            time: flux.time(i as f64 + delta),
            strength: c / mean_all,
        };
        match found.last_mut() {
            Some(last) if onset.time - last.time < s.min_gap => {
                if onset.strength > last.strength {
                    *last = onset;
                }
            }
            _ => found.push(onset),
        }
    }
    found
}

/// How a detector's onsets compare with known ones.
#[derive(Clone, Debug, Default)]
pub struct Match {
    /// Detected minus true time (s), for every true onset that was found.
    pub errors: Vec<f64>,
    /// True onsets with no detection within the tolerance.
    pub missed: usize,
    /// Detections that matched no true onset.
    pub extra: usize,
}

/// Pairs detections with true onsets, each at most once, nearest first, within
/// `tolerance` seconds.
pub fn match_onsets(truth: &[f64], found: &[f64], tolerance: f64) -> Match {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    let mut j0 = 0;
    for (i, &t) in truth.iter().enumerate() {
        while j0 < found.len() && found[j0] < t - tolerance {
            j0 += 1;
        }
        let mut j = j0;
        while j < found.len() && found[j] <= t + tolerance {
            pairs.push(((found[j] - t).abs(), i, j));
            j += 1;
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used_t = vec![false; truth.len()];
    let mut used_f = vec![false; found.len()];
    let mut errors = vec![f64::NAN; truth.len()];
    for (_, i, j) in pairs {
        if !used_t[i] && !used_f[j] {
            used_t[i] = true;
            used_f[j] = true;
            errors[i] = found[j] - truth[i];
        }
    }
    Match {
        errors: errors.iter().copied().filter(|e| e.is_finite()).collect(),
        missed: used_t.iter().filter(|u| !**u).count(),
        extra: used_f.iter().filter(|u| !**u).count(),
    }
}

/// Reference hits with known start times, for validating the detector here and in
/// `examples/onsets_validate.rs`.
pub mod reference {
    use std::f64::consts::{LN_10, TAU};

    /// The kinds of hit in the validation set.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hit {
        /// One sample.
        Click,
        /// White noise, 2 ms linear attack, 40 ms exponential decay (a snare or hat).
        Noise,
        /// A sine falling from 200 to 50 Hz in 30 ms, 1 ms attack, 250 ms decay, with
        /// a 3 ms noise tick on top (Boots & Cats Machine's kick has one too).
        Kick,
        /// The bell partials of Whiskers' Metal (rounded ratios) on 900 Hz, 0.5 ms
        /// attack, 300 ms decay, with a 2 ms noise strike on top.
        Metal,
    }

    pub const ALL: [Hit; 4] = [Hit::Click, Hit::Noise, Hit::Kick, Hit::Metal];

    /// Adds one hit starting at sample `at` with peak gain `gain`. With `choke`, the
    /// hit is cut that many samples after it starts, with a 1 ms fade, as a sampler
    /// or drum machine cuts a hit that is played again (a roll).
    pub fn add(
        x: &mut [f32],
        rate: f64,
        hit: Hit,
        at: usize,
        gain: f64,
        seed: u32,
        choke: Option<usize>,
    ) {
        let mut state = seed.wrapping_mul(747796405).wrapping_add(2891336453);
        let mut white = move || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0
        };
        let len = match hit {
            Hit::Click => 1,
            Hit::Noise => (0.25 * rate) as usize,
            Hit::Kick | Hit::Metal => (1.2 * rate) as usize,
        };
        let len = choke.map_or(len, |c| len.min(c));
        let fade = (0.001 * rate) as usize;
        let mut phase = 0.0;
        for k in 0..len.min(x.len().saturating_sub(at)) {
            let t = k as f64 / rate;
            let cut = match choke {
                Some(c) if c >= k => ((c - k) as f64 / fade as f64).min(1.0),
                _ => 1.0,
            };
            let attack = |a: f64| (t / a).min(1.0);
            let y = match hit {
                Hit::Click => 1.0,
                Hit::Noise => attack(0.002) * (-3.0 * LN_10 * t / 0.04 * 0.5).exp() * white(),
                Hit::Kick => {
                    let f = 50.0 + 150.0 * (-t / 0.008).exp();
                    phase += TAU * f / rate;
                    let tick = 0.3 * (1.0 - t / 0.003).max(0.0) * white();
                    attack(0.001) * (-3.0 * LN_10 * t / 0.25).exp() * phase.sin() + tick
                }
                Hit::Metal => {
                    const RATIOS: [f64; 5] = [0.5141, 1.0, 1.2408, 1.6763, 2.0899];
                    let s: f64 = RATIOS
                        .iter()
                        .enumerate()
                        .map(|(m, r)| {
                            (TAU * 900.0 * r * t + m as f64).sin() / (1.0 + m as f64 * 0.3)
                        })
                        .sum();
                    let strike = 0.3 * (1.0 - t / 0.002).max(0.0) * white();
                    attack(0.0005) * (-3.0 * LN_10 * t / 0.3).exp() * s / 3.0 + strike
                }
            };
            x[at + k] += (gain * cut * y) as f32;
        }
    }

    /// A background with no onsets: pinkish noise at −36 dBFS RMS and a held
    /// three-note chord of soft saws at about −26 dBFS.
    pub fn background(rate: f64, len: usize, seed: u32) -> Vec<f32> {
        let mut state = seed.wrapping_mul(2654435761).wrapping_add(7);
        let mut lp = 0.0;
        let mut out = vec![0.0f32; len];
        for (i, o) in out.iter_mut().enumerate() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let w = (state >> 8) as f64 / (1u32 << 24) as f64 * 2.0 - 1.0;
            lp += 0.05 * (w - lp);
            let t = i as f64 / rate;
            let chord: f64 = [110.0, 164.8, 220.0]
                .iter()
                .map(|f| {
                    (1..12)
                        .map(|h| (TAU * f * h as f64 * t).sin() / (h * h) as f64)
                        .sum::<f64>()
                })
                .sum();
            *o = (0.06 * lp + 0.5 * w * 0.01 + 0.02 * chord) as f32;
        }
        out
    }

    /// Hits of one kind at known times: single hits with gaps from 40 to 400 ms, then
    /// an accelerating roll (60 → 10 ms between hits) and a steady one (12 ms), at
    /// levels from −6 to −18 dBFS, over the background.
    pub fn scene(hit: Hit, seed: u32) -> (Vec<f32>, Vec<f64>) {
        const RATE: f64 = 48000.0;
        let len = (12.0 * RATE) as usize;
        let mut x = background(RATE, len, seed);
        let mut truth = Vec::new();
        let mut t = 0.3;
        let mut k = 0u32;
        let level = |k: u32| 10f64.powf(-(6.0 + (k * 7 % 13) as f64) / 20.0);
        // Single hits.
        while t < 5.0 {
            truth.push(t);
            t += 0.04 + 0.36 * ((k * 37 % 11) as f64 / 10.0);
            k += 1;
        }
        // Accelerating roll: 12 hits, gaps falling geometrically from 60 to 10 ms.
        t = 6.0;
        for j in 0..12 {
            truth.push(t);
            t += 0.06 * (10.0f64 / 60.0).powf(j as f64 / 10.0);
        }
        // Steady 12 ms roll.
        t = 8.0;
        for _ in 0..16 {
            truth.push(t);
            t += 0.012;
        }
        let singles = truth.iter().filter(|&&t| t < 5.0).count();
        let mut snapped = Vec::new();
        for (j, &t) in truth.iter().enumerate() {
            let at = (t * RATE).round() as usize;
            // A roll's hits share one level: −8 dBFS for the accelerating roll,
            // −14 dBFS for the steady one.
            let gain = match j {
                j if j < singles => level(j as u32),
                j if j < singles + 12 => 10f64.powf(-8.0 / 20.0),
                _ => 10f64.powf(-14.0 / 20.0),
            };
            // Rolls are choked by their next hit; single hits ring out.
            let next = truth.get(j + 1).map(|n| (n * RATE).round() as usize - at);
            let choke = if j >= singles { next } else { None };
            add(&mut x, RATE, hit, at, gain, seed + j as u32, choke);
            snapped.push(at as f64 / RATE);
        }
        (x, snapped)
    }
}

#[cfg(test)]
mod tests {
    use super::reference::{ALL, Hit, add, background, scene};
    use super::*;

    const RATE: f64 = 48000.0;

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn known_hits_are_found_on_time_over_a_background() {
        let mut failures = 0;
        for hit in ALL {
            let (x, truth) = scene(hit, 3);
            let all = onsets(&x, RATE, &OnsetSettings::default());
            let found: Vec<f64> = all.iter().map(|o| o.time).collect();
            let extras: Vec<String> = all
                .iter()
                .filter(|o| truth.iter().all(|t| (t - o.time).abs() > 0.005))
                .map(|o| format!("{:.3}s/{:.1}", o.time, o.strength))
                .collect();
            let missed: Vec<String> = truth
                .iter()
                .filter(|t| found.iter().all(|f| (*f - **t).abs() > 0.005))
                .map(|t| format!("{t:.3}"))
                .collect();
            println!(
                "  extras: {}  missed: {}",
                extras.join(" "),
                missed.join(" ")
            );
            let m = match_onsets(&truth, &found, 0.005);
            let bias = median(m.errors.clone());
            let spread = median(m.errors.iter().map(|e| (e - bias).abs()).collect());
            let worst = m.errors.iter().fold(0.0f64, |w, e| w.max((e - bias).abs()));
            println!(
                "{hit:?}: {} of {} found, {} extra, bias {:+.3} ms, median |dev| {:.3} ms, worst {:.3} ms",
                m.errors.len(),
                truth.len(),
                m.extra,
                bias * 1e3,
                spread * 1e3,
                worst * 1e3
            );
            // Thresholds, per kind of hit (50 hits): at most 1 missed and 2 extra; a
            // bias (the onset read later than the first sample, for slow attacks)
            // under 1.5 ms; every hit within 0.5 ms of its kind's bias.
            failures += (m.missed > 1) as u32 + (m.extra > 2) as u32;
            failures += (bias.abs() >= 0.0015) as u32 + (worst >= 0.0005) as u32;
        }
        assert_eq!(failures, 0);
    }

    #[test]
    fn the_background_alone_has_no_onsets() {
        let x = background(RATE, (5.0 * RATE) as usize, 9);
        let mut with_one = x.clone();
        add(
            &mut with_one,
            RATE,
            Hit::Noise,
            (2.0 * RATE) as usize,
            0.5,
            1,
            None,
        );
        // The background alone: its mean flux is tiny, so the relative threshold must
        // not turn its fluctuations into onsets once a single hit sets the scale.
        let found = onsets(&with_one, RATE, &OnsetSettings::default());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0].time - 2.0).abs() < 0.0015);
    }

    #[test]
    fn matching_pairs_each_onset_once() {
        let m = match_onsets(&[1.0, 1.01, 2.0], &[1.002, 1.5, 2.001], 0.005);
        assert_eq!(m.errors.len(), 2);
        assert_eq!(m.missed, 1);
        assert_eq!(m.extra, 1);
    }
}
