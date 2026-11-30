//! A short halfband 2× stage in double precision, for running one nonlinearity at
//! twice the rate of the code around it.
//!
//! [`crate::halfband`] is the long filter that brings the host rate to 2× and back:
//! its transition band is 20–28 kHz, so it needs 79 taps. Going on from 2× to 4× the
//! signal is already band-limited to the host's audio band, so the images to remove
//! sit far from it and the transition can be wide: pass up to `pass` of the input
//! rate, stop from 1 − `pass`. For pass = 1/4 (24 kHz at a 96 kHz input) and 100 dB,
//! Kaiser's formula asks for 27 taps, of which only 7 pairs are non-zero.
//!
//! ```text
//!   up:   x ── zero-stuff ── halfband ── ×2      (two outputs per input)
//!   down: x ── halfband ── keep every second     (one output per two inputs)
//! ```
//!
//! Through `Up` then `Down` a signal is delayed by `taps − 2` samples at the high rate.

/// Halfband taps at odd offsets 1, 3, 5, ... from the centre (the centre tap is 1/2
/// and the even offsets are 0), Kaiser-windowed sinc for `attenuation` dB.
pub fn halfband(taps: usize, attenuation: f64) -> Vec<f64> {
    assert!(
        taps % 4 == 3,
        "a halfband with non-zero end taps has 4k + 3 taps"
    );
    let half = (taps - 1) / 2;
    let beta = 0.1102 * (attenuation - 8.7);
    let i0 = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-14 * sum {
            term *= (x / (2.0 * k)) * (x / (2.0 * k));
            sum += term;
            k += 1.0;
        }
        sum
    };
    (0..half.div_ceil(2))
        .map(|i| {
            let n = (2 * i + 1) as f64;
            let sinc = (core::f64::consts::PI * n / 2.0).sin() / (core::f64::consts::PI * n);
            let r = n / half as f64;
            sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta)
        })
        .collect()
}

/// Kaiser's length estimate for a halfband passing up to `pass` of the input rate.
pub fn halfband_length(pass: f64, attenuation: f64) -> usize {
    // Transition from `pass` to 1 − pass of the input rate, i.e. a width of
    // (1 − 2·pass)/2 of the output rate.
    let width = 2.0 * core::f64::consts::PI * (1.0 - 2.0 * pass) / 2.0;
    let n = ((attenuation - 8.0) / (2.285 * width)).ceil() as usize + 1;
    // Round up to 4k + 3.
    n + (4 - (n + 1) % 4) % 4
}

/// Non-zero taps either side of the centre in [`Up`] and [`Down`]: the 27-tap halfband
/// (`halfband(27, 100.0)`). Fixed, so the filters run on arrays without bounds checks.
pub const PAIRS: usize = 7;
/// History length: a power of two, so a ring index is a mask.
const RING: usize = 64;
const MASK: usize = RING - 1;

fn fixed(taps: &[f64]) -> [f64; PAIRS] {
    assert_eq!(taps.len(), PAIRS, "Up and Down take the 27-tap halfband");
    core::array::from_fn(|i| taps[i])
}

/// 1 → 2.
#[derive(Clone, Debug)]
pub struct Up {
    taps: [f64; PAIRS],
    history: [f64; RING],
    pos: usize,
}

impl Up {
    pub fn new(taps: &[f64]) -> Self {
        Self {
            taps: fixed(taps),
            history: [0.0; RING],
            pos: 0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f64) -> (f64, f64) {
        self.pos = (self.pos + 1) & MASK;
        self.history[self.pos] = x;
        // `back(d)` is the input d samples ago. With m the newest index:
        // y[2m] = 2·Σ taps[i]·(x[m−6+i] + x[m−7−i]), y[2m+1] = x[m−6].
        let back = |d: usize| self.history[(self.pos.wrapping_sub(d)) & MASK];
        let half = PAIRS - 1;
        let mut even = 0.0;
        for (i, &tap) in self.taps.iter().enumerate() {
            even += tap * (back(half - i) + back(half + 1 + i));
        }
        (2.0 * even, back(half))
    }

    pub fn reset(&mut self) {
        self.history = [0.0; RING];
        self.pos = 0;
    }
}

/// 2 → 1.
#[derive(Clone, Debug)]
pub struct Down {
    taps: [f64; PAIRS],
    history: [f64; RING],
    pos: usize,
}

impl Down {
    pub fn new(taps: &[f64]) -> Self {
        Self {
            taps: fixed(taps),
            history: [0.0; RING],
            pos: 0,
        }
    }

    #[inline]
    pub fn process(&mut self, first: f64, second: f64) -> f64 {
        self.pos = (self.pos + 1) & MASK;
        self.history[self.pos] = first;
        self.pos = (self.pos + 1) & MASK;
        self.history[self.pos] = second;
        // The centre of the 27-tap window is 13 samples back from the newest.
        let half = 2 * PAIRS - 1;
        let at = |d: usize| self.history[(self.pos.wrapping_sub(d)) & MASK];
        let mut sum = 0.5 * at(half);
        for (i, &tap) in self.taps.iter().enumerate() {
            let offset = 2 * i + 1;
            sum += tap * (at(half - offset) + at(half + offset));
        }
        sum
    }

    pub fn reset(&mut self) {
        self.history = [0.0; RING];
        self.pos = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn kaiser_asks_for_27_taps_for_a_quarter_band_at_100_db() {
        assert_eq!(halfband_length(0.25, 100.0), 27);
    }

    #[test]
    fn up_then_down_is_a_pure_delay_of_taps_minus_two() {
        let taps = halfband(27, 100.0);
        let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
        // At the low (input) rate: delay (27 − 2)/2 = 12.5 samples.
        let x = |t: f64| (2.0 * PI * 0.15 * t).sin();
        let mut worst = 0.0_f64;
        for n in 0..4000 {
            let (a, b) = up.process(x(n as f64));
            let y = down.process(a, b);
            if n > 100 {
                worst = worst.max((y - x(n as f64 - 12.5)).abs());
            }
        }
        // 0.15 of the rate (14 kHz at 96 kHz) is inside the 0.25 pass band.
        assert!(worst < 1e-4, "{worst}");
    }

    #[test]
    fn images_and_folds_are_98_db_down() {
        let taps = halfband(27, 100.0);
        // The halfband's response at frequency f (fraction of its own, high, rate).
        let response = |f: f64| {
            let mut h = 0.5;
            for (i, &t) in taps.iter().enumerate() {
                h += 2.0 * t * (2.0 * PI * f * (2 * i + 1) as f64).cos();
            }
            h
        };
        for i in 0..=100 {
            let f = 0.375 + 0.125 * i as f64 / 100.0; // stop band: 3/8 .. 1/2 of the high rate
            // Kaiser's formula is an estimate: 27 taps reach 98.6 dB, not quite 100.
            assert!(20.0 * response(f).abs().log10() < -98.0, "{f}");
        }
        for i in 0..=100 {
            let f = 0.125 * i as f64 / 100.0; // pass band
            assert!((response(f) - 1.0).abs() < 2e-5, "{f}");
        }
    }
}
