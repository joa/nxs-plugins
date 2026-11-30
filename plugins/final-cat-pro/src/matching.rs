//! From "how this mix's spectrum differs from the genre" to four EQ gains.
//!
//! ```text
//!  input ltas ──┐                                    weights
//!               ├─ correction per band ─────────────────┐
//!  genre table ─┘  (median − input, ±6 dB,              ├─ least squares ─ 4 gains
//!                   0 inside the 10–90 band)  4 filters ┘  (Gauss–Newton)
//! ```
//!
//! The target is any [10th, 50th, 90th percentile] table, so the same code matches a
//! genre (the plugin) or a single reference track (the Matchering comparison, where
//! all three rows are the reference).

use nxs_dsp::biquad::{Coefficients, Shape};
use nxs_dsp::spectrum::{BANDS, band_centre};

/// Largest correction per band, dB.
pub const MAX_CORRECTION: f32 = 6.0;
/// Width of the fade from "inside the band" (0) to the full correction, dB. A hard
/// switch would make the correction jump by the band's half-width as the input
/// drifts across the 10th or 90th percentile.
pub const EDGE_DB: f32 = 1.0;
/// Largest fitted gain per filter, dB, like the correction itself (offsets come on
/// top).
pub const MAX_GAIN: f32 = 6.0;

/// The four filters the correction is fitted to: low shelf, two bells, high shelf.
/// Their frequencies are fixed so the user's offsets (Sub, Body, Bite, Air) always
/// mean the same thing.
pub const FILTERS: [(Kind, f64, f64); 4] = [
    (Kind::LowShelf, 100.0, std::f64::consts::FRAC_1_SQRT_2),
    (Kind::Bell, 320.0, 0.8),
    (Kind::Bell, 3000.0, 0.8),
    (Kind::HighShelf, 9000.0, std::f64::consts::FRAC_1_SQRT_2),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    LowShelf,
    Bell,
    HighShelf,
}

pub fn shape(filter: usize, db: f32) -> Shape {
    let (kind, hz, q) = FILTERS[filter];
    let db = db as f64;
    match kind {
        Kind::LowShelf => Shape::LowShelf { hz, q, db },
        Kind::Bell => Shape::Bell { hz, q, db },
        Kind::HighShelf => Shape::HighShelf { hz, q, db },
    }
}

/// How much each band counts in the fit. The lowest bands hold few FFT bins and
/// rumble; the 16 and 20 kHz bands are where MP3 encoders in the corpus low-pass,
/// so the tables are least certain there (docs/genre-tables.md).
pub fn fit_weights() -> [f32; BANDS] {
    let mut w = [1.0; BANDS];
    w[0] = 0.3; // 20 Hz
    w[1] = 0.6; // 25 Hz
    w[29] = 0.5; // 16 kHz
    w[30] = 0.0; // 20 kHz
    w
}

/// Correction per band, dB: towards the median, clamped, and faded to 0 while the
/// input sits inside the 10th–90th percentile band.
pub fn correction(input: &[f32; BANDS], table: &[[f32; BANDS]; 3], out: &mut [f32; BANDS]) {
    for b in 0..BANDS {
        let (low, median, high) = (table[0][b], table[1][b], table[2][b]);
        let outside = (low - input[b]).max(input[b] - high).max(0.0);
        let fade = smoothstep((outside / EDGE_DB).min(1.0));
        out[b] = fade * (median - input[b]).clamp(-MAX_CORRECTION, MAX_CORRECTION);
    }
}

fn smoothstep(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// Summed response of the four filters at the band centres, dB.
pub fn response(gains: &[f32; 4], sample_rate: f64, out: &mut [f32; BANDS]) {
    out.fill(0.0);
    for (i, &g) in gains.iter().enumerate() {
        let c = Coefficients::matched(shape(i, g), sample_rate);
        for (b, o) in out.iter_mut().enumerate() {
            *o += c.response_db(band_centre(b), sample_rate) as f32;
        }
    }
}

/// Least-squares gains for the four filters that best reproduce `target` (dB per
/// band), weighted by `weights`. Three Gauss–Newton steps on the real (matched,
/// digital) responses, with a little ridge so a flat target gives zero gains.
pub fn fit(target: &[f32; BANDS], weights: &[f32; BANDS], sample_rate: f64) -> [f32; 4] {
    const STEP: f32 = 0.25;
    const RIDGE: f64 = 0.02;
    let mut gains = [0.0_f32; 4];
    let mut base = [0.0; BANDS];
    let mut probe = [0.0; BANDS];
    let mut jacobian = [[0.0_f64; BANDS]; 4];
    for _ in 0..3 {
        response(&gains, sample_rate, &mut base);
        for (i, column) in jacobian.iter_mut().enumerate() {
            let mut g = gains;
            g[i] += STEP;
            // Only filter i changes, so only its response needs recomputing.
            let before = Coefficients::matched(shape(i, gains[i]), sample_rate);
            let after = Coefficients::matched(shape(i, g[i]), sample_rate);
            for b in 0..BANDS {
                let f = band_centre(b);
                probe[b] =
                    (after.response_db(f, sample_rate) - before.response_db(f, sample_rate)) as f32;
                column[b] = probe[b] as f64 / STEP as f64;
            }
        }
        // Normal equations: (JᵀWJ + λI)·δ = JᵀW·(target − base) − λ·gains.
        let mut m = [[0.0_f64; 4]; 4];
        let mut v = [0.0_f64; 4];
        for i in 0..4 {
            for j in 0..4 {
                m[i][j] = (0..BANDS)
                    .map(|b| weights[b] as f64 * jacobian[i][b] * jacobian[j][b])
                    .sum();
            }
            m[i][i] += RIDGE;
            v[i] = (0..BANDS)
                .map(|b| weights[b] as f64 * jacobian[i][b] * (target[b] - base[b]) as f64)
                .sum::<f64>()
                - RIDGE * gains[i] as f64;
        }
        let delta = solve4(m, v);
        for i in 0..4 {
            gains[i] = (gains[i] + delta[i] as f32).clamp(-MAX_GAIN, MAX_GAIN);
        }
    }
    gains
}

/// Gaussian elimination with partial pivoting for a 4×4 system.
fn solve4(mut m: [[f64; 4]; 4], mut v: [f64; 4]) -> [f64; 4] {
    for col in 0..4 {
        let pivot = (col..4)
            .max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))
            .unwrap_or(col);
        m.swap(col, pivot);
        v.swap(col, pivot);
        let p = m[col][col];
        if p.abs() < 1e-12 {
            return [0.0; 4];
        }
        for row in col + 1..4 {
            let f = m[row][col] / p;
            for k in col..4 {
                m[row][k] -= f * m[col][k];
            }
            v[row] -= f * v[col];
        }
    }
    let mut x = [0.0; 4];
    for row in (0..4).rev() {
        let s: f64 = (row + 1..4).map(|k| m[row][k] * x[k]).sum();
        x[row] = (v[row] - s) / m[row][row];
    }
    x
}

/// Weighted RMS of the difference between two curves, dB.
pub fn distance(a: &[f32; BANDS], b: &[f32; BANDS], weights: &[f32; BANDS]) -> f32 {
    let (mut sum, mut w) = (0.0, 0.0);
    for i in 0..BANDS {
        sum += weights[i] * (a[i] - b[i]).powi(2);
        w += weights[i];
    }
    (sum / w.max(1e-9)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48000.0;

    fn table(median: f32, half_width: f32) -> [[f32; BANDS]; 3] {
        [
            [median - half_width; BANDS],
            [median; BANDS],
            [median + half_width; BANDS],
        ]
    }

    #[test]
    fn inside_the_band_there_is_nothing_to_correct() {
        let mut out = [1.0; BANDS];
        correction(&[-20.5; BANDS], &table(-20.0, 1.0), &mut out);
        assert!(out.iter().all(|&c| c == 0.0));
        let gains = fit(&out, &fit_weights(), RATE);
        assert!(gains.iter().all(|g| g.abs() < 1e-6), "{gains:?}");
    }

    #[test]
    fn outside_the_band_it_corrects_towards_the_median_and_clamps() {
        let mut out = [0.0; BANDS];
        correction(&[-30.0; BANDS], &table(-20.0, 2.0), &mut out);
        assert!(out.iter().all(|&c| c == MAX_CORRECTION));
        correction(&[-23.5; BANDS], &table(-20.0, 2.0), &mut out);
        assert!(
            out.iter().all(|&c| (c - 3.5).abs() < 1e-6),
            "1.5 dB outside: full correction"
        );
    }

    #[test]
    fn the_correction_fades_in_without_a_jump() {
        let t = table(-20.0, 2.0);
        let mut previous = 0.0;
        for i in 0..=400 {
            let input = -22.0 - i as f32 * 0.005; // from the 10th percentile outwards
            let mut out = [0.0; BANDS];
            correction(&[input; BANDS], &t, &mut out);
            assert!(
                (out[10] - previous).abs() < 0.05,
                "jump at {input}: {previous} -> {}",
                out[10]
            );
            previous = out[10];
        }
    }

    #[test]
    fn the_fit_reproduces_curves_the_filters_can_make() {
        let truth = [3.0, -2.0, 1.5, -4.0];
        let mut target = [0.0; BANDS];
        response(&truth, RATE, &mut target);
        let gains = fit(&target, &fit_weights(), RATE);
        for (g, t) in gains.iter().zip(truth) {
            assert!((g - t).abs() < 0.1, "{gains:?} vs {truth:?}");
        }
    }
}
