//! Rhythm statistics on detected onsets: rolls, timing around a grid, and how much
//! one bar differs from the bars before it.
//!
//! The definitions were fixed before any music was measured, and every function is
//! checked below on events with known answers:
//!
//! - **Same sound** ([`fingerprint`], [`distance_db`]): the spectral shape of the
//!   first 20 ms after an onset (or up to the next onset), in 12 log bands, with its
//!   mean level removed. Two hits are the same sound when their shapes differ by at
//!   most [`SAME_SOUND_DB`] (RMS over the bands).
//! - **Roll** ([`rolls`]): at least 3 hits of the same sound, each following the
//!   last by less than ¾ of a sixteenth note (faster than the grid) and by more than
//!   the detector's 5 ms, where no gap is more than twice or less than half the gap
//!   before it. Other sounds may fall in between; they don't break the roll.
//! - **Curve** ([`fit_curve`]): the gaps of a roll fitted as constant, geometric
//!   (each gap a fixed ratio of the last: the log of the gap is a line) or linear
//!   (the gap itself is a line).
//! - **Grid** ([`grid_residuals`]): a sixteenth-note grid fitted to the onsets of
//!   every 4 bars by least squares, starting from the beat tracker's downbeats; the residual of
//!   each onset is its micro-timing. Even sixteenths fit the grid; odd ones measure
//!   swing.
//! - **Bar change** ([`bar_distance`]): each bar as the set of (32nd-note slot, sound
//!   class) pairs that hold an onset; the distance between two bars is the Jaccard
//!   distance of their sets (0: the same, 1: nothing in common).

use crate::fft::fft;
use std::f64::consts::PI;

/// Bands of a fingerprint.
pub const BANDS: usize = 12;
/// Two hits whose shapes differ by at most this (dB, RMS over the bands) are the
/// same sound. Checked in the tests: the same hit at levels 12 dB apart reads near 0,
/// different kinds of hit read well above.
pub const SAME_SOUND_DB: f64 = 6.0;

/// A hit's spectral shape: band levels in dB with their mean removed, and the mean.
#[derive(Clone, Copy, Debug)]
pub struct Fingerprint {
    pub shape: [f64; BANDS],
    pub level_db: f64,
    /// The band holding the most energy (0: lowest).
    pub loudest: usize,
}

/// The fingerprint of the sound starting at `time` (s), over `length` seconds (at
/// most 20 ms is used).
pub fn fingerprint(samples: &[f32], rate: f64, time: f64, length: f64) -> Fingerprint {
    let n = 2048;
    let len = ((length.min(0.02) * rate) as usize).clamp(16, n);
    let start = (time * rate).max(0.0) as usize;
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    for (i, r) in re.iter_mut().enumerate().take(len) {
        let w = (PI * (i as f64 + 0.5) / len as f64).sin().powi(2);
        *r = samples.get(start + i).copied().unwrap_or(0.0) as f64 * w;
    }
    fft(&mut re, &mut im);
    let bin = rate / n as f64;
    let (low, high) = (60.0f64, 16000.0f64.min(rate * 0.45));
    let mut bands = [0.0; BANDS];
    for (b, band) in bands.iter_mut().enumerate() {
        let f0 = low * (high / low).powf(b as f64 / BANDS as f64);
        let f1 = low * (high / low).powf((b + 1) as f64 / BANDS as f64);
        let (k0, k1) = (
            (f0 / bin) as usize,
            ((f1 / bin) as usize).max((f0 / bin) as usize + 1),
        );
        let e: f64 =
            (k0..k1).map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f64>() / (k1 - k0) as f64;
        *band = 10.0 * (e + 1e-20).log10();
    }
    let mean = bands.iter().sum::<f64>() / BANDS as f64;
    let loudest = (0..BANDS)
        .max_by(|&a, &b| bands[a].total_cmp(&bands[b]))
        .unwrap_or(0);
    let mut shape = [0.0; BANDS];
    for b in 0..BANDS {
        shape[b] = bands[b] - mean;
    }
    Fingerprint {
        shape,
        level_db: mean,
        loudest,
    }
}

/// RMS difference of two shapes, dB.
pub fn distance_db(a: &Fingerprint, b: &Fingerprint) -> f64 {
    let s: f64 = a
        .shape
        .iter()
        .zip(&b.shape)
        .map(|(x, y)| (x - y).powi(2))
        .sum();
    (s / BANDS as f64).sqrt()
}

/// A roll: the indices of its hits in the onset list, in time order.
#[derive(Clone, Debug, PartialEq)]
pub struct Roll {
    pub hits: Vec<usize>,
}

/// The rolls among `times` (s, sorted) with their fingerprints, at a sixteenth note
/// of `sixteenth` seconds. Each onset belongs to at most one roll.
pub fn rolls(times: &[f64], prints: &[Fingerprint], sixteenth: f64) -> Vec<Roll> {
    let max_gap = 0.75 * sixteenth;
    let min_gap = 0.005;
    let mut used = vec![false; times.len()];
    let mut out = Vec::new();
    for start in 0..times.len() {
        if used[start] {
            continue;
        }
        let mut hits = vec![start];
        let mut last_gap: Option<f64> = None;
        loop {
            let a = *hits.last().unwrap();
            // The next onset of the same sound within reach.
            let next = (a + 1..times.len())
                .take_while(|&j| times[j] - times[a] <= max_gap)
                .find(|&j| {
                    !used[j]
                        && times[j] - times[a] > min_gap
                        && distance_db(&prints[a], &prints[j]) <= SAME_SOUND_DB
                });
            let Some(j) = next else { break };
            let gap = times[j] - times[a];
            if let Some(g) = last_gap
                && !(0.5..=2.0).contains(&(gap / g))
            {
                break;
            }
            hits.push(j);
            last_gap = Some(gap);
        }
        if hits.len() >= 3 {
            for &h in &hits {
                used[h] = true;
            }
            out.push(Roll { hits });
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Constant,
    Geometric,
    Linear,
}

/// A roll's gaps, fitted.
#[derive(Clone, Copy, Debug)]
pub struct CurveFit {
    pub curve: Curve,
    /// The fitted first and last gap, seconds.
    pub first: f64,
    pub last: f64,
    /// RMS error of the chosen fit, seconds.
    pub error: f64,
}

/// Least-squares line through (k, y_k): (intercept, slope).
fn line(y: &[f64]) -> (f64, f64) {
    let n = y.len() as f64;
    let mk = (n - 1.0) / 2.0;
    let my = y.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (k, v) in y.iter().enumerate() {
        sxy += (k as f64 - mk) * (v - my);
        sxx += (k as f64 - mk).powi(2);
    }
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (my - slope * mk, slope)
}

/// Fits a roll's gaps (s). A roll whose fitted last gap is within 10 % of its first
/// is constant; otherwise the better of geometric and linear (smaller RMS error in
/// seconds) wins.
pub fn fit_curve(gaps: &[f64]) -> CurveFit {
    let rms = |pred: &dyn Fn(usize) -> f64| {
        (gaps
            .iter()
            .enumerate()
            .map(|(k, g)| (g - pred(k)).powi(2))
            .sum::<f64>()
            / gaps.len() as f64)
            .sqrt()
    };
    let last_k = gaps.len() - 1;
    let logs: Vec<f64> = gaps.iter().map(|g| g.ln()).collect();
    let (a, b) = line(&logs);
    let geometric = |k: usize| (a + b * k as f64).exp();
    let (c, d) = line(gaps);
    let linear = |k: usize| c + d * k as f64;
    let (eg, el) = (rms(&geometric), rms(&linear));
    let (curve, first, last, error) = if eg <= el {
        (Curve::Geometric, geometric(0), geometric(last_k), eg)
    } else {
        (Curve::Linear, linear(0), linear(last_k), el)
    };
    if gaps.len() < 3 || (last / first - 1.0).abs() < 0.1 {
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        return CurveFit {
            curve: Curve::Constant,
            first: mean,
            last: mean,
            error: rms(&|_| mean),
        };
    }
    CurveFit {
        curve,
        first,
        last,
        error,
    }
}

/// An onset placed on a bar's fitted sixteenth grid.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    /// Index into the onset list.
    pub onset: usize,
    /// Bar index (from the first downbeat) and sixteenth within the bar (0..16).
    pub bar: usize,
    pub sixteenth: usize,
    /// Onset minus its grid point, seconds.
    pub residual: f64,
}

/// Bars fitted together: programmed music keeps its tempo for many bars, and a
/// longer window leaves less of the timing in the fit (one offset and one slope per
/// window).
pub const GRID_BARS: usize = 4;

/// One fitted stretch of grid: sixteenth k (0..16·GRID_BARS) of it sits at
/// `offset + k·period` seconds, from bar `first_bar`.
#[derive(Clone, Copy, Debug)]
pub struct GridFit {
    pub first_bar: usize,
    pub start: f64,
    pub end: f64,
    pub offset: f64,
    pub period: f64,
}

/// Fits a sixteenth grid to every [`GRID_BARS`] bars. `downbeats` are the bar starts
/// from a beat tracker (s); a bar runs to the next downbeat and holds 16 sixteenths.
/// In each window the grid `t = a + p·k` is fitted by least squares to the onsets on
/// even sixteenths (8th notes) within an eighth of a sixteenth of the grid, twice
/// (the second pass against the first fit).
pub fn grid_fits(times: &[f64], downbeats: &[f64]) -> Vec<GridFit> {
    let mut out = Vec::new();
    let steps = (16 * GRID_BARS) as f64;
    let mut first = 0;
    while first + GRID_BARS < downbeats.len() {
        let (start, end) = (downbeats[first], downbeats[first + GRID_BARS]);
        let mut a = start;
        let mut p = (end - start) / steps;
        let members: Vec<usize> = (0..times.len())
            .filter(|&i| times[i] >= start - p / 2.0 && times[i] < end - p / 2.0)
            .collect();
        for _pass in 0..2 {
            let mut pts: Vec<(f64, f64)> = Vec::new();
            for &i in &members {
                let k = ((times[i] - a) / p).round();
                if (0.0..steps).contains(&k)
                    && k as i64 % 2 == 0
                    && (times[i] - a - k * p).abs() <= 0.125 * p
                {
                    pts.push((k, times[i]));
                }
            }
            if pts.len() < 3 {
                break;
            }
            let n = pts.len() as f64;
            let mk = pts.iter().map(|q| q.0).sum::<f64>() / n;
            let mt = pts.iter().map(|q| q.1).sum::<f64>() / n;
            let sxx: f64 = pts.iter().map(|q| (q.0 - mk).powi(2)).sum();
            if sxx <= 0.0 {
                break;
            }
            let sxy: f64 = pts.iter().map(|q| (q.0 - mk) * (q.1 - mt)).sum();
            p = sxy / sxx;
            a = mt - p * mk;
        }
        out.push(GridFit {
            first_bar: first,
            start,
            end,
            offset: a,
            period: p,
        });
        first += GRID_BARS;
    }
    out
}

/// Places `times` on the fitted grids, keeping onsets within `window` sixteenths of a
/// grid point (0.25 leaves out rolls, flams and triplets; 0.5 keeps everything, for a
/// histogram against a flat floor).
pub fn grid_residuals_within(times: &[f64], downbeats: &[f64], window: f64) -> Vec<Placed> {
    let steps = (16 * GRID_BARS) as f64;
    let mut out = Vec::new();
    for g in grid_fits(times, downbeats) {
        let p = g.period;
        for (i, &t) in times.iter().enumerate() {
            if t < g.start - p / 2.0 || t >= g.end - p / 2.0 {
                continue;
            }
            let k = ((t - g.offset) / p).round();
            let residual = t - g.offset - k * p;
            if (0.0..steps).contains(&k) && residual.abs() <= window * p {
                out.push(Placed {
                    onset: i,
                    bar: g.first_bar + k as usize / 16,
                    sixteenth: k as usize % 16,
                    residual,
                });
            }
        }
    }
    out
}

/// [`grid_residuals_within`] a quarter of a sixteenth.
pub fn grid_residuals(times: &[f64], downbeats: &[f64]) -> Vec<Placed> {
    grid_residuals_within(times, downbeats, 0.25)
}

/// Swing of one bar's placed onsets: the share of an eighth note the first sixteenth
/// of a pair gets (50 % straight), from the odd sixteenths' mean residual.
pub fn swing(placed: &[Placed], sixteenth_seconds: f64) -> Option<f64> {
    let odd: Vec<f64> = placed
        .iter()
        .filter(|q| q.sixteenth % 2 == 1)
        .map(|q| q.residual)
        .collect();
    if odd.is_empty() {
        return None;
    }
    let mean = odd.iter().sum::<f64>() / odd.len() as f64;
    Some(0.5 + mean / (2.0 * sixteenth_seconds))
}

/// A bar's pattern: the (32nd-note slot, sound class) pairs holding an onset.
pub fn bar_pattern(times: &[f64], classes: &[usize], start: f64, end: f64) -> Vec<(usize, usize)> {
    let slot = (end - start) / 32.0;
    let mut set: Vec<(usize, usize)> = times
        .iter()
        .zip(classes)
        .filter(|(t, _)| **t >= start - slot / 2.0 && **t < end - slot / 2.0)
        .map(|(t, c)| ((((t - start) / slot).round() as usize).min(31), *c))
        .collect();
    set.sort();
    set.dedup();
    set
}

/// Jaccard distance between two bar patterns: 0 the same, 1 nothing in common. Two
/// empty bars are the same.
pub fn bar_distance(a: &[(usize, usize)], b: &[(usize, usize)]) -> f64 {
    let common = a.iter().filter(|x| b.contains(x)).count();
    let union = a.len() + b.len() - common;
    if union == 0 {
        0.0
    } else {
        1.0 - common as f64 / union as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onsets::reference::{Hit, add, background};
    use crate::onsets::{OnsetSettings, onsets};

    const RATE: f64 = 48000.0;

    #[test]
    fn the_same_hit_is_the_same_sound_and_different_hits_are_not() {
        let mut x = background(RATE, (4.0 * RATE) as usize, 5);
        let hits = [
            (0.5, Hit::Noise, 0.5),
            (1.0, Hit::Noise, 0.125), // 12 dB quieter
            (1.5, Hit::Kick, 0.5),
            (2.0, Hit::Metal, 0.5),
            (2.5, Hit::Click, 0.5),
        ];
        for (k, (t, h, g)) in hits.iter().enumerate() {
            add(
                &mut x,
                RATE,
                *h,
                (t * RATE) as usize,
                *g,
                k as u32,
                Some((0.3 * RATE) as usize),
            );
        }
        let p: Vec<Fingerprint> = hits
            .iter()
            .map(|(t, _, _)| fingerprint(&x, RATE, *t, 0.02))
            .collect();
        let same = distance_db(&p[0], &p[1]);
        let different = [
            distance_db(&p[0], &p[2]),
            distance_db(&p[0], &p[3]),
            distance_db(&p[2], &p[3]),
        ];
        println!("same {same:.1} dB, different {different:.1?} dB");
        assert!(same < SAME_SOUND_DB);
        assert!(different.iter().all(|d| *d > SAME_SOUND_DB * 2.0));
    }

    /// A known scene: a 16th-note hat pattern on a grid at 170 BPM, with a geometric
    /// snare roll (8 hits, gaps 40 → 15 ms) and a linear one (6 hits, 20 → 45 ms).
    #[test]
    fn rolls_and_their_curves_are_recovered() {
        let sixteenth = 60.0 / 170.0 / 4.0;
        let mut x = background(RATE, (6.0 * RATE) as usize, 2);
        for k in 0..60 {
            let t = 0.2 + k as f64 * sixteenth;
            if !(1.5..2.4).contains(&t) && !(3.5..4.2).contains(&t) {
                add(
                    &mut x,
                    RATE,
                    Hit::Metal,
                    (t * RATE) as usize,
                    0.2,
                    100 + k,
                    Some((0.08 * RATE) as usize),
                );
            }
        }
        let mut planted = Vec::new();
        let mut roll = |x: &mut Vec<f32>, start: f64, gaps: Vec<f64>, seed: u32| {
            let mut t = start;
            let mut times = vec![t];
            for g in &gaps {
                t += g;
                times.push(t);
            }
            for (k, w) in times.windows(2).enumerate() {
                let choke = ((w[1] - w[0]) * RATE) as usize;
                add(
                    x,
                    RATE,
                    Hit::Noise,
                    (w[0] * RATE) as usize,
                    0.5,
                    seed + k as u32,
                    Some(choke),
                );
            }
            add(
                x,
                RATE,
                Hit::Noise,
                (t * RATE) as usize,
                0.5,
                seed + 99,
                Some((0.05 * RATE) as usize),
            );
            planted.push((times.len(), gaps[0], *gaps.last().unwrap()));
        };
        roll(
            &mut x,
            1.6,
            (0..7)
                .map(|k| 0.040 * (15.0f64 / 40.0).powf(k as f64 / 6.0))
                .collect(),
            1,
        );
        roll(
            &mut x,
            3.6,
            (0..5).map(|k| 0.020 + 0.025 * k as f64 / 4.0).collect(),
            50,
        );

        let found = onsets(&x, RATE, &OnsetSettings::default());
        let times: Vec<f64> = found.iter().map(|o| o.time).collect();
        let prints: Vec<Fingerprint> = (0..times.len())
            .map(|i| {
                let next = times.get(i + 1).map_or(0.02, |n| n - times[i]);
                fingerprint(&x, RATE, times[i], next)
            })
            .collect();
        let found_rolls = rolls(&times, &prints, sixteenth);
        assert_eq!(found_rolls.len(), 2, "{found_rolls:?}");
        for (r, (count, first, last)) in found_rolls.iter().zip(&planted) {
            let gaps: Vec<f64> = r
                .hits
                .windows(2)
                .map(|w| times[w[1]] - times[w[0]])
                .collect();
            let fit = fit_curve(&gaps);
            println!(
                "{} hits, {:?}, {:.1} → {:.1} ms",
                r.hits.len(),
                fit.curve,
                fit.first * 1e3,
                fit.last * 1e3
            );
            assert_eq!(r.hits.len(), *count);
            assert!((fit.first - first).abs() < 0.001 && (fit.last - last).abs() < 0.001);
        }
        let curves: Vec<Curve> = found_rolls
            .iter()
            .map(|r| {
                fit_curve(
                    &r.hits
                        .windows(2)
                        .map(|w| times[w[1]] - times[w[0]])
                        .collect::<Vec<_>>(),
                )
                .curve
            })
            .collect();
        assert_eq!(curves, [Curve::Geometric, Curve::Linear]);
    }

    #[test]
    fn grid_residuals_recover_planted_jitter_and_swing() {
        // 32 bars at 160 BPM, a hit on every sixteenth; even ones jittered with a
        // known spread (σ = 2 ms, a fixed sequence), odd ones swung to 60 %.
        let sixteenth = 60.0 / 160.0 / 4.0;
        let mut state = 12345u32;
        let mut gauss = || {
            let mut s = 0.0;
            for _ in 0..12 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                s += (state >> 8) as f64 / (1u32 << 24) as f64;
            }
            s - 6.0
        };
        let mut times = Vec::new();
        let mut truth_even = Vec::new();
        for k in 0..32 * 16 {
            let grid = 0.5 + k as f64 * sixteenth;
            if k % 2 == 0 {
                let j = 0.002 * gauss();
                truth_even.push(j);
                times.push(grid + j);
            } else {
                times.push(grid + 0.1 * 2.0 * sixteenth);
            }
        }
        // The tracker's downbeats are off by a few ms, as real ones are.
        let downbeats: Vec<f64> = (0..=32)
            .map(|b| 0.5 + b as f64 * 16.0 * sixteenth + 0.004)
            .collect();
        let placed = grid_residuals(&times, &downbeats);
        let even: Vec<f64> = placed
            .iter()
            .filter(|q| q.sixteenth % 2 == 0)
            .map(|q| q.residual)
            .collect();
        let sd = |v: &[f64]| {
            let m = v.iter().sum::<f64>() / v.len() as f64;
            (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
        };
        let swung = swing(&placed, sixteenth).unwrap();
        println!(
            "spread {:.3} ms (planted {:.3}), swing {:.4}",
            sd(&even) * 1e3,
            sd(&truth_even) * 1e3,
            swung
        );
        assert!(even.len() == 32 * 8);
        // The fit takes one offset and one slope per 4 bars out of 32 points, so
        // the residual spread reads a little under the planted one: within 10 %.
        assert!((sd(&even) / sd(&truth_even) - 1.0).abs() < 0.10);
        assert!((swung - 0.6).abs() < 0.005);
    }

    #[test]
    fn bar_distance_counts_changed_hits() {
        let times: Vec<f64> = (0..16).map(|k| k as f64 * 0.125).collect();
        let classes = vec![0; 16];
        let a = bar_pattern(&times, &classes, 0.0, 2.0);
        assert_eq!(bar_distance(&a, &a), 0.0);
        let mut moved = times.clone();
        moved[5] += 0.0625; // one hit a 32nd later
        let b = bar_pattern(&moved, &classes, 0.0, 2.0);
        // 15 shared out of 17 different (slot, class) pairs.
        assert!((bar_distance(&a, &b) - 2.0 / 17.0).abs() < 1e-12);
        let other = bar_pattern(&times, &[1; 16], 0.0, 2.0);
        assert_eq!(bar_distance(&a, &other), 1.0);
    }
}
