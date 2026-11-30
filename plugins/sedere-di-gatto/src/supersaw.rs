//! The unison stack, after Roland's JP-8000 "Super Saw" as measured by Adam Szabo,
//! *How to Emulate the Super Saw* (KTH, 2010, TRITA-CSC-E 2010:131).
//!
//! Szabo measured seven saws per voice: a centre one and three detuned pairs. Their
//! frequencies are f₀·(1 + offsetᵢ·detune(x)), where offsetᵢ is from his Table 1
//! (p. 9) and detune(x) is the 11th-order fit to the Detune knob (p. 12). Two mix
//! curves (p. 15) set the centre saw's and the side saws' levels from the Mix knob.
//!
//! Here the stack has 1 to 16 oscillators (the Unison param), in every Osc Mode:
//!
//! - **Supersaw** spaces them like the JP-8000: Szabo's seven offsets, stretched to fit
//!   (piecewise-linear across the stack), so Unison 7 is exactly his table. The
//!   uneven spacing keeps the beats between neighbours from lining up.
//! - **Saw, Pulse, Saw+Pulse** space them evenly across the same span, as a classic
//!   unison does.
//!
//! In both, Detune runs through Szabo's curve and Mix through his mix curves. The side
//! oscillators share the power that his six side saws have, whatever their number, so
//! Mix means the same balance at any Unison and Unison 7 matches the JP-8000 exactly.
//!
//! ```text
//!   Unison 5, Supersaw:  offset  −0.110  −0.041    0    +0.041  +0.107
//!                        pan       L     ½L        C     ½R      R        (× width)
//! ```

/// The most oscillators in one voice's stack.
pub const MAX_UNISON: usize = 16;

/// Szabo Table 1: the JP-8000's seven frequency offsets, low to high.
pub const SZABO_OFFSETS: [f64; 7] = [
    -0.11002313,
    -0.06288439,
    -0.01952356,
    0.0,
    0.01991221,
    0.06216538,
    0.10745242,
];

/// Szabo's detune curve (p. 12): the knob position x in 0..1 to the detune amount.
/// Its coefficients alternate in sign up to 1.4·10⁵, so it is evaluated in f64 by
/// Horner's rule. detune(0) = 0.0030 (a trace of detune even at zero, as he measured)
/// and detune(1) ≈ 1.
pub fn detune(x: f64) -> f64 {
    const C: [f64; 12] = [
        0.0030115596,
        0.6717417634,
        -24.1878824391,
        404.2703938388,
        -3425.0836591318,
        17019.9518580080,
        -53046.9642751875,
        106649.6679158292,
        -138150.6761080548,
        111363.4808729368,
        -50818.8652045924,
        10028.7312891634,
    ];
    let x = x.clamp(0.0, 1.0);
    C.iter().rev().fold(0.0, |sum, c| sum * x + c)
}

/// The centre saw's level for Mix y (Szabo p. 15).
pub fn centre_gain(y: f64) -> f64 {
    -0.55366 * y.clamp(0.0, 1.0) + 0.99785
}

/// Each side saw's level for Mix y (Szabo p. 15).
pub fn side_gain(y: f64) -> f64 {
    let y = y.clamp(0.0, 1.0);
    -0.73764 * y * y + 1.2841 * y + 0.044372
}

/// Where oscillator `i` of `n` sits across the stack, −1 (lowest) to +1 (highest).
fn position(i: usize, n: usize) -> f64 {
    if n <= 1 {
        0.0
    } else {
        -1.0 + 2.0 * i as f64 / (n - 1) as f64
    }
}

/// Is oscillator `i` of `n` in the centre: the middle one, or the middle two when `n`
/// is even (they share the centre saw's level)?
fn is_centre(i: usize, n: usize) -> bool {
    if n % 2 == 1 {
        i == n / 2
    } else {
        i + 1 == n / 2 || i == n / 2
    }
}

/// How one voice's stack is laid out, for a given Unison, Osc Mode and Mix. The same
/// for every voice, so it is worked out once per control chunk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    pub count: usize,
    /// Frequency offsets per unit of detune.
    pub offsets: [f32; MAX_UNISON],
    /// Pan at full width, −1..1.
    pub pans: [f32; MAX_UNISON],
    /// Levels, normalised so the stack has the power of one oscillator (Mix changes the
    /// timbre, not the loudness).
    pub levels: [f32; MAX_UNISON],
    /// The smallest gap between two offsets: the slowest beat, for [`width`].
    pub closest_gap: f32,
}

impl Stack {
    /// `jp_spacing`: Szabo's uneven offsets (Supersaw) rather than even ones.
    pub fn new(count: usize, jp_spacing: bool, mix: f64) -> Self {
        let n = count.clamp(1, MAX_UNISON);
        let mut stack = Self {
            count: n,
            offsets: [0.0; MAX_UNISON],
            pans: [0.0; MAX_UNISON],
            levels: [0.0; MAX_UNISON],
            closest_gap: 0.0,
        };
        if n == 1 {
            stack.levels[0] = 1.0;
            return stack;
        }
        let (low, high) = (SZABO_OFFSETS[0], SZABO_OFFSETS[6]);
        let mut offsets = [0.0_f64; MAX_UNISON];
        for (i, offset) in offsets.iter_mut().enumerate().take(n) {
            let u = position(i, n);
            *offset = if jp_spacing {
                // Szabo's offsets sit at u = −1, −⅔, … +1; read between them.
                let k = (3.0 * (u + 1.0)).clamp(0.0, 6.0);
                let below = (k.floor() as usize).min(5);
                let t = k - below as f64;
                SZABO_OFFSETS[below] + t * (SZABO_OFFSETS[below + 1] - SZABO_OFFSETS[below])
            } else {
                low + (high - low) * 0.5 * (u + 1.0)
            };
        }

        // Power: the centre (one saw, or two sharing it) gets c², the sides share 6·s²
        // between them, as Szabo's six side saws have.
        let centres = if n % 2 == 1 { 1 } else { 2 };
        let sides = n - centres;
        let (c, s) = (centre_gain(mix), side_gain(mix));
        let side_power = if sides > 0 { 6.0 * s * s } else { 0.0 };
        let norm = (c * c + side_power).sqrt();
        for i in 0..n {
            stack.offsets[i] = offsets[i] as f32;
            stack.pans[i] = position(i, n) as f32;
            stack.levels[i] = if is_centre(i, n) {
                c / (centres as f64).sqrt() / norm
            } else {
                (side_power / sides as f64).sqrt() / norm
            } as f32;
        }
        stack.narrow_to(MAX_MONO_LOSS_DB);
        stack.closest_gap = (1..n)
            .map(|i| offsets[i] - offsets[i - 1])
            .fold(f64::INFINITY, f64::min) as f32;
        stack
    }
}

impl Stack {
    /// The loss, in dB, when the stack at full width is summed to mono: with the
    /// oscillators uncorrelated (detuned), each keeps (1 + cos(π/2·pan))/2 of its power.
    pub fn mono_loss_db(&self, pan_scale: f64) -> f64 {
        let kept: f64 = (0..self.count)
            .map(|i| {
                let power = (self.levels[i] as f64).powi(2);
                let pan = pan_scale * self.pans[i] as f64;
                power * 0.5 * (1.0 + (core::f64::consts::FRAC_PI_2 * pan).cos())
            })
            .sum();
        -10.0 * kept.log10()
    }

    /// Pulls the pans in until the mono loss is at most `limit` dB.
    fn narrow_to(&mut self, limit: f64) {
        if self.mono_loss_db(1.0) <= limit {
            return;
        }
        // The loss rises with the scale, so halve the interval until it is found.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let mid = 0.5 * (low + high);
            if self.mono_loss_db(mid) <= limit {
                low = mid;
            } else {
                high = mid;
            }
        }
        for pan in self.pans.iter_mut() {
            *pan *= low as f32;
        }
    }
}

/// The most a stack may lose in a mono sum at full Spread, in dB, before the chorus.
/// Most stacks are well under it (Unison 5 at the default Mix: 1.25 dB). Unison 2 is
/// one saw hard left and one hard right, 3 dB; Unison 3 and 4 at high Mix put most of
/// the power at the edges, up to 2.7 dB. Those get narrower pans, so with the chorus's
/// own loss on top every stack stays inside the 3 dB budget.
pub const MAX_MONO_LOSS_DB: f64 = 1.5;

/// How fast the closest pair must beat for the stack to take its full width.
///
/// Oscillators that barely beat keep the same phase relation for seconds. Panned
/// apart, they then cancel in a mono sum wherever their phases happen to oppose: a hole
/// that stays put (a one-off prototype, not kept, measured holes up to 23 dB deep in
/// one band near detune 0 with plain equal-power panning). Once the closest pair beats
/// at 2 Hz or more, every relation turns over within the half second a stab or a chord
/// lasts. Below that, the width shrinks in proportion, down to mono at unison. This is
/// not in the JP-8000.
pub const FULL_WIDTH_BEAT_HZ: f64 = 2.0;

/// The stereo width to use, 0..1, for Spread `spread` at pitch `f0`, Detune knob `x`
/// and a stack whose closest offsets are `closest_gap` apart.
pub fn width(f0: f64, x: f64, spread: f64, closest_gap: f64) -> f64 {
    let beat = f0 * closest_gap * detune(x);
    spread.clamp(0.0, 1.0) * (beat / FULL_WIDTH_BEAT_HZ).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A check on the transcription: the published fit rises everywhere on 0..1 except
    /// one ripple of its own, a 1.2 % dip between x = 0.032 and 0.046 (0.00991 to
    /// 0.00979). A wrong digit in any coefficient would break this shape.
    #[test]
    fn the_transcribed_curve_has_szabos_end_points_and_shape() {
        assert!((detune(0.0) - 0.0030115596).abs() < 1e-12);
        assert!((detune(1.0) - 1.0).abs() < 1e-3, "{}", detune(1.0));
        let mut highest = detune(0.0);
        for i in 1..=1000 {
            let x = i as f64 / 1000.0;
            let d = detune(x);
            if (0.032..=0.046).contains(&x) {
                assert!(d > 0.985 * highest, "dip deeper than the fit's own at {x}");
            } else if x > 0.06 || x < 0.032 {
                assert!(d > highest, "not rising at {x}");
            }
            highest = highest.max(d);
        }
    }

    #[test]
    fn the_mix_curves_cross_near_three_quarters() {
        // Szabo p. 15: centre and side levels are equal near Mix = 0.75.
        let crossing = (0..=1000)
            .map(|i| i as f64 / 1000.0)
            .min_by(|a, b| {
                (centre_gain(*a) - side_gain(*a))
                    .abs()
                    .total_cmp(&(centre_gain(*b) - side_gain(*b)).abs())
            })
            .unwrap();
        assert!((crossing - 0.75).abs() < 0.03, "{crossing}");
    }

    #[test]
    fn unison_7_is_szabos_jp_8000() {
        for mix in [0.0, 0.55, 1.0] {
            let stack = Stack::new(7, true, mix);
            for (o, szabo) in stack.offsets.iter().zip(SZABO_OFFSETS) {
                assert!((*o as f64 - szabo).abs() < 1e-7);
            }
            let ratio = stack.levels[0] / stack.levels[3];
            let expected = side_gain(mix) / centre_gain(mix);
            assert!(
                (ratio as f64 - expected).abs() < 1e-5,
                "{ratio} vs {expected}"
            );
        }
    }

    #[test]
    fn every_stack_has_the_power_of_one_oscillator_and_spans_szabos_range() {
        for jp in [true, false] {
            for n in 1..=MAX_UNISON {
                for mix in [0.0, 0.3, 0.55, 1.0] {
                    let stack = Stack::new(n, jp, mix);
                    let power: f32 = stack.levels[..n].iter().map(|l| l * l).sum();
                    assert!((power - 1.0).abs() < 1e-5, "n {n} power {power}");
                    if n > 1 {
                        assert!((stack.offsets[0] as f64 - SZABO_OFFSETS[0]).abs() < 1e-7);
                        assert!((stack.offsets[n - 1] as f64 - SZABO_OFFSETS[6]).abs() < 1e-7);
                        assert!(stack.closest_gap > 0.0);
                        assert_eq!(stack.pans[0], -stack.pans[n - 1]);
                        assert!(stack.mono_loss_db(1.0) <= MAX_MONO_LOSS_DB + 1e-6);
                    }
                }
            }
        }
    }
}
