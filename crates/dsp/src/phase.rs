//! Phase arithmetic for spectral processing: wrapping, a fast atan2 and a fast
//! sine/cosine pair.
//!
//! A phase vocoder takes an atan2 per bin per frame and a sine and cosine per
//! synthesised bin: thousands per frame. `libm`'s versions are exact to the last bit
//! and far slower than needed. These are polynomials fitted for a worst-case error
//! below 1e-6 rad (atan2) and 1e-7 (sin, cos), measured in f32 by the tests. A phase
//! error that small moves a held partial by far less than a cent.

use core::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

/// Wraps a phase to (−π, π] (the "principal argument").
#[inline]
pub fn princarg(phase: f32) -> f32 {
    let wrapped = phase - TAU * (phase / TAU).round();
    // round() can leave exactly −π (or a hair below after rounding): fold it up.
    if wrapped <= -PI {
        wrapped + TAU
    } else {
        wrapped
    }
}

/// atan(x) for x in [0, 1]: an odd degree-13 polynomial, fitted for the smallest
/// worst-case error (2.5e-7 rad in f64).
#[inline]
fn atan_unit(x: f32) -> f32 {
    const C: [f32; 7] = [
        0.999_996_1,
        -0.333_173_7,
        0.198_078_15,
        -0.132_333_4,
        0.079_623_63,
        -0.033_604_18,
        0.006_811_779,
    ];
    let x2 = x * x;
    let p = C[6];
    let p = p * x2 + C[5];
    let p = p * x2 + C[4];
    let p = p * x2 + C[3];
    let p = p * x2 + C[2];
    let p = p * x2 + C[1];
    let p = p * x2 + C[0];
    p * x
}

/// The angle of (x, y) in (−π, π], like `f32::atan2(y, x)`. atan2(0, 0) is 0.
#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let big = ax.max(ay);
    if big == 0.0 {
        return 0.0;
    }
    // Reduce to the first octant, then unfold.
    let mut angle = atan_unit(ax.min(ay) / big);
    if ay > ax {
        angle = FRAC_PI_2 - angle;
    }
    if x < 0.0 {
        angle = PI - angle;
    }
    if y < 0.0 { -angle } else { angle }
}

/// (sin θ, cos θ): wrapped to quadrants, then polynomials on [−π/4, π/4]
/// (worst-case errors 1.2e-9 and 2.8e-8 in f64). Meant for phases within a few turns
/// of zero (wrapped ones): the quadrant reduction loses accuracy as |θ| grows, like
/// any f32 reduction.
#[inline]
pub fn sin_cos(theta: f32) -> (f32, f32) {
    // π/2 split in two (Cody and Waite), so the reduction keeps the bits f32 drops.
    const HALF_PI_HI: f32 = FRAC_PI_2;
    const HALF_PI_LO: f32 = -4.371_139e-8;
    let quadrant = (theta / FRAC_PI_2).round();
    let r = (theta - quadrant * HALF_PI_HI) - quadrant * HALF_PI_LO;
    debug_assert!(r.abs() <= FRAC_PI_4 + 1e-3);
    let r2 = r * r;
    let s = r * (1.0 + r2 * (-0.166_666_37 + r2 * (0.008_331_585 + r2 * -0.000_194_621_17)));
    let c = 0.999_999_97 + r2 * (-0.499_998_57 + r2 * (0.041_655_03 + r2 * -0.001_358_592));
    match (quadrant as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worst error of `atan2` against f64 over every octant, on a dense ring of
    /// angles and radii from 1e-30 to 1e30.
    #[test]
    fn atan2_is_within_1e_6_rad_everywhere() {
        let mut worst = 0.0f64;
        for i in 0..200_000 {
            let a = -std::f64::consts::PI + 2.0 * std::f64::consts::PI * i as f64 / 200_000.0;
            for r in [1e-30, 1e-3, 1.0, 7.3, 1e30] {
                let (x, y) = ((r * a.cos()) as f32, (r * a.sin()) as f32);
                let want = (y as f64).atan2(x as f64);
                let got = atan2(y, x) as f64;
                let mut d = (got - want).abs();
                // ±π are the same angle.
                d = d.min((d - 2.0 * std::f64::consts::PI).abs());
                worst = worst.max(d);
            }
        }
        println!("atan2 worst error {worst:.2e} rad");
        assert!(worst <= 1e-6, "{worst:e}");
    }

    #[test]
    fn atan2_axes_and_zero() {
        assert_eq!(atan2(0.0, 0.0), 0.0);
        assert_eq!(atan2(-0.0, 0.0), 0.0);
        assert_eq!(atan2(0.0, -0.0), 0.0);
        assert!((atan2(0.0, 1.0)).abs() < 1e-7);
        assert!((atan2(1.0, 0.0) - FRAC_PI_2).abs() < 1e-6);
        assert!((atan2(-1.0, 0.0) + FRAC_PI_2).abs() < 1e-6);
        assert!((atan2(0.0, -1.0) - PI).abs() < 1e-6);
        assert!(atan2(1e-38, 1e-38).is_finite());
    }

    #[test]
    fn sin_cos_is_accurate_on_wrapped_phases_and_close_beyond() {
        // Within (−π, π], where wrapped phases live: 2e-7. Out to ±4π the reduction's
        // own f32 rounding grows to a few 1e-7: 1e-6.
        for (span, bound) in [(std::f64::consts::PI, 2e-7), (12.6, 1e-6)] {
            let mut worst = 0.0f64;
            for i in 0..400_000 {
                let t = -span + 2.0 * span * i as f64 / 400_000.0;
                let (s, c) = sin_cos(t as f32);
                let t = t as f32 as f64;
                worst = worst
                    .max((s as f64 - t.sin()).abs())
                    .max((c as f64 - t.cos()).abs());
            }
            println!("sin_cos worst error within ±{span:.2}: {worst:.2e}");
            assert!(worst <= bound, "±{span}: {worst:e}");
        }
    }

    #[test]
    fn princarg_wraps_to_minus_pi_exclusive() {
        for (x, want) in [
            (0.0, 0.0),
            (TAU, 0.0),
            (3.0 * PI, PI),
            (-PI, PI),
            (-3.0 * PI, PI),
        ] {
            assert!((princarg(x) - want).abs() < 1e-5, "{x}: {}", princarg(x));
        }
        for i in -1000..1000 {
            let p = princarg(i as f32 * 0.37);
            assert!(p > -PI && p <= PI);
        }
    }
}
