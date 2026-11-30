//! The fingerprint of a distortion: what a waveshaper does to a sine and to two sines.
//!
//! A memoryless curve driven by a sine only produces harmonics of that sine, so its
//! character is a list of numbers: how loud each harmonic is, whether the even or the
//! odd ones lead, how fast they fall with order, the DC the curve's asymmetry leaves,
//! and how flat it makes the peaks (crest factor). Two sines at once add the
//! intermodulation products (m·f1 ± n·f2), the part of distortion that is not
//! harmonic to anything in a chord.
//!
//! ```text
//!  dBFS │ ▌                        H1 at its level (a full-scale sine reads 0 dBFS)
//!       │ ▌  ▌     ▌               H2, H3, ... relative to H1: the profile
//!       │ ▌  ▌  ▌  ▌  ▖  ▌  ▖
//!       └─┴──┴──┴──┴──┴──┴──┴── k·f0
//! ```
//!
//! Levels are read from a Blackman-Harris spectrum by summing the main lobe (±4 bins),
//! which holds a quarter of N·Σw²·A² for a sine of amplitude A. That turns a bin sum
//! into an amplitude without any reference signal, and it is checked against the
//! exact Fourier coefficients of known curves in the tests below.

use crate::fft::{blackman_harris, power_spectrum};

/// Harmonic levels of a steady, periodic signal with a known fundamental.
#[derive(Clone, Debug)]
pub struct Harmonics {
    pub f0: f64,
    /// Level of H1, H2, ... in dB re amplitude 1 (a full-scale sine is 0 dBFS).
    /// `levels_db[0]` is H1.
    pub levels_db: Vec<f64>,
    /// The mean of the signal (see [`dc`]).
    pub dc: f64,
}

/// A level that stands for "nothing there" (below the window's sidelobes).
pub const FLOOR_DB: f64 = -160.0;

impl Harmonics {
    /// Level of harmonic `k` (1 = fundamental) relative to H1, dB.
    pub fn relative_db(&self, k: usize) -> f64 {
        self.levels_db[k - 1] - self.levels_db[0]
    }

    fn power(&self, k: usize) -> f64 {
        10f64.powf(self.levels_db[k - 1] / 10.0)
    }

    /// Total harmonic distortion: power of H2.. over H1, dB.
    pub fn thd_db(&self) -> f64 {
        let rest: f64 = (2..=self.levels_db.len()).map(|k| self.power(k)).sum();
        crate::power_db(rest / self.power(1).max(1e-300))
    }

    /// Even harmonics (H2, H4, ...) over odd ones (H3, H5, ...), in power, dB.
    /// Positive: the evens lead.
    pub fn even_over_odd_db(&self) -> f64 {
        let n = self.levels_db.len();
        let even: f64 = (2..=n).step_by(2).map(|k| self.power(k)).sum();
        let odd: f64 = (3..=n).step_by(2).map(|k| self.power(k)).sum();
        crate::power_db(even.max(1e-300) / odd.max(1e-300))
    }

    /// How fast the harmonics fall with order: a least-squares line through the
    /// levels of H2..Hn that sit above `floor_db` (re H1), against log2 of the order,
    /// in dB per octave of harmonic number. A hard clip falls at about −6 dB/oct,
    /// smoother curves faster.
    pub fn slope_db_per_octave(&self, floor_db: f64) -> f64 {
        let points: Vec<(f64, f64)> = (2..=self.levels_db.len())
            .map(|k| ((k as f64).log2(), self.relative_db(k)))
            .filter(|&(_, db)| db > floor_db)
            .collect();
        if points.len() < 2 {
            return f64::NAN;
        }
        let n = points.len() as f64;
        let (sx, sy) = points
            .iter()
            .fold((0.0, 0.0), |(a, b), &(x, y)| (a + x, b + y));
        let (mx, my) = (sx / n, sy / n);
        let sxy: f64 = points.iter().map(|&(x, y)| (x - mx) * (y - my)).sum();
        let sxx: f64 = points.iter().map(|&(x, _)| (x - mx) * (x - mx)).sum();
        sxy / sxx
    }

    /// How many of H2..Hn are within `threshold_db` of H1 (e.g. −60 dB): the density
    /// of the harmonic comb.
    pub fn density(&self, threshold_db: f64) -> usize {
        (2..=self.levels_db.len())
            .filter(|&k| self.relative_db(k) > threshold_db)
            .count()
    }
}

/// Amplitude in dB re 1 of a main-lobe power sum, for a window of `len` samples with
/// squared sum `w2`.
fn lobe_to_db(power: f64, len: usize, w2: f64) -> f64 {
    let amplitude_squared = 4.0 * power / (len as f64 * w2);
    10.0 * amplitude_squared.max(1e-300).log10().max(FLOOR_DB / 10.0)
}

/// A windowed spectrum ready to read levels from.
struct Lobes {
    power: Vec<f64>,
    hz_per_bin: f64,
    len: usize,
    w2: f64,
}

impl Lobes {
    fn of(samples: &[f32], sample_rate: f64) -> Self {
        let mut n = 1024;
        while n * 2 <= samples.len() && n < 1 << 17 {
            n *= 2;
        }
        let samples = &samples[..n.min(samples.len())];
        let window = blackman_harris(samples.len());
        let w2 = window.iter().map(|w| w * w).sum();
        Self {
            power: power_spectrum(samples, &window, n),
            hz_per_bin: sample_rate / n as f64,
            len: samples.len(),
            w2,
        }
    }

    /// Level in dB re amplitude 1 of whatever sits at `hz` (±4 bins).
    fn level_db(&self, hz: f64) -> f64 {
        let centre = hz / self.hz_per_bin;
        let lo = (centre - 4.0).ceil().max(1.0) as usize;
        let hi = ((centre + 4.0).floor() as usize).min(self.power.len() - 1);
        if lo > hi {
            return FLOOR_DB;
        }
        lobe_to_db(self.power[lo..=hi].iter().sum(), self.len, self.w2)
    }
}

/// The first `count` harmonics of `samples`, whose fundamental is exactly `f0`.
///
/// Give it a steady stretch (no onset) of at least 2^14 samples; harmonics at or above
/// Nyquist read as [`FLOOR_DB`].
pub fn harmonics(samples: &[f32], sample_rate: f64, f0: f64, count: usize) -> Harmonics {
    let lobes = Lobes::of(samples, sample_rate);
    let levels_db = (1..=count)
        .map(|k| {
            let hz = k as f64 * f0;
            if hz < sample_rate / 2.0 - 4.0 * lobes.hz_per_bin {
                lobes.level_db(hz)
            } else {
                FLOOR_DB
            }
        })
        .collect();
    Harmonics {
        f0,
        levels_db,
        dc: dc(samples),
    }
}

/// The mean of a signal, read through a Blackman-Harris window so that a partial
/// period at either end doesn't bias it (a plain mean of a sine over 10.3 periods is
/// off by 1 % of its amplitude; this is off by less than 1e-6).
pub fn dc(samples: &[f32]) -> f64 {
    let window = blackman_harris(samples.len());
    let sum: f64 = samples
        .iter()
        .zip(&window)
        .map(|(&s, w)| s as f64 * w)
        .sum();
    sum / window.iter().sum::<f64>()
}

/// Intermodulation of two tones at `f1` < `f2`.
#[derive(Clone, Copy, Debug)]
pub struct Intermodulation {
    /// Power at the second-order products f2 − f1 and f1 + f2, relative to the power
    /// of the two tones, dB.
    pub second_db: f64,
    /// Power at the third-order products 2f1 − f2, 2f2 − f1, 2f1 + f2, f1 + 2f2,
    /// relative to the two tones, dB.
    pub third_db: f64,
    /// Every product m·f1 ± n·f2 (m, n ≥ 1, m + n ≤ `order`) below Nyquist, relative to
    /// the two tones, dB. Harmonics of either tone alone are not counted.
    pub total_db: f64,
}

/// Measures the intermodulation products of a two-tone signal. Pick `f1` and `f2` so
/// that no product lands on another product or on a harmonic of either tone (e.g.
/// 1000 and 1370 Hz).
pub fn intermodulation(
    samples: &[f32],
    sample_rate: f64,
    f1: f64,
    f2: f64,
    order: usize,
) -> Intermodulation {
    let lobes = Lobes::of(samples, sample_rate);
    let power = |hz: f64| {
        if hz > 20.0 && hz < sample_rate / 2.0 - 4.0 * lobes.hz_per_bin {
            10f64.powf(lobes.level_db(hz) / 10.0)
        } else {
            0.0
        }
    };
    let tones = power(f1) + power(f2);
    let relative = |p: f64| crate::power_db(p / tones.max(1e-300));
    let second = power(f2 - f1) + power(f1 + f2);
    let third = power(2.0 * f1 - f2).max(0.0)
        + power(2.0 * f2 - f1)
        + power(2.0 * f1 + f2)
        + power(f1 + 2.0 * f2);
    let mut seen: Vec<f64> = Vec::new();
    let mut total = 0.0;
    for m in 1..order {
        for n in 1..=(order - m) {
            for hz in [
                m as f64 * f1 + n as f64 * f2,
                (m as f64 * f1 - n as f64 * f2).abs(),
            ] {
                if seen
                    .iter()
                    .any(|&s| (s - hz).abs() < 8.0 * lobes.hz_per_bin)
                {
                    continue;
                }
                seen.push(hz);
                total += power(hz);
            }
        }
    }
    Intermodulation {
        second_db: relative(second),
        third_db: relative(third),
        total_db: relative(total),
    }
}

/// Peak over RMS, dB. A sine is 3.01 dB, a square 0 dB, a mix typically 12–20 dB.
pub fn crest_db(samples: &[f32]) -> f64 {
    let rms = crate::rms(samples) as f64;
    let peak = crate::peak(samples) as f64;
    20.0 * (peak / rms.max(1e-30)).log10()
}

/// The RMS difference in dB of two harmonic profiles (relative to H1) over
/// H`from`..=H`to`, each level floored at `floor_db` first so that "absent" equals
/// "absent" however deep the analyser's floor. This is the yardstick for "do two
/// distortion types sound alike".
pub fn profile_distance(
    a: &Harmonics,
    b: &Harmonics,
    from: usize,
    to: usize,
    floor_db: f64,
) -> f64 {
    let sum: f64 = (from..=to)
        .map(|k| {
            let x = a.relative_db(k).max(floor_db);
            let y = b.relative_db(k).max(floor_db);
            (x - y) * (x - y)
        })
        .sum();
    (sum / (to - from + 1) as f64).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: f64 = 48000.0;
    const LEN: usize = 1 << 16;

    fn shaped(f0: f64, amplitude: f64, curve: impl Fn(f64) -> f64) -> Vec<f32> {
        (0..LEN)
            .map(|i| curve(amplitude * (2.0 * PI * f0 * i as f64 / RATE).sin()) as f32)
            .collect()
    }

    /// The exact amplitude of harmonic k of curve(A·sin θ), by the trapezoid rule over
    /// one period (exact to machine precision for smooth periodic integrands).
    fn exact_db(curve: impl Fn(f64) -> f64, amplitude: f64, k: usize) -> f64 {
        let n = 8192;
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..n {
            let t = 2.0 * PI * i as f64 / n as f64;
            let y = curve(amplitude * t.sin());
            a += y * (k as f64 * t).cos();
            b += y * (k as f64 * t).sin();
        }
        let c = 2.0 * (a * a + b * b).sqrt() / n as f64;
        20.0 * c.max(1e-300).log10()
    }

    #[test]
    fn chebyshev_t3_on_a_full_scale_sine_is_a_pure_third_harmonic() {
        // T3(cos θ) = cos 3θ, so 4x³ − 3x on a unit sine leaves H3 at 0 dBFS and
        // nothing else (sin 3θ up to sign).
        let f0 = 441.3;
        let h = harmonics(
            &shaped(f0, 1.0, |x| 4.0 * x * x * x - 3.0 * x),
            RATE,
            f0,
            12,
        );
        assert!(h.levels_db[2].abs() < 0.01, "H3 {} dBFS", h.levels_db[2]);
        for k in [1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
            assert!(
                h.levels_db[k - 1] < -110.0,
                "H{k} {} dBFS",
                h.levels_db[k - 1]
            );
        }
        assert!(h.dc.abs() < 1e-6);
    }

    #[test]
    fn tanh_harmonics_match_their_fourier_coefficients() {
        // tanh(2·sin θ): odd harmonics only, falling with order. The analyser must
        // read every one of them to within 0.02 dB while it is above −100 dBFS.
        let f0 = 187.5;
        let curve = |x: f64| x.tanh();
        let h = harmonics(&shaped(f0, 2.0, curve), RATE, f0, 15);
        for k in 1..=15 {
            let exact = exact_db(curve, 2.0, k);
            let got = h.levels_db[k - 1];
            if k % 2 == 1 && exact > -100.0 {
                assert!((got - exact).abs() < 0.02, "H{k}: {got} vs {exact}");
            } else {
                assert!(got < -110.0, "H{k} should be absent: {got}");
            }
        }
        assert!(h.even_over_odd_db() < -100.0);
        // Fewer than half of the harmonics are odd and present, but every odd one is.
        assert_eq!(h.density(-100.0), 7);
    }

    #[test]
    fn an_asymmetric_curve_shows_even_harmonics_and_its_dc() {
        // x + 0.2·x² on a sine of amplitude 0.5: H2 = 0.2·0.25/2 = 0.025 (−32.04 dBFS),
        // DC the same 0.025.
        let f0 = 300.0;
        let h = harmonics(&shaped(f0, 0.5, |x| x + 0.2 * x * x), RATE, f0, 6);
        assert!(
            (h.levels_db[1] - 20.0 * 0.025_f64.log10()).abs() < 0.01,
            "{:?}",
            h.levels_db
        );
        assert!((h.dc - 0.025).abs() < 1e-4, "dc {}", h.dc);
        assert!(h.levels_db[2] < -110.0);
        assert!(h.even_over_odd_db() > 100.0);
    }

    #[test]
    fn slope_of_a_square_wave_is_minus_six_db_per_octave() {
        // A band-limited square: odd harmonics at 1/k, a slope of −6.02 dB per octave.
        let f0 = 100.0;
        let square: Vec<f32> = (0..LEN)
            .map(|i| {
                let t = 2.0 * PI * f0 * i as f64 / RATE;
                (1..40)
                    .step_by(2)
                    .map(|k| (k as f64 * t).sin() / k as f64)
                    .sum::<f64>() as f32
            })
            .collect();
        let h = harmonics(&square, RATE, f0, 31);
        let slope = h.slope_db_per_octave(-100.0);
        assert!((slope + 6.02).abs() < 0.05, "{slope}");
        assert!((h.relative_db(3) - 20.0 * (1.0_f64 / 3.0).log10()).abs() < 0.01);
    }

    #[test]
    fn second_order_intermodulation_of_a_square_law_is_exact() {
        // y = x + c·x² on A1·sin + A2·sin gives c·A1·A2 at f2 − f1 and at f1 + f2.
        let (f1, f2, a1, a2, c) = (1000.0, 1370.0, 0.4, 0.3, 0.1);
        let x: Vec<f32> = (0..LEN)
            .map(|i| {
                let t = i as f64 / RATE;
                let x = a1 * (2.0 * PI * f1 * t).sin() + a2 * (2.0 * PI * f2 * t).sin();
                (x + c * x * x) as f32
            })
            .collect();
        let imd = intermodulation(&x, RATE, f1, f2, 3);
        let product = c * a1 * a2;
        let expected = 10.0 * ((2.0 * product * product) / (a1 * a1 + a2 * a2)).log10();
        assert!(
            (imd.second_db - expected).abs() < 0.02,
            "{} vs {expected}",
            imd.second_db
        );
        assert!(imd.third_db < -110.0, "{}", imd.third_db);
        assert!((imd.total_db - expected).abs() < 0.02);
    }

    #[test]
    fn crest_factors_of_a_sine_and_a_square() {
        let sine = shaped(100.0, 0.5, |x| x);
        assert!((crest_db(&sine) - 3.0103).abs() < 0.01);
        let square = shaped(100.0, 1.0, |x| x.signum() * 0.5);
        assert!(crest_db(&square).abs() < 0.01);
    }

    #[test]
    fn a_profile_is_at_distance_zero_from_itself_and_far_from_its_opposite() {
        let f0 = 250.0;
        let odd = harmonics(&shaped(f0, 1.5, |x| x.tanh()), RATE, f0, 9);
        let even = harmonics(&shaped(f0, 0.5, |x| x + 0.3 * x * x), RATE, f0, 9);
        assert_eq!(profile_distance(&odd, &odd, 2, 9, -80.0), 0.0);
        assert!(profile_distance(&odd, &even, 2, 9, -80.0) > 30.0);
    }
}
