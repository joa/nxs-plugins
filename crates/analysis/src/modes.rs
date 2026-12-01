//! Modes: the frequency and decay (T60) of each damped sinusoid in a ringing sound.
//!
//! A struck resonator rings as a sum of decaying sinusoids, `Σ cₖ·pₖⁿ` with complex
//! poles `pₖ = e^{(−σₖ + iωₖ)/rate}`. Each pole gives a mode's frequency (its angle)
//! and decay (its radius): T60 = 3·ln 10 / σ.
//!
//! An FFT can't separate the modes we need to check: a bell's or a glass's modes
//! come in doublets a few hertz apart, which would take seconds of a tone that has
//! decayed long before. So we fit the poles directly, one band at a time:
//!
//! ```text
//!  x ──× e^{−iω_c n} ──▶ low-pass (4 boxcars) ──▶ keep every D-th ──▶ linear prediction
//!      move the band       keep only the band      a few samples per     of order M: the M
//!      to 0 Hz                                     beat period            poles of the band
//! ```
//!
//! Every step keeps the poles: moving the band rotates them by −ω_c, a linear filter
//! (after its own short transient) leaves a sum of the same exponentials, and keeping
//! every D-th sample raises each to the D-th power. Linear prediction then finds the
//! polynomial whose roots they are (Prony's method, least squares), and we undo the
//! power and the rotation. Six more poles than the band holds are fitted, and the
//! strongest inside the band kept, so a loud neighbour leaking in takes its own.
//!
//! Validated in the tests below on known damped sinusoids: one alone, a doublet 4 Hz
//! apart, a 20 s decay, and with noise.

use std::f64::consts::{LN_10, TAU};

/// Poles fitted beyond those a band is said to hold.
const EXTRA_POLES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
    pub hz: f64,
    /// Seconds to fall 60 dB.
    pub t60: f64,
    /// Magnitude of the mode at the start of the fitted window (after the low-pass),
    /// for ranking; not calibrated.
    pub level: f64,
}

/// Where to look: a band `center_hz ± half_width_hz` holding `count` modes.
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub center_hz: f64,
    pub half_width_hz: f64,
    pub count: usize,
}

/// Fits the modes in each band of `samples`, starting `skip` seconds in (past the
/// strike) and using at most `length` seconds. Modes are returned per band, lowest
/// first; a band that can't be fitted returns an empty list.
pub fn fit_modes(
    samples: &[f32],
    rate: f64,
    bands: &[Band],
    skip: f64,
    length: f64,
) -> Vec<Vec<Mode>> {
    bands
        .iter()
        .map(|band| fit_band(samples, rate, *band, skip, length))
        .collect()
}

fn fit_band(samples: &[f32], rate: f64, band: Band, skip: f64, length: f64) -> Vec<Mode> {
    let m = band.count;
    if m == 0 {
        return Vec::new();
    }
    // Decimate so that the band's edges sit at a quarter of the new rate: every mode
    // in it is well inside the passband, and the boxcars' zeros fall on the
    // neighbours' images. But keep at least 8 samples per pole (plus the boxcars'
    // transient): a short window decimates less.
    let start = (skip * rate) as usize;
    let end = ((skip + length) * rate).min(samples.len() as f64) as usize;
    let enough = (end.saturating_sub(start) / (8 * (m + EXTRA_POLES) + 8)).max(1);
    let d = ((rate / (8.0 * band.half_width_hz)).floor() as usize).clamp(1, enough);
    if end <= start + 4 * d {
        return Vec::new();
    }
    // Move the band to 0 Hz.
    let wc = TAU * band.center_hz / rate;
    let mut z: Vec<(f64, f64)> = samples[start..end]
        .iter()
        .enumerate()
        .map(|(n, &x)| {
            let ph = -wc * (n + start) as f64;
            (x as f64 * ph.cos(), x as f64 * ph.sin())
        })
        .collect();
    // Four running means of length d (a 4th-order CIC: sidelobes below −50 dB).
    for _ in 0..4 {
        z = boxcar(&z, d);
    }
    // Skip the boxcars' own transient (4·d samples), then keep every d-th sample.
    let y: Vec<(f64, f64)> = z.iter().skip(4 * d).step_by(d).copied().collect();
    // A few more poles than the band holds: a strong neighbour leaking in through
    // the low-pass then gets poles of its own instead of pulling ours.
    let order = m + EXTRA_POLES;
    if y.len() < 4 * order + 4 {
        return Vec::new();
    }
    let Some(roots) = prony(&y, order) else {
        return Vec::new();
    };
    let amplitudes = amplitudes(&y, &roots);
    let decimated_rate = rate / d as f64;
    let mut modes: Vec<Mode> = roots
        .iter()
        .map(|&(re, im)| {
            let radius = (re * re + im * im).sqrt();
            let angle = im.atan2(re);
            let sigma = -radius.ln() * decimated_rate; // nepers per second
            Mode {
                hz: band.center_hz + angle * decimated_rate / TAU,
                t60: if sigma > 0.0 {
                    3.0 * LN_10 / sigma
                } else {
                    f64::INFINITY
                },
                level: 0.0,
            }
        })
        .collect();
    for (mode, c) in modes.iter_mut().zip(&amplitudes) {
        mode.level = abs(*c);
    }
    // Keep the m strongest poles inside the band.
    modes.retain(|mode| {
        mode.level.is_finite() && (mode.hz - band.center_hz).abs() <= band.half_width_hz
    });
    modes.sort_by(|a, b| b.level.total_cmp(&a.level));
    modes.truncate(m);
    modes.sort_by(|a, b| a.hz.total_cmp(&b.hz));
    modes
}

/// Least-squares amplitudes of the poles `z` in `y`: y[n] ≈ Σ cₖ·zₖⁿ.
fn amplitudes(y: &[(f64, f64)], z: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let m = z.len();
    // Normal equations (Vᴴ V) c = Vᴴ y, V[n][k] = zₖⁿ.
    let mut g = vec![vec![(0.0, 0.0); m + 1]; m];
    let mut powers = vec![(1.0, 0.0); m];
    for &yn in y {
        for i in 0..m {
            let vi = conj(powers[i]);
            for j in 0..m {
                g[i][j] = add(g[i][j], mul(vi, powers[j]));
            }
            g[i][m] = add(g[i][m], mul(vi, yn));
        }
        for (p, &zk) in powers.iter_mut().zip(z) {
            *p = mul(*p, zk);
        }
    }
    solve(g).unwrap_or_else(|| vec![(0.0, 0.0); m])
}

fn boxcar(x: &[(f64, f64)], d: usize) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(x.len());
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &(a, b)) in x.iter().enumerate() {
        re += a;
        im += b;
        if i >= d {
            re -= x[i - d].0;
            im -= x[i - d].1;
        }
        out.push((re / d as f64, im / d as f64));
    }
    out
}

/// The `m` poles of `y`: least-squares forward linear prediction of order `m`,
/// `y[n] = −Σ aⱼ·y[n−j]`, then the roots of `1 + Σ aⱼ·z^{−j}`.
fn prony(y: &[(f64, f64)], m: usize) -> Option<Vec<(f64, f64)>> {
    // Normal equations (Aᴴ A) a = −Aᴴ b, with rows [y[n−1] … y[n−m]] and b = y[n].
    let mut g = vec![vec![(0.0, 0.0); m + 1]; m];
    for n in m..y.len() {
        for i in 0..m {
            let ai = conj(y[n - 1 - i]);
            for j in 0..m {
                g[i][j] = add(g[i][j], mul(ai, y[n - 1 - j]));
            }
            g[i][m] = sub(g[i][m], mul(ai, y[n]));
        }
    }
    // A clean signal with fewer components than poles makes these equations
    // singular; a load of 1e-10 of the trace keeps the spare poles finite (and
    // weak) without moving the real ones measurably.
    let trace: f64 = (0..m).map(|i| g[i][i].0).sum();
    for (i, row) in g.iter_mut().enumerate() {
        row[i].0 += 1e-10 * trace / m as f64;
    }
    let a = solve(g)?;
    // z^m + a₁ z^{m−1} + … + a_m
    let mut poly = vec![(1.0, 0.0)];
    poly.extend(a);
    Some(roots(&poly))
}

/// Gaussian elimination with partial pivoting on an augmented m × (m+1) matrix.
fn solve(mut g: Vec<Vec<(f64, f64)>>) -> Option<Vec<(f64, f64)>> {
    let m = g.len();
    for col in 0..m {
        let pivot = (col..m).max_by(|&a, &b| abs(g[a][col]).total_cmp(&abs(g[b][col])))?;
        if abs(g[pivot][col]) < 1e-300 {
            return None;
        }
        g.swap(col, pivot);
        for row in col + 1..m {
            let f = div(g[row][col], g[col][col]);
            for k in col..=m {
                g[row][k] = sub(g[row][k], mul(f, g[col][k]));
            }
        }
    }
    let mut x = vec![(0.0, 0.0); m];
    for row in (0..m).rev() {
        let mut s = g[row][m];
        for k in row + 1..m {
            s = sub(s, mul(g[row][k], x[k]));
        }
        x[row] = div(s, g[row][row]);
    }
    Some(x)
}

/// Roots of a monic complex polynomial (coefficients highest power first), by
/// Durand–Kerner iteration.
fn roots(poly: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let m = poly.len() - 1;
    let eval = |z: (f64, f64)| poly.iter().fold((0.0, 0.0), |acc, &c| add(mul(acc, z), c));
    let mut z: Vec<(f64, f64)> = (0..m)
        .map(|k| {
            let a = 0.4 + TAU * k as f64 / m as f64;
            (0.9 * a.cos(), 0.9 * a.sin())
        })
        .collect();
    for _ in 0..500 {
        let mut moved = 0.0f64;
        for i in 0..m {
            let mut den = (1.0, 0.0);
            for j in 0..m {
                if i != j {
                    den = mul(den, sub(z[i], z[j]));
                }
            }
            let step = div(eval(z[i]), den);
            z[i] = sub(z[i], step);
            moved = moved.max(abs(step));
        }
        if moved < 1e-15 {
            break;
        }
    }
    z
}

fn add(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 + b.0, a.1 + b.1)
}
fn sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 - b.0, a.1 - b.1)
}
fn mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}
fn div(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let d = b.0 * b.0 + b.1 * b.1;
    ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
}
fn conj(a: (f64, f64)) -> (f64, f64) {
    (a.0, -a.1)
}
fn abs(a: (f64, f64)) -> f64 {
    a.0.hypot(a.1)
}

/// Distance in cents (positive if `measured` is higher).
pub fn cents(measured: f64, reference: f64) -> f64 {
    1200.0 * (measured / reference).log2()
}

/// A sum of damped sinusoids, `(hz, t60, amplitude, phase)`, for tests.
pub fn damped_sines(partials: &[(f64, f64, f64, f64)], rate: f64, seconds: f64) -> Vec<f32> {
    let n = (rate * seconds) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 / rate;
            partials
                .iter()
                .map(|&(hz, t60, a, ph)| {
                    a * (-3.0 * LN_10 * t / t60).exp() * (TAU * hz * t + ph).sin()
                })
                .sum::<f64>() as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise_signal;

    const RATE: f64 = 48000.0;

    fn one(samples: &[f32], center: f64, half: f64, count: usize) -> Vec<Mode> {
        fit_modes(
            samples,
            RATE,
            &[Band {
                center_hz: center,
                half_width_hz: half,
                count,
            }],
            0.05,
            3.0,
        )
        .remove(0)
    }

    #[test]
    fn one_mode_alone() {
        let x = damped_sines(&[(440.0, 1.2, 0.5, 0.3)], RATE, 3.0);
        let m = one(&x, 445.0, 30.0, 1);
        assert!(cents(m[0].hz, 440.0).abs() < 0.01, "{m:?}");
        assert!((m[0].t60 / 1.2 - 1.0).abs() < 0.002, "{m:?}");
    }

    #[test]
    fn a_doublet_four_hertz_apart_with_neighbours() {
        // The wineglass's first doublet (674.2 / 678.3 Hz), with its next mode and a
        // loud low partial nearby that must not leak in.
        let x = damped_sines(
            &[
                (674.2, 3.8, 0.4, 0.0),
                (678.3, 5.8, 0.3, 1.0),
                (1756.0, 2.5, 0.3, 2.0),
                (220.0, 2.0, 0.8, 0.5),
            ],
            RATE,
            4.0,
        );
        let m = one(&x, 676.0, 20.0, 2);
        assert_eq!(m.len(), 2);
        assert!(cents(m[0].hz, 674.2).abs() < 0.05, "{m:?}");
        assert!(cents(m[1].hz, 678.3).abs() < 0.05, "{m:?}");
        assert!((m[0].t60 / 3.8 - 1.0).abs() < 0.01, "{m:?}");
        assert!((m[1].t60 / 5.8 - 1.0).abs() < 0.01, "{m:?}");
    }

    #[test]
    fn a_twenty_second_decay_in_three_seconds() {
        let x = damped_sines(&[(110.0, 20.0, 0.5, 0.0)], RATE, 3.0);
        let m = one(&x, 110.0, 15.0, 1);
        assert!((m[0].t60 / 20.0 - 1.0).abs() < 0.005, "{m:?}");
    }

    #[test]
    fn a_fast_mode_between_slow_loud_neighbours() {
        // A piano string's first six modes on A2 at Decay 1 s (Ege & Chaigne's
        // relative decays): the third dies in 0.07 s between neighbours that ring.
        let partials = [
            (110.0, 1.0, 0.4, 0.0),
            (220.1, 0.312, 0.4, 0.0),
            (330.4, 0.0689, 0.4, 0.0),
            (440.9, 0.384, 0.4, 0.0),
            (551.9, 0.218, 0.4, 0.0),
            (663.5, 0.0821, 0.4, 0.0),
        ];
        let x = damped_sines(&partials, RATE, 1.0);
        let band = Band {
            center_hz: 330.4,
            half_width_hz: 64.0,
            count: 1,
        };
        let m = fit_modes(&x, RATE, &[band], 0.01, 0.3).remove(0);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(cents(m[0].hz, 330.4).abs() < 0.1, "{m:?}");
        assert!((m[0].t60 / 0.0689 - 1.0).abs() < 0.01, "{m:?}");
    }

    #[test]
    fn with_noise_sixty_decibels_down() {
        let mut x = damped_sines(&[(1000.0, 0.8, 0.5, 0.0)], RATE, 2.0);
        for (s, n) in x.iter_mut().zip(noise_signal(7, 96000)) {
            *s += 0.001 * n;
        }
        let m = fit_modes(
            &x,
            RATE,
            &[Band {
                center_hz: 1000.0,
                half_width_hz: 25.0,
                count: 1,
            }],
            0.02,
            0.8,
        )
        .remove(0);
        assert!(cents(m[0].hz, 1000.0).abs() < 0.1, "{m:?}");
        assert!((m[0].t60 / 0.8 - 1.0).abs() < 0.03, "{m:?}");
    }
}
