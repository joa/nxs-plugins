//! Waveshaping curves with first-order antiderivative anti-aliasing (ADAA), in double
//! precision.
//!
//! A curve here is a memoryless transfer function f with f(0) = 0 and f'(0) = 1, so a
//! quiet signal passes unchanged and "drive" is simply a gain in front of it. Each
//! curve also gives its antiderivative F (F(0) = 0), which is what ADAA needs:
//!
//! ```text
//!  y[n] = (F(u[n]) − F(u[n−1])) / (u[n] − u[n−1])      the mean of f over the interval
//! ```
//!
//! (Parker, Zavalishin & Le Bivic, DAFx-16.) It is a half-sample delay and, in the
//! linear region, the two-tap average (u[n] + u[n−1])/2: a cos(ω/2) low-pass that
//! [`Adaa::plain`] reproduces exactly for a curve evaluated without ADAA, so both kinds
//! of stage line up sample for sample.
//!
//! **Why f64.** Driven hard, u reaches hundreds and F(u) ≈ u²/2 tens of thousands,
//! while two neighbouring samples at a high sample rate differ by 10⁻³. In f32 the
//! difference of the two F values keeps only one or two significant digits: a noise
//! floor that sounds like fizz. f64 keeps it below −120 dB. (Wasm runs f64 arithmetic
//! at the same speed as f32.)
//!
//! Curves without a closed-form F (the diode and the triode, which are defined by an
//! implicit circuit equation) are tabulated once with their exact integral and read
//! back by cubic Hermite interpolation, which uses f as the slope of F; see [`Table`].

/// A transfer curve with its antiderivative.
pub trait Curve {
    /// f(u). f(0) = 0, f'(0) = 1.
    fn value(&self, u: f64) -> f64;
    /// F(u) = ∫₀ᵘ f.
    fn integral(&self, u: f64) -> f64;
}

/// Below this step the ADAA quotient is 0/0-ish; the curve at the midpoint is its
/// limit, with an error of order step²·f'' (far below −120 dB here).
const ADAA_EPSILON: f64 = 1e-5;

/// The state of one first-order ADAA stage: the previous input and its F.
#[derive(Clone, Copy, Debug, Default)]
pub struct Adaa {
    previous: f64,
    previous_integral: f64,
}

impl Adaa {
    /// The mean of `curve` between the previous input and `u`.
    #[inline]
    pub fn tick<C: Curve>(&mut self, curve: &C, u: f64) -> f64 {
        let integral = curve.integral(u);
        let du = u - self.previous;
        let y = if du.abs() > ADAA_EPSILON {
            (integral - self.previous_integral) / du
        } else {
            curve.value(0.5 * (u + self.previous))
        };
        self.previous = u;
        self.previous_integral = integral;
        y
    }

    /// The curve at the midpoint of the interval, without ADAA: the same half-sample
    /// delay and the same linear response as [`Adaa::tick`], for stages that run
    /// oversampled instead.
    #[inline]
    pub fn plain<C: Curve>(&mut self, curve: &C, u: f64) -> f64 {
        let y = curve.value(0.5 * (u + self.previous));
        self.previous = u;
        y
    }

    /// Starts from `u` as if it had been the last input (when a stage is switched in,
    /// so its first output doesn't average against a stale sample).
    pub fn seed<C: Curve>(&mut self, curve: &C, u: f64) {
        self.previous = u;
        self.previous_integral = curve.integral(u);
    }
}

/// Taps either side of the emphasis filter's centre.
pub const EMPHASIS_HALF: usize = 5;
/// Its delay plus ADAA's half sample: a whole number of samples.
pub const EMPHASIS_DELAY: usize = EMPHASIS_HALF;

/// A pre-emphasis that cancels ADAA's two-tap average up to `top` Hz: a symmetric
/// 10-tap FIR (`h[4] .. h[0], h[0] .. h[4]`) at `sample_rate` whose response times
/// cos(ω/2) is flat (least squares over 400 points).
///
/// An even-length symmetric FIR delays by a half-integer, 4.5 samples; with ADAA's
/// half sample that makes exactly 5 ([`EMPHASIS_DELAY`]). So a stage of "emphasis then
/// curve" is, in its linear region, a pure 5-sample delay to within a few hundredths
/// of a dB, and crossfading it against a plain delay can't comb-filter. (Six taps,
/// a 3-sample stage, left 0.08 dB at 19.8 kHz when the host runs at 44.1 kHz.)
pub fn emphasis(sample_rate: f64, top: f64) -> [f64; EMPHASIS_HALF] {
    const N: usize = EMPHASIS_HALF;
    // Response: 2·Σ h[j]·cos((j + ½)·ω) ≈ 1/cos(ω/2).
    let mut m = [[0.0_f64; N + 1]; N];
    for i in 0..400 {
        let w = 2.0 * core::f64::consts::PI * (top * i as f64 / 399.0) / sample_rate;
        let basis: [f64; N] = core::array::from_fn(|j| 2.0 * ((j as f64 + 0.5) * w).cos());
        let target = 1.0 / (w / 2.0).cos();
        for r in 0..N {
            for c in 0..N {
                m[r][c] += basis[r] * basis[c];
            }
            m[r][N] += basis[r] * target;
        }
    }
    // Gaussian elimination with partial pivoting on the augmented normal equations.
    for col in 0..N {
        let pivot = (col..N)
            .max_by(|&a, &b| m[a][col].abs().total_cmp(&m[b][col].abs()))
            .unwrap_or(col);
        m.swap(col, pivot);
        for r in col + 1..N {
            let factor = m[r][col] / m[col][col];
            for c in col..=N {
                m[r][c] -= factor * m[col][c];
            }
        }
    }
    let mut h = [0.0; N];
    for r in (0..N).rev() {
        let rest: f64 = (r + 1..N).map(|c| m[r][c] * h[c]).sum();
        h[r] = (m[r][N] - rest) / m[r][r];
    }
    h
}

const EMPHASIS_LEN: usize = 2 * EMPHASIS_HALF;

/// The emphasis filter's state: the last ten inputs, written twice so that any ten in
/// a row are contiguous (no shifting, no wrap-around in the loop).
#[derive(Clone, Copy, Debug, Default)]
pub struct Emphasis {
    history: [f64; 2 * EMPHASIS_LEN],
    pos: usize,
}

impl Emphasis {
    #[inline]
    pub fn tick(&mut self, h: &[f64; EMPHASIS_HALF], x: f64) -> f64 {
        self.history[self.pos] = x;
        self.history[self.pos + EMPHASIS_LEN] = x;
        self.pos = if self.pos + 1 == EMPHASIS_LEN {
            0
        } else {
            self.pos + 1
        };
        // Oldest first: w[0] is nine samples back, w[9] the newest.
        let w = &self.history[self.pos..self.pos + EMPHASIS_LEN];
        let mut y = 0.0;
        for (j, &tap) in h.iter().enumerate() {
            y += tap * (w[EMPHASIS_HALF + j] + w[EMPHASIS_HALF - 1 - j]);
        }
        y
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The identity, f(u) = u: the linear reference every stage is compared with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Linear;

impl Curve for Linear {
    fn value(&self, u: f64) -> f64 {
        u
    }
    fn integral(&self, u: f64) -> f64 {
        0.5 * u * u
    }
}

/// A sine wavefolder with a bias: f(u) = (sin(u + b) − sin b) / cos b.
///
/// ```text
///   f │    ╭╮      ╭╮
///     │   ╱  ╲    ╱  ╲     past ±π/2 the wave folds back instead of flattening,
///     │──╱────╲──╱────     so more drive moves energy *up* the harmonic series
///     │ ╱      ╲╱          and the comb gets holes (Bessel functions of the drive)
/// ```
///
/// The sine is the smooth idealisation of a folder: no corners, so its harmonics end
/// (Carson's rule: about drive + 1 of them) instead of trailing off at 1/k². The bias b
/// makes it asymmetric, which adds even harmonics and DC.
#[derive(Clone, Copy, Debug)]
pub struct Fold {
    bias: f64,
    sin_b: f64,
    cos_b: f64,
}

impl Fold {
    pub fn new(bias: f64) -> Self {
        Self {
            bias,
            sin_b: bias.sin(),
            cos_b: bias.cos(),
        }
    }
}

impl Curve for Fold {
    #[inline]
    fn value(&self, u: f64) -> f64 {
        ((u + self.bias).sin() - self.sin_b) / self.cos_b
    }
    #[inline]
    fn integral(&self, u: f64) -> f64 {
        (self.cos_b - (u + self.bias).cos()) / self.cos_b - u * self.sin_b / self.cos_b
    }
}

/// An op-amp running into its supply rails: linear, then flat at `high` and −`low`,
/// with a quadratic knee of half-width `knee` on each side so the slope is continuous.
///
/// Kept for the fingerprint study (docs/cat-a-pult.md): it measured too close to the
/// diode to be a type of its own.
#[derive(Clone, Copy, Debug)]
pub struct Rail {
    pub high: f64,
    pub low: f64,
    pub knee: f64,
}

impl Rail {
    /// One side: the positive half for a rail at `r` (> knee).
    fn side(u: f64, r: f64, w: f64) -> (f64, f64) {
        // Linear to r − w, a parabola from r − w to r + w that meets the rail with
        // slope 0, flat beyond.
        let a = r - w;
        if u <= a {
            (u, 0.5 * u * u)
        } else if u < r + w {
            let d = u - a;
            let y = u - d * d / (4.0 * w);
            let integral = 0.5 * a * a + a * d + d * d / 2.0 - d * d * d / (12.0 * w);
            (y, integral)
        } else {
            let at = 0.5 * a * a + a * 2.0 * w + 2.0 * w * w - 8.0 * w * w / 12.0;
            (r, at + r * (u - r - w))
        }
    }
}

impl Curve for Rail {
    fn value(&self, u: f64) -> f64 {
        if u >= 0.0 {
            Self::side(u, self.high, self.knee).0
        } else {
            -Self::side(-u, self.low, self.knee).0
        }
    }
    fn integral(&self, u: f64) -> f64 {
        if u >= 0.0 {
            Self::side(u, self.high, self.knee).1
        } else {
            Self::side(-u, self.low, self.knee).1
        }
    }
}

/// A curve tabulated with its exact integral, read back by cubic Hermite
/// interpolation of F with f as its slope (error of order h⁴·f‴/384).
///
/// Two grids: a fine one around zero, where the knee is, and a coarse one out to
/// `outer`, where every curve here is nearly straight (the diode's slow logarithm, the
/// triode's flat rails). Beyond `outer` the curve continues as a straight line with
/// its slope there. Building a table evaluates f about 16 000 times, so it belongs in
/// `new`.
#[derive(Clone, Debug)]
pub struct Table {
    fine: Grid,
    coarse: Grid,
}

#[derive(Clone, Debug)]
struct Grid {
    start: f64,
    step: f64,
    /// [F, f] at start + i·step.
    points: Vec<[f64; 2]>,
}

impl Grid {
    fn new(f: &impl Fn(f64) -> f64, range: f64, step: f64) -> Self {
        let n = (2.0 * range / step).round() as usize;
        let start = -range;
        // F at each point: Gauss–Legendre (5 points) over each cell, summed outwards
        // from zero so that F(0) = 0 exactly.
        let zero = n / 2;
        let mut points = vec![[0.0, 0.0]; n + 1];
        for (i, p) in points.iter_mut().enumerate() {
            p[1] = f(start + i as f64 * step);
        }
        for i in zero..n {
            let a = start + i as f64 * step;
            points[i + 1][0] = points[i][0] + gauss(f, a, a + step);
        }
        for i in (0..zero).rev() {
            let a = start + i as f64 * step;
            points[i][0] = points[i + 1][0] - gauss(f, a, a + step);
        }
        Self {
            start,
            step,
            points,
        }
    }

    /// (F, f) at u, which must lie inside the grid.
    #[inline]
    fn at(&self, u: f64) -> (f64, f64) {
        let x = (u - self.start) / self.step;
        let i = (x as usize).min(self.points.len() - 2);
        let t = x - i as f64;
        let [f0, s0] = self.points[i];
        let [f1, s1] = self.points[i + 1];
        let h = self.step;
        let (t2, t3) = (t * t, t * t * t);
        let integral = (2.0 * t3 - 3.0 * t2 + 1.0) * f0
            + (t3 - 2.0 * t2 + t) * h * s0
            + (-2.0 * t3 + 3.0 * t2) * f1
            + (t3 - t2) * h * s1;
        // The slope of that same cubic, so value() and integral() agree exactly.
        let slope = ((6.0 * t2 - 6.0 * t) * (f0 - f1)) / h
            + (3.0 * t2 - 4.0 * t + 1.0) * s0
            + (3.0 * t2 - 2.0 * t) * s1;
        (integral, slope)
    }

    fn end(&self) -> f64 {
        self.start + (self.points.len() - 1) as f64 * self.step
    }
}

fn gauss(f: &impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
    // 3-point Gauss–Legendre: exact for polynomials up to degree 5, so its error over
    // one cell of these smooth curves is far below the interpolation's.
    const X: f64 = 0.774_596_669_241_483_4;
    let (m, r) = (0.5 * (a + b), 0.5 * (b - a));
    (5.0 * f(m - r * X) + 8.0 * f(m) + 5.0 * f(m + r * X)) / 9.0 * r
}

impl Table {
    /// Tabulates `f` with step `fine_step` on ±`fine` and `coarse_step` on ±`outer`.
    /// `fine` must be a whole number of coarse steps.
    pub fn new(
        f: impl Fn(f64) -> f64,
        fine: f64,
        fine_step: f64,
        outer: f64,
        coarse_step: f64,
    ) -> Self {
        Self {
            fine: Grid::new(&f, fine, fine_step),
            coarse: Grid::new(&f, outer, coarse_step),
        }
    }

    #[inline]
    fn lookup(&self, u: f64) -> (f64, f64) {
        if u.abs() <= self.fine.end() {
            self.fine.at(u)
        } else if u.abs() <= self.coarse.end() {
            self.coarse.at(u)
        } else {
            // A straight line beyond the table.
            let edge = self.coarse.end().copysign(u);
            let (integral, slope) = self.coarse.at(edge);
            (integral + slope * (u - edge), slope)
        }
    }
}

impl Curve for Table {
    #[inline]
    fn value(&self, u: f64) -> f64 {
        self.lookup(u).1
    }
    #[inline]
    fn integral(&self, u: f64) -> f64 {
        self.lookup(u).0
    }
}

/// The diode clipper (two antiparallel diodes to ground after a resistor), solved
/// statically: the current through the resistor equals the diodes' current,
///
/// ```text
///  (x − y)/R = 2·Is·sinh(y/Vt)    ⇒    X = Y + k·sinh(Y),  k = 2·R·Is/Vt,  Y = y/Vt
/// ```
///
/// (Yeh, Abel & Smith, DAFx-07, without the capacitor). Symmetric, so odd harmonics
/// only; past the knee the output still grows, by the logarithm of the input, so a
/// diode never goes fully flat. Normalised so the slope is 1 at zero and halves at
/// u = 1 (where k·cosh Y = 1).
pub fn diode(k: f64) -> impl Fn(f64) -> f64 {
    let knee = (1.0 / k).acosh();
    let scale = knee * (1.0 + k);
    move |u: f64| {
        let x = (u * scale).abs();
        // Newton on the convex g(Y) = Y + k sinh Y − X from a start above the root
        // (both guesses are), so it converges monotonically.
        let mut y = (x / (1.0 + k)).min((x / k).asinh());
        for _ in 0..60 {
            let step = (y + k * y.sinh() - x) / (1.0 + k * y.cosh());
            y -= step;
            if step.abs() < 1e-15 * (1.0 + y) {
                break;
            }
        }
        (y / knee).copysign(u)
    }
}

/// A triode's currents (Dempwolf & Zölzer, DAFx-11): cathode current
///
/// ```text
///  Ik = G·( ln(1 + e^(C·(Vpk/μ + Vgk))) / C )^γ
///  Ig = Gg·( ln(1 + e^(Cg·Vgk)) / Cg )^ξ + Ig0          (grid current)
/// ```
///
/// The softplus ln(1 + eˣ) makes the turn into cutoff smooth, where Child's 3/2-power
/// law alone would have a corner; the grid current is what clamps the positive swing
/// once the grid goes above the cathode.
#[derive(Clone, Copy, Debug)]
pub struct Triode {
    pub g: f64,
    pub c: f64,
    pub mu: f64,
    pub gamma: f64,
    pub gg: f64,
    pub cg: f64,
    pub xi: f64,
    pub ig0: f64,
}

fn softplus_over(c: f64, x: f64) -> f64 {
    let z = c * x;
    // ln(1 + e^z) without overflow.
    (if z > 30.0 { z } else { z.exp().ln_1p() }) / c
}

impl Triode {
    pub fn cathode(&self, vpk: f64, vgk: f64) -> f64 {
        self.g * softplus_over(self.c, vpk / self.mu + vgk).powf(self.gamma)
    }

    pub fn grid(&self, vgk: f64) -> f64 {
        self.gg * softplus_over(self.cg, vgk).powf(self.xi) + self.ig0
    }
}

/// A common-cathode triode stage, the classic preamp gain stage:
///
/// ```text
///        B+
///        │
///        Ra
///        ├──── plate (output, inverted)
///   in ─ Rs ─ grid
///        │
///        cathode ── Rk ∥ bypass capacitor ── ground
/// ```
///
/// The operating point comes from the DC solution with Rk; for the audio swing the
/// bypass capacitor holds the cathode at that voltage. The grid is driven through the
/// source resistance Rs, so once grid current flows the grid can't follow the input
/// up: the positive half is clamped softly, the negative half runs into cutoff. That
/// asymmetry is the triode's even-harmonic signature.
#[derive(Clone, Copy, Debug)]
pub struct TriodeStage {
    pub tube: Triode,
    pub supply: f64,
    pub plate_load: f64,
    pub cathode_resistor: f64,
    pub source_resistance: f64,
}

/// Finds the root of an increasing `h` in [lo, hi] (h(lo) ≤ 0 ≤ h(hi)): Newton steps
/// with a finite-difference slope, kept inside a shrinking bracket and replaced by
/// bisection whenever they would leave it or stop halving it. Never fails to converge.
fn root(h: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> f64 {
    if h(lo) >= 0.0 {
        return lo;
    }
    if h(hi) <= 0.0 {
        return hi;
    }
    let mut x = 0.5 * (lo + hi);
    let mut width = hi - lo;
    for _ in 0..200 {
        let hx = h(x);
        if hx == 0.0 {
            return x;
        }
        if hx > 0.0 {
            hi = x;
        } else {
            lo = x;
        }
        let delta = 1e-7 * (1.0 + x.abs());
        let slope = (h(x + delta) - hx) / delta;
        let newton = x - hx / slope;
        let next = if slope > 0.0 && newton > lo && newton < hi && hi - lo < 0.5 * width {
            newton
        } else {
            0.5 * (lo + hi)
        };
        width = hi - lo;
        if (next - x).abs() < 1e-14 * (1.0 + x.abs()) || width < 1e-14 * (1.0 + x.abs()) {
            return next;
        }
        x = next;
    }
    x
}

impl TriodeStage {
    /// The DC operating point: (cathode voltage, plate voltage).
    pub fn bias(&self) -> (f64, f64) {
        // Ik sets Vk = Rk·Ik and Vp = B+ − Ra·Ik; find the Ik the tube agrees with.
        let consistent = |ik: f64| {
            let vk = self.cathode_resistor * ik;
            let vp = self.supply - self.plate_load * ik;
            ik - self.tube.cathode(vp - vk, -vk)
        };
        let ik = root(consistent, 0.0, self.supply / self.plate_load);
        (
            self.cathode_resistor * ik,
            self.supply - self.plate_load * ik,
        )
    }

    /// Plate voltage for an input `vin` (volts, around 0) with the cathode held at `vk`.
    pub fn plate(&self, vin: f64, vk: f64) -> f64 {
        let t = &self.tube;
        // The grid: vgk + Rs·Ig(vgk) = vin − vk.
        // Grid current only ever pulls the grid below the input, by at most the
        // input's excess over a volt or so (where the grid diode conducts hard).
        let open = vin - vk;
        let vgk = root(
            |vgk| vgk + self.source_resistance * t.grid(vgk) - open,
            open.min(0.0) - 1.0,
            open + 1e-9,
        );
        let ig = t.grid(vgk);
        // The plate: Vp = B+ − Ra·(Ik − Ig), increasing in Vp on the left.
        root(
            |vp| vp - self.supply + self.plate_load * (t.cathode(vp - vk, vgk) - ig),
            vk - 100.0,
            self.supply + self.plate_load * ig + 1.0,
        )
    }

    /// The stage as a normalised curve: inverted back to positive, unit slope at
    /// zero, and u = 1 where the grid reaches the cathode (the onset of grid current).
    pub fn curve(self) -> impl Fn(f64) -> f64 {
        let (vk, _) = self.bias();
        // The plate at rest, with the cathode held: grid current through Rs moves it
        // a hair away from the DC solution, and f(0) must be exactly 0.
        let rest = self.plate(0.0, vk);
        let delta = 1e-4 * vk;
        let gain = (self.plate(-delta, vk) - self.plate(delta, vk)) / (2.0 * delta);
        let scale = vk;
        move |u: f64| (rest - self.plate(u * scale, vk)) / (gain * scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_integral(curve: &impl Curve, range: f64) {
        for i in -400..400 {
            let u = range * i as f64 / 400.0;
            let h = 1e-4;
            let slope = (curve.integral(u + h) - curve.integral(u - h)) / (2.0 * h);
            assert!(
                (slope - curve.value(u)).abs() < 1e-6,
                "u {u}: {slope} vs {}",
                curve.value(u)
            );
        }
        assert!(curve.integral(0.0).abs() < 1e-12);
        assert!(curve.value(0.0).abs() < 1e-12);
    }

    #[test]
    fn closed_form_integrals_match_their_curves() {
        check_integral(&Fold::new(0.3), 20.0);
        check_integral(
            &Rail {
                high: 1.0,
                low: 0.7,
                knee: 0.2,
            },
            5.0,
        );
        check_integral(&Linear, 5.0);
    }

    #[test]
    fn curves_have_unit_slope_at_zero() {
        let slope = |f: &dyn Fn(f64) -> f64| (f(1e-6) - f(-1e-6)) / 2e-6;
        let fold = Fold::new(0.3);
        assert!((slope(&|u| fold.value(u)) - 1.0).abs() < 1e-9);
        let d = diode(4.3e-4);
        assert!((slope(&d) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_diode_halves_its_slope_at_the_knee_and_keeps_growing() {
        let d = diode(4.3e-4);
        let slope = |u: f64| (d(u + 1e-6) - d(u - 1e-6)) / 2e-6;
        // dY/dX = 1/(1 + k cosh Y); at the knee k cosh Y = 1 so the slope is 1/2 of
        // the slope at zero, which is 1.
        let mut u = 0.5;
        while d(u) < 1.0 {
            u += 1e-4;
        }
        assert!((slope(u) - 0.5).abs() < 0.01, "{}", slope(u));
        // 40 dB past the knee: (knee + ln 100)/knee ≈ 1.8, a rise of only 5 dB.
        assert!(
            d(100.0) > d(10.0) && d(100.0) < 2.0,
            "{} {}",
            d(10.0),
            d(100.0)
        );
        assert_eq!(d(-3.0), -d(3.0));
    }

    #[test]
    fn a_table_reproduces_its_curve_and_integral() {
        let f = diode(4.3e-4);
        let table = Table::new(&f, 16.0, 1.0 / 128.0, 1024.0, 0.25);
        let mut worst = (0.0_f64, 0.0_f64);
        let mut integral = 0.0;
        let step = 1e-3;
        // Integrate f by the midpoint rule alongside, from 0 to 40.
        for i in 0..40000 {
            let u = i as f64 * step;
            integral += f(u + step / 2.0) * step;
            let v = u + step;
            worst.0 = worst.0.max((table.value(v) - f(v)).abs());
            worst.1 = worst.1.max((table.integral(v) - integral).abs());
        }
        assert!(worst.0 < 1e-7, "value {}", worst.0);
        assert!(worst.1 < 1e-6, "integral {}", worst.1);
        // Straight on beyond the table.
        let (a, b) = (table.integral(2000.0), table.integral(2001.0));
        assert!(((b - a) - table.value(2000.0)).abs() < 1e-9);
    }

    #[test]
    fn adaa_of_the_identity_is_the_two_tap_average_and_plain_matches_it() {
        let (mut a, mut b) = (Adaa::default(), Adaa::default());
        let x: Vec<f64> = (0..200).map(|i| (i as f64 * 0.3).sin()).collect();
        let mut previous = 0.0;
        for &u in &x {
            let expected = 0.5 * (u + previous);
            assert!((a.tick(&Linear, u) - expected).abs() < 1e-12);
            assert!((b.plain(&Linear, u) - expected).abs() < 1e-12);
            previous = u;
        }
    }

    #[test]
    fn emphasis_then_adaa_is_a_five_sample_delay_in_the_audio_band() {
        // At 2× a 44.1 kHz host the band stops where Final Cat Pro's does, 0.45 of the
        // host rate (19.8 kHz), not at 20 kHz.
        for rate in [88200.0_f64, 96000.0, 192000.0] {
            let top = (20000.0_f64).min(0.225 * rate);
            let h = emphasis(rate, top);
            // The response, analytically: flat to 0.03 dB up to 20 kHz.
            let mut worst: f64 = 0.0;
            for i in 0..=200 {
                let f = 20.0 + (top - 20.0) * i as f64 / 200.0;
                let w = 2.0 * core::f64::consts::PI * f / rate;
                let fir: f64 = h
                    .iter()
                    .enumerate()
                    .map(|(j, &tap)| 2.0 * tap * ((j as f64 + 0.5) * w).cos())
                    .sum();
                worst = worst.max((20.0 * (fir * (w / 2.0).cos()).log10()).abs());
            }
            assert!(worst < 0.03, "{rate}: {worst} dB");
        }
        // And in time: a 5 kHz sine at 96 kHz comes out 5 samples late, unchanged.
        let h = emphasis(96000.0, 20000.0);
        let (mut e, mut a) = (Emphasis::default(), Adaa::default());
        let x = |n: f64| (2.0 * core::f64::consts::PI * 5000.0 * n / 96000.0).sin();
        let mut worst = 0.0_f64;
        for n in 0..2000 {
            let y = a.tick(&Linear, e.tick(&h, x(n as f64)));
            if n > 20 {
                worst = worst.max((y - x(n as f64 - EMPHASIS_DELAY as f64)).abs());
            }
        }
        assert!(worst < 2e-3, "{worst}");
    }

    #[test]
    fn adaa_stays_accurate_for_tiny_steps_at_huge_drive() {
        // u near 500 moving by 1e-4 per sample: F ≈ 1.25e5, so f32 would keep almost
        // nothing of the difference. The f64 quotient must still equal the curve.
        let fold = Fold::new(0.3);
        let mut adaa = Adaa::default();
        adaa.seed(&fold, 500.0);
        let mut worst = 0.0_f64;
        for i in 1..1000 {
            let u = 500.0 + i as f64 * 1e-4;
            let y = adaa.tick(&fold, u);
            worst = worst.max((y - fold.value(u - 0.5e-4)).abs());
        }
        assert!(worst < 1e-7, "{worst}");
    }
}
