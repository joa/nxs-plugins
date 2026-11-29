//! Linear prediction: Burg's method and the roots of the predictor polynomial.
//!
//! LPC models a short stretch of voice as an all-pole filter driven by a flat source.
//! The poles are the resonances of the vocal tract, so their angles are the formant
//! frequencies and their distances from the unit circle the bandwidths.

/// A complex number, just enough for polynomial roots.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
}

/// Burg's method. Returns `a[1..=order]` with `x[n] ≈ Σ a[k]·x[n−k]`.
///
/// Burg estimates each reflection coefficient from forward and backward prediction
/// errors together, which keeps the filter stable and works well on short frames.
pub fn burg(x: &[f64], order: usize) -> Vec<f64> {
    let n = x.len();
    let mut a = vec![0.0; order + 1];
    if n <= order {
        return a[1..].to_vec();
    }
    let mut forward: Vec<f64> = x.to_vec();
    let mut backward: Vec<f64> = x.to_vec();
    let mut previous = vec![0.0; order + 1];

    for m in 1..=order {
        // Errors of the order-(m−1) predictor, aligned so f[i] pairs with b[i−1].
        let (mut num, mut den) = (0.0, 0.0);
        for i in m..n {
            num += forward[i] * backward[i - 1];
            den += forward[i] * forward[i] + backward[i - 1] * backward[i - 1];
        }
        let k = if den > 0.0 { 2.0 * num / den } else { 0.0 };

        previous[..m].copy_from_slice(&a[..m]);
        a[m] = k;
        for j in 1..m {
            a[j] = previous[j] - k * previous[m - j];
        }
        for i in (m..n).rev() {
            let f = forward[i];
            forward[i] = f - k * backward[i - 1];
            backward[i] = backward[i - 1] - k * f;
        }
    }
    a[1..].to_vec()
}

/// Roots of `z^p − a[0]·z^(p−1) − … − a[p−1]`, the denominator of the LPC filter.
///
/// Durand–Kerner iteration: refine all roots at once until they stop moving. For the
/// orders LPC uses (≤ 20) it converges quickly and needs no eigenvalue machinery.
pub fn predictor_roots(a: &[f64]) -> Vec<Complex> {
    let p = a.len();
    if p == 0 {
        return Vec::new();
    }
    // Monic coefficients, highest power first: [1, −a0, −a1, …].
    let coefficients: Vec<f64> = std::iter::once(1.0).chain(a.iter().map(|c| -c)).collect();
    let eval = |z: Complex| {
        coefficients.iter().fold(Complex::new(0.0, 0.0), |acc, &c| {
            acc.mul(z).add(Complex::new(c, 0.0))
        })
    };

    // Start on a circle of the right size, at angles that aren't symmetric.
    let radius = 1.0 + a.iter().fold(0.0_f64, |m, c| m.max(c.abs())).min(1.0);
    let mut roots: Vec<Complex> = (0..p)
        .map(|k| {
            let angle = 0.4 + std::f64::consts::TAU * k as f64 / p as f64;
            Complex::new(radius * 0.9 * angle.cos(), radius * 0.9 * angle.sin())
        })
        .collect();

    for _ in 0..1000 {
        let mut moved = 0.0_f64;
        for i in 0..p {
            let mut den = Complex::new(1.0, 0.0);
            for j in 0..p {
                if i != j {
                    den = den.mul(roots[i].sub(roots[j]));
                }
            }
            let step = eval(roots[i]).div(den);
            roots[i] = roots[i].sub(step);
            moved = moved.max(step.abs());
        }
        if moved < 1e-12 {
            break;
        }
    }
    roots
}

/// Discrete all-pole modelling (El-Jaroudi & Makhoul 1991, IEEE Trans. Signal
/// Processing 39(2)): an all-pole fit to a spectrum known only at a set of frequencies,
/// such as the harmonics of a voiced note.
///
/// Ordinary LPC fits the whole spectrum, including the empty valleys between harmonics,
/// so at a high pitch its poles slide onto the nearest harmonic. DAP minimises the
/// Itakura–Saito distance at the given frequencies only, which removes that bias.
///
/// `points` are (ω in radians per sample, power). Returns `a[1..=order]` in the same
/// convention as [`burg`].
pub fn discrete_all_pole(points: &[(f64, f64)], order: usize) -> Vec<f64> {
    let m = points.len() as f64;
    // Autocorrelation of the discrete spectrum: R(i) = mean P·cos(iω).
    let r: Vec<f64> = (0..=order)
        .map(|i| {
            points
                .iter()
                .map(|&(w, p)| p * (w * i as f64).cos())
                .sum::<f64>()
                / m
        })
        .collect();

    // c = [1, c1..cp] with A(ω) = Σ c_k e^{−jωk}. Start from ordinary LPC on R.
    let mut c = levinson(&r, order);
    for _ in 0..500 {
        let response: Vec<(f64, f64)> = points
            .iter()
            .map(|&(w, _)| {
                let (mut re, mut im) = (0.0, 0.0);
                for (k, ck) in c.iter().enumerate() {
                    re += ck * (w * k as f64).cos();
                    im -= ck * (w * k as f64).sin();
                }
                (re, im)
            })
            .collect();
        let gain = points
            .iter()
            .zip(&response)
            .map(|(&(_, p), &(re, im))| p * (re * re + im * im))
            .sum::<f64>()
            / m;
        // h(i) = mean Re{ e^{jωi} / conj A(ω) }
        let h = |i: usize| {
            points
                .iter()
                .zip(&response)
                .map(|(&(w, _), &(re, im))| {
                    let (cos, sin) = ((w * i as f64).cos(), (w * i as f64).sin());
                    (cos * re - sin * im) / (re * re + im * im)
                })
                .sum::<f64>()
                / m
        };
        // Σ_{k≥1} c_k R(i−k) = g²·h(i) − R(i),  i = 1..p
        let matrix: Vec<Vec<f64>> = (1..=order)
            .map(|i| (1..=order).map(|k| r[i.abs_diff(k)]).collect())
            .collect();
        let rhs: Vec<f64> = (1..=order).map(|i| gain * h(i) - r[i]).collect();
        let Some(solution) = solve(matrix, rhs) else {
            break;
        };

        let mut moved = 0.0_f64;
        for (k, s) in solution.iter().enumerate() {
            let next = c[k + 1] + 0.5 * (s - c[k + 1]); // damped, for steady convergence
            moved = moved.max((next - c[k + 1]).abs());
            c[k + 1] = next;
        }
        if moved < 1e-10 {
            break;
        }
    }
    c[1..].iter().map(|x| -x).collect()
}

/// Levinson–Durbin: the predictor polynomial c (c[0] = 1) for autocorrelation `r`.
fn levinson(r: &[f64], order: usize) -> Vec<f64> {
    let mut c = vec![0.0; order + 1];
    c[0] = 1.0;
    let mut error = r[0].max(1e-30);
    for m in 1..=order {
        let acc: f64 = (0..m).map(|j| c[j] * r[m - j]).sum();
        let k = -acc / error;
        let previous = c.clone();
        for j in 1..m {
            c[j] = previous[j] + k * previous[m - j];
        }
        c[m] = k;
        error *= 1.0 - k * k;
        if error <= 0.0 {
            break;
        }
    }
    c
}

/// Gaussian elimination with partial pivoting. `None` if the system is singular.
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let pivot = (col..n).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs()))?;
        if a[pivot][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            for k in col..n {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0; n];
    for row in (0..n).rev() {
        let s: f64 = (row + 1..n).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - s) / a[row][row];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burg_recovers_a_two_pole_resonator() {
        // x[n] = 1.6 x[n−1] − 0.81 x[n−2] + noise: poles at 0.9·e^{±iθ}.
        let mut seed = 1_u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f64 / (1 << 24) as f64 - 0.5
        };
        let mut x = vec![0.0; 4000];
        for n in 2..x.len() {
            x[n] = 1.6 * x[n - 1] - 0.81 * x[n - 2] + noise();
        }
        let a = burg(&x, 2);
        assert!(
            (a[0] - 1.6).abs() < 0.02 && (a[1] + 0.81).abs() < 0.02,
            "{a:?}"
        );
        let roots = predictor_roots(&a);
        for r in roots {
            assert!((r.abs() - 0.9).abs() < 0.01, "{r:?}");
        }
    }

    #[test]
    fn roots_of_a_known_polynomial() {
        // (z − 0.5)(z + 0.25) = z² − 0.25 z − 0.125  →  a = [0.25, 0.125]
        let mut roots = predictor_roots(&[0.25, 0.125]);
        roots.sort_by(|a, b| a.re.total_cmp(&b.re));
        assert!((roots[0].re + 0.25).abs() < 1e-9 && (roots[1].re - 0.5).abs() < 1e-9);
    }
}
