//! A sine that rounds off into a square, with a bandwidth that follows from its formula.
//!
//! ```text
//!            s + c                           s = sin θ, c = shift (pulse width)
//!   y = ─────────────── · norm               δ = rounding: large → sine, small → square
//!       √((s + c)² + δ²)
//!
//!   δ = 200   ∿∿∿   (y ≈ s + c: a sine)
//!   δ = 0.3   ⌒⌒⌒   (rounded square)
//!   δ = 0.01  ⊓⊔⊓   (square; c ≠ 0 moves the edges: a pulse)
//! ```
//!
//! Why this shape and not a crossfade to a PolyBLEP square: its harmonics fall at a rate
//! we can write down, so it can be band-limited exactly without oversampling. `y` is
//! analytic in θ except where (s + c)² = −δ², i.e. sin θ = −c ± iδ. For c = 0 those
//! singularities sit at Im θ = ±asinh δ, so the n-th harmonic falls like
//!
//! ```text
//!   |a_n| ∝ e^(−n·asinh δ)        (and faster for c ≠ 0: the edges get softer)
//! ```
//!
//! We therefore talk about the *decay* `d = asinh δ` (nepers per harmonic) instead of δ.
//! A wave knob maps to a decay between [`DECAY_SINE`] and [`DECAY_SQUARE`]. To keep
//! aliasing down, the decay never drops below what puts the first harmonic past Nyquist
//! [`ALIAS_NEPERS`] below the fundamental: [`min_decay`]. A square at C7 therefore
//! plays as a rounded square, and a square at C3 as nearly a hard one.
//!
//! Cost: one polynomial sine, a multiply-add, a square root and a division per sample,
//! four oscillators at a time ([`F4`]).

use crate::simd::F4;

/// sin(2πq) for q in [−0.5, 0.5]: an odd degree-9 polynomial, fitted for minimum maximum
/// error (6e-6, −104.5 dB). The same fit as Cathulhu's oscillators.
const SINE: [f32; 5] = [6.283_054, -41.331_12, 81.365_47, -74.470_79, 32.768_53];

/// sin(2πq) for q in [−0.5, 0.5], four lanes at once.
#[inline(always)]
pub fn sine_turns(q: F4) -> F4 {
    let q2 = q * q;
    let mut p = F4::splat(SINE[4]);
    for &c in SINE[..4].iter().rev() {
        p = p * q2 + F4::splat(c);
    }
    p * q
}

/// One sample of the soft square for a phase in [0, 1): `shift` is c, `round2` is δ²,
/// `norm` the gain that brings the peak to 1 ([`norm`]).
#[inline(always)]
pub fn soft_square(phase: F4, shift: F4, round2: F4) -> F4 {
    // sin(2π(phase − ½)) = −sin(2π·phase): the sign is irrelevant for an oscillator.
    let s = sine_turns(phase - F4::splat(0.5));
    let u = s + shift;
    // The floor keeps 0/0 out when δ is 0 (a hard square, or a ramp starting there).
    u / (u * u + round2).max(F4::splat(1e-30)).sqrt()
}

/// Decay (nepers per harmonic) of the pure end: the 3rd harmonic sits about
/// 2·6 nepers = −104 dB below the fundamental, as far down as the polynomial sine.
pub const DECAY_SINE: f32 = 6.0;
/// Decay of the square end: harmonic 100 is still within 9 dB of a hard square's.
pub const DECAY_SQUARE: f32 = 0.01;
/// How far below the fundamental the first harmonic past Nyquist must be, in nepers
/// (6.9 nepers = 60 dB; the 1/n fall of a square comes on top).
pub const ALIAS_NEPERS: f32 = 6.9;

/// The decay for a wave position in 0 (sine) ..= 1 (square), even in log terms so the
/// knob's middle is the audible middle.
pub fn decay_for_wave(wave: f32) -> f32 {
    let w = wave.clamp(0.0, 1.0);
    DECAY_SINE * (DECAY_SQUARE / DECAY_SINE).powf(w)
}

/// The smallest decay that keeps the harmonics past Nyquist [`ALIAS_NEPERS`] down, for
/// a frequency given as a fraction of the sample rate (0 < `f_over_fs` < 0.5).
pub fn min_decay(f_over_fs: f32) -> f32 {
    // Harmonics up to n_ok are below Nyquist; the first one above is n_ok + 1, which is
    // n_ok harmonics above the fundamental.
    let n_ok = (0.5 / f_over_fs.max(1e-6)).floor().max(1.0);
    ALIAS_NEPERS / n_ok
}

/// δ² for a decay d (δ = sinh d). Decays above 9 nepers are pure sines anyway, and are
/// capped so δ² stays well inside f32.
pub fn round2_for_decay(decay: f32) -> f32 {
    let d = decay.clamp(0.0, 9.0);
    let delta = d.sinh();
    delta * delta
}

/// The gain that brings the peak of `(s + c)/√((s + c)² + δ²)` to 1: its largest |u| is
/// 1 + |c|.
pub fn norm(shift: f32, round2: f32) -> f32 {
    let top = 1.0 + shift.abs();
    (top * top + round2).sqrt() / top
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Magnitude of harmonic n of one period sampled at `len` points (a plain DFT bin).
    fn harmonic(wave: &[f32], n: usize) -> f64 {
        let len = wave.len() as f64;
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &y) in wave.iter().enumerate() {
            let a = core::f64::consts::TAU * n as f64 * i as f64 / len;
            re += y as f64 * a.cos();
            im += y as f64 * a.sin();
        }
        2.0 * (re * re + im * im).sqrt() / len
    }

    fn period(shift: f32, decay: f32) -> Vec<f32> {
        let round2 = round2_for_decay(decay);
        let gain = norm(shift, round2);
        (0..4096)
            .map(|i| {
                let phase = F4::splat(i as f32 / 4096.0);
                soft_square(phase, F4::splat(shift), F4::splat(round2)).to_array()[0] * gain
            })
            .collect()
    }

    #[test]
    fn sine_polynomial_is_within_its_fit() {
        for i in -500..=500 {
            let q = i as f32 / 1000.0;
            let exact = (core::f32::consts::TAU * q).sin();
            assert!(
                (sine_turns(F4::splat(q)).to_array()[0] - exact).abs() < 1e-5,
                "q {q}"
            );
        }
    }

    #[test]
    fn harmonics_fall_at_the_rate_the_formula_gives() {
        // Near a square-root singularity the n-th harmonic goes like n^(−1/2)·e^(−n·d),
        // so between harmonics 41 and 61 the decay per harmonic is d plus a small
        // algebraic term, which we take off.
        // (Above d ≈ 0.15, harmonic 61 sinks under the polynomial sine's −104 dB floor.)
        for decay in [0.03_f32, 0.07, 0.15] {
            let wave = period(0.0, decay);
            let (a, b) = (harmonic(&wave, 41), harmonic(&wave, 61));
            let measured = (a / b).ln() / 20.0 - 0.5 * (61.0_f64 / 41.0).ln() / 20.0;
            assert!(
                (measured - decay as f64).abs() < 0.1 * decay as f64 + 0.005,
                "decay {decay}: measured {measured}"
            );
        }
    }

    #[test]
    fn ends_are_a_sine_and_a_square() {
        let sine = period(0.0, DECAY_SINE);
        assert!(harmonic(&sine, 3) / harmonic(&sine, 1) < 1e-4);
        let square = period(0.0, DECAY_SQUARE);
        // A hard square's 3rd harmonic is a third of its fundamental.
        let ratio = harmonic(&square, 3) / harmonic(&square, 1);
        assert!((ratio - 1.0 / 3.0).abs() < 0.02, "{ratio}");
    }

    #[test]
    fn peak_is_one_for_any_shift_and_rounding() {
        for shift in [-0.8_f32, -0.3, 0.0, 0.5, 0.8] {
            for decay in [DECAY_SQUARE, 0.2, 1.0, DECAY_SINE] {
                let wave = period(shift, decay);
                let peak = wave.iter().fold(0.0_f32, |m, y| m.max(y.abs()));
                assert!(
                    (peak - 1.0).abs() < 2e-3,
                    "shift {shift} decay {decay}: {peak}"
                );
            }
        }
    }

    #[test]
    fn a_hard_square_at_its_edge_is_finite() {
        let y = soft_square(F4::splat(0.5), F4::splat(0.0), F4::splat(0.0));
        assert!(y.to_array().iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_band_limit_rises_with_pitch() {
        assert!(min_decay(262.0 / 48000.0) < 0.1);
        assert!(min_decay(2093.0 / 48000.0) > 0.6);
        assert!(min_decay(0.45) >= ALIAS_NEPERS);
        assert!(round2_for_decay(min_decay(0.49)).is_finite());
    }
}
