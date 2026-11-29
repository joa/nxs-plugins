//! The vocal tract: a Klatt cascade for voicing and breath, a parallel branch for
//! frication (Klatt 1980, "Software for a cascade/parallel formant synthesizer").
//!
//! ```text
//!  voiced + breath ─► [nasal pole–zero] ─► [F1] ─► [F2] ─► [F3] ─► [F4] ─► [F5] ─┐
//!                                                                              (+)─► out
//!  frication noise ─────────────────────► [band A] ─ × gain ─┬────────────────┘
//!                                         [band B] ─ × gain ─┘
//! ```
//!
//! In a cascade, each resonance has unity gain at DC and the formant amplitudes fall
//! out of the formant frequencies by themselves, as in a real tract; only frication,
//! which enters near the teeth rather than at the glottis, needs its own gains, so it
//! goes in parallel.
//!
//! Every filter is a TPT state-variable filter (see [`nxs_dsp::svf`]), which stays
//! stable when its coefficients change on every sample. Coefficients are computed every
//! [`CONTROL_BLOCK`] samples and ramped linearly in between, so formants glide smoothly
//! however fast the targets move.
//!
//! # Four filters per instruction
//!
//! The eight filters run as two four-lane SIMD vectors. A cascade is serial (F2 needs
//! F1's output), so the lanes are *pipelined*: on each sample, lane i works on the
//! sample that lane i−1 finished one sample earlier.
//!
//! ```text
//!           lane 0    lane 1   lane 2   lane 3
//!  vector A [nasal]   [F1]     [F2]     [F3]      ← input x[n], A's own outputs at n−1
//!  vector B [F4]      [F5]     [band A] [band B]  ← A's lane 3 at n−1, noise[n]
//! ```
//!
//! The voice comes out 5 samples (0.1 ms) late, which nobody can hear, and the tract
//! costs two vector filter steps per sample instead of eight scalar ones.

use nxs_dsp::SvfCoefficients;
use nxs_dsp::simd::F4;

/// Samples between coefficient updates (0.33 ms at 48 kHz).
pub const CONTROL_BLOCK: usize = 16;
/// Cascade formants, F1..F5.
pub const FORMANTS: usize = 5;
/// Frication bands.
pub const BANDS: usize = 2;
/// Samples the cascade's pipeline delays the voice by.
pub const LATENCY: usize = 5;

/// One static setting of the tract, in Hz and linear gains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TractSetting {
    pub formants: [f32; FORMANTS],
    pub bandwidths: [f32; FORMANTS],
    /// Nasal pole and zero (frequency, bandwidth). Equal for oral sounds, where they
    /// cancel exactly.
    pub nasal_pole: (f32, f32),
    pub nasal_zero: (f32, f32),
    /// Voicing and frication levels (linear).
    pub voicing: f32,
    pub frication: f32,
    /// Frication bands: (frequency, bandwidth, gain).
    pub bands: [(f32, f32, f32); BANDS],
}

/// A tract setting the way the voice smooths and blends it: every frequency and
/// bandwidth as a natural log (so moving between two vowels is a straight line in
/// log-frequency), every level linear.
///
/// `log` holds F1..F5, B1..B5, FNP, BNP, FNZ, BNZ, band A (Hz, bandwidth), band B
/// (Hz, bandwidth); `lin` holds voicing, frication, band A gain, band B gain.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogSetting {
    pub log: [f32; LOG_VALUES],
    pub lin: [f32; LIN_VALUES],
}

pub const LOG_VALUES: usize = 2 * FORMANTS + 8;
pub const LIN_VALUES: usize = 4;
/// Index of the first nasal value in [`LogSetting::log`].
pub const NASAL: usize = 2 * FORMANTS;
/// Index of the first frication band value in [`LogSetting::log`].
pub const BAND: usize = 2 * FORMANTS + 4;

impl LogSetting {
    /// Indices in `log` that are resonance frequencies (not bandwidths): F1..F5, the
    /// nasal pole and zero, and the two frication bands.
    pub const FREQUENCIES: [usize; 9] = [0, 1, 2, 3, 4, NASAL, NASAL + 2, BAND, BAND + 2];

    pub fn from_setting(t: &TractSetting) -> Self {
        let mut log = [0.0; LOG_VALUES];
        for i in 0..FORMANTS {
            log[i] = t.formants[i].ln();
            log[FORMANTS + i] = t.bandwidths[i].ln();
        }
        log[NASAL] = t.nasal_pole.0.ln();
        log[NASAL + 1] = t.nasal_pole.1.ln();
        log[NASAL + 2] = t.nasal_zero.0.ln();
        log[NASAL + 3] = t.nasal_zero.1.ln();
        for b in 0..BANDS {
            log[BAND + 2 * b] = t.bands[b].0.ln();
            log[BAND + 2 * b + 1] = t.bands[b].1.ln();
        }
        Self {
            log,
            lin: [t.voicing, t.frication, t.bands[0].2, t.bands[1].2],
        }
    }

    pub fn to_setting(&self) -> TractSetting {
        let e = |i: usize| self.log[i].exp();
        TractSetting {
            formants: [e(0), e(1), e(2), e(3), e(4)],
            bandwidths: [e(5), e(6), e(7), e(8), e(9)],
            nasal_pole: (e(NASAL), e(NASAL + 1)),
            nasal_zero: (e(NASAL + 2), e(NASAL + 3)),
            voicing: self.lin[0],
            frication: self.lin[1],
            bands: [
                (e(BAND), e(BAND + 1), self.lin[2]),
                (e(BAND + 2), e(BAND + 3), self.lin[3]),
            ],
        }
    }

    /// `t` = 0 gives `self`, 1 gives `other`; frequencies move in log.
    pub fn blend(&self, other: &Self, t: f32) -> Self {
        let mut out = *self;
        for (x, y) in out.log.iter_mut().zip(other.log) {
            *x += (y - *x) * t;
        }
        for (x, y) in out.lin.iter_mut().zip(other.lin) {
            *x += (y - *x) * t;
        }
        out
    }
}

/// The mean-square level a setting produces from a pulse whose harmonic powers are
/// `harmonic_power(k)`, at pitch `f0`, plus its frication. Computed from the filters'
/// exact responses: a TPT state-variable filter is the bilinear transform of its analog
/// prototype, so at frequency f its low-pass gain is
///
/// ```text
/// |H|² = g⁴ / ((g² − Ω²)² + k²·g²·Ω²),   Ω = tan(π·f/fs), g = tan(π·F/fs)
/// ```
///
/// Used to keep every vowel at every pitch equally loud (see `voice.rs`).
pub fn predicted_power(
    s: &TractSetting,
    f0: f32,
    sample_rate: f32,
    harmonic_power: impl Fn(usize) -> f32,
) -> f32 {
    let response = PowerResponse::new(s, f0, sample_rate);
    let voiced: f32 = response
        .gains()
        .iter()
        .enumerate()
        .map(|(k, g)| harmonic_power(k + 1) * g)
        .sum();
    response.total(voiced)
}

/// The parts of [`predicted_power`] that don't depend on the source: the tract's power
/// gain at each harmonic (up to 5 kHz, which carries the loudness) and the frication's
/// power. A voice keeps one per target, so a tenseness change only needs a dot product.
#[derive(Clone, Copy, Debug)]
pub struct PowerResponse {
    gains: [f32; nxs_dsp::glottal::HARMONICS],
    count: usize,
    voicing: f32,
    noise: f32,
}

impl PowerResponse {
    pub fn new(s: &TractSetting, f0: f32, sample_rate: f32) -> Self {
        let top = (0.45 * sample_rate).min(5000.0);
        let mut gains = [0.0; nxs_dsp::glottal::HARMONICS];
        let mut count = 0;
        for (k, gain) in gains.iter_mut().enumerate() {
            let f = (k + 1) as f32 * f0;
            if f > top {
                break;
            }
            *gain = response_power(s, f, sample_rate);
            count = k + 1;
        }
        // White noise in −1..1 has a mean square of 1/3; a unity-peak band-pass passes a
        // share of it of about (π/2)·bandwidth/(fs/2).
        let noise: f32 = s
            .bands
            .iter()
            .map(|&(_, bw, gain)| {
                gain * gain * (core::f32::consts::FRAC_PI_2 * bw / (0.5 * sample_rate)).min(1.0)
                    / 3.0
            })
            .sum();
        Self {
            gains,
            count,
            voicing: s.voicing,
            noise: s.frication * s.frication * noise,
        }
    }

    /// The tract's power gain at harmonics 1, 2, … (up to 5 kHz).
    pub fn gains(&self) -> &[f32] {
        &self.gains[..self.count]
    }

    /// Total power, given the voiced source's power through [`Self::gains`].
    pub fn total(&self, voiced: f32) -> f32 {
        self.voicing * self.voicing * voiced + self.noise
    }
}

/// The cascade's power gain |H(f)|² at `hz` for a setting (voicing path, without the
/// voicing level): the exact response of the TPT filters, which are the bilinear
/// transform of their analog prototypes.
pub fn response_power(s: &TractSetting, hz: f32, sample_rate: f32) -> f32 {
    let lp = |c: SvfCoefficients, omega2: f32| {
        let g2 = c.g * c.g;
        g2 * g2 / ((g2 - omega2) * (g2 - omega2) + c.k * c.k * g2 * omega2)
    };
    let omega = nxs_dsp::svf::fast_tan(core::f32::consts::PI * hz / sample_rate);
    let omega2 = omega * omega;
    let pole = SvfCoefficients::resonance(s.nasal_pole.0, s.nasal_pole.1, sample_rate);
    let zero = SvfCoefficients::resonance(s.nasal_zero.0, s.nasal_zero.1, sample_rate);
    // Pole–zero pair: the zero's |numerator|² over the pole's |denominator|², with the
    // pair's unity gain at DC.
    let nasal = lp(pole, omega2) / lp(zero, omega2);
    (0..FORMANTS)
        .map(|i| {
            lp(
                SvfCoefficients::resonance(s.formants[i], s.bandwidths[i], sample_rate),
                omega2,
            )
        })
        .product::<f32>()
        * nasal
}

/// A value and its per-sample step towards the next control point.
#[derive(Clone, Copy, Debug, Default)]
struct Ramp<T> {
    value: T,
    step: T,
}

impl Ramp<F4> {
    fn aim(&mut self, target: F4, first: bool) {
        if first {
            self.value = target;
            self.step = F4::splat(0.0);
        } else {
            self.step = (target - self.value) * F4::splat(1.0 / CONTROL_BLOCK as f32);
        }
    }

    #[inline(always)]
    fn advance(&mut self) -> F4 {
        self.value = self.value + self.step;
        self.value
    }
}

impl Ramp<f32> {
    fn aim(&mut self, target: f32, first: bool) {
        if first {
            self.value = target;
            self.step = 0.0;
        } else {
            self.step = (target - self.value) / CONTROL_BLOCK as f32;
        }
    }

    #[inline(always)]
    fn advance(&mut self) -> f32 {
        self.value += self.step;
        self.value
    }
}

/// Four state-variable filters side by side. Each lane's output is a mix of its
/// high-, band- and low-pass outputs: `mix_hp·hp + mix_bp·bp + mix_lp·lp`.
///
/// The update needs a1 = 1/(1 + g(g + k)), a2 = g·a1 and a3 = g·a2. They are computed
/// exactly at each control point and ramped linearly in between, which saves a
/// division per sample. The ramp is off the exact curve by about 1e-6 (relative),
/// three orders of magnitude inside the stability margin of the narrowest formant.
#[derive(Clone, Copy, Debug, Default)]
struct SvfBank {
    ic1: F4,
    ic2: F4,
    a1: Ramp<F4>,
    a2: Ramp<F4>,
    a3: Ramp<F4>,
    k: Ramp<F4>,
    mix_hp: Ramp<F4>,
    mix_bp: Ramp<F4>,
    mix_lp: F4,
}

impl SvfBank {
    /// Aims the coefficient ramps at `g` and `k` (per lane).
    fn aim(&mut self, g: [f32; 4], k: [f32; 4], first: bool) {
        let a1 = [0, 1, 2, 3].map(|i| 1.0 / (1.0 + g[i] * (g[i] + k[i])));
        let a2 = [0, 1, 2, 3].map(|i| g[i] * a1[i]);
        let a3 = [0, 1, 2, 3].map(|i| g[i] * a2[i]);
        self.a1.aim(a1.into(), first);
        self.a2.aim(a2.into(), first);
        self.a3.aim(a3.into(), first);
        self.k.aim(k.into(), first);
    }

    #[inline(always)]
    fn tick(&mut self, x: F4) -> F4 {
        let a1 = self.a1.advance();
        let a2 = self.a2.advance();
        let a3 = self.a3.advance();
        let k = self.k.advance();
        let two = F4::splat(2.0);
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = two * v1 - self.ic1;
        self.ic2 = two * v2 - self.ic2;
        let hp = x - k * v1 - v2;
        self.mix_hp.advance() * hp + self.mix_bp.advance() * v1 + self.mix_lp * v2
    }

    fn flush(&mut self) {
        let tiny = |v: F4| F4::from(v.to_array().map(|x| if x.abs() < 1e-20 { 0.0 } else { x }));
        self.ic1 = tiny(self.ic1);
        self.ic2 = tiny(self.ic2);
    }
}

/// The filters of one voice.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tract {
    /// Lanes: nasal pole–zero, F1, F2, F3.
    a: SvfBank,
    /// Lanes: F4, F5, frication band A, frication band B.
    b: SvfBank,
    /// Each bank's outputs from the previous sample (the pipeline registers).
    out_a: F4,
    out_b: F4,
    voicing: Ramp<f32>,
    frication: Ramp<f32>,
    primed: bool,
}

impl Tract {
    /// Sets where the coming control block should end up.
    pub fn target(&mut self, s: &TractSetting, sample_rate: f32) {
        let first = !self.primed;
        self.primed = true;
        let c = |hz: f32, bw: f32| SvfCoefficients::resonance(hz, bw, sample_rate);

        let pole = c(s.nasal_pole.0, s.nasal_pole.1);
        let zero = c(s.nasal_zero.0, s.nasal_zero.1);
        let [f1, f2, f3, f4, f5] = [0, 1, 2, 3, 4].map(|i| c(s.formants[i], s.bandwidths[i]));
        let [band_a, band_b] = [0, 1].map(|i| c(s.bands[i].0, s.bands[i].1));

        self.a.aim(
            [pole.g, f1.g, f2.g, f3.g],
            [pole.k, f1.k, f2.k, f3.k],
            first,
        );
        self.b.aim(
            [f4.g, f5.g, band_a.g, band_b.g],
            [f4.k, f5.k, band_a.k, band_b.k],
            first,
        );

        // Nasal pole–zero pair from the pole filter's outputs: r²·hp + kz·r·bp + lp with
        // r = ωp/ωz. For r = 1 and kz = kp this is exactly the input, since
        // hp + k·bp + lp = x: an oral sound passes untouched.
        let r = pole.g / zero.g;
        self.a.mix_hp.aim(F4::new(r * r, 0.0, 0.0, 0.0), first);
        self.a.mix_bp.aim(F4::new(zero.k * r, 0.0, 0.0, 0.0), first);
        self.a.mix_lp = F4::splat(1.0);
        // Formants use the low-pass output (unity gain at DC); the frication bands the
        // band-pass, scaled to unity gain at the centre (k·bp) times their gain.
        self.b.mix_hp.aim(F4::splat(0.0), first);
        self.b.mix_bp.aim(
            F4::new(0.0, 0.0, band_a.k * s.bands[0].2, band_b.k * s.bands[1].2),
            first,
        );
        self.b.mix_lp = F4::new(1.0, 1.0, 0.0, 0.0);

        self.voicing.aim(s.voicing, first);
        self.frication.aim(s.frication, first);
    }

    /// One sample: voiced source and breath into the cascade, frication noise into
    /// the parallel bands.
    #[inline]
    pub fn tick(&mut self, voiced: f32, breath: f32, frication_noise: f32) -> f32 {
        let x = voiced * self.voicing.advance() + breath;
        let noise = frication_noise * self.frication.advance();

        let previous_a = self.out_a;
        let [b0, _, _, _] = self.out_b.to_array();
        self.out_a = self.a.tick(previous_a.shift_in(x));
        self.out_b = self.b.tick(F4::new(previous_a.lane3(), b0, noise, noise));
        let [_, voice, band_a, band_b] = self.out_b.to_array();
        voice + band_a + band_b
    }

    /// Stops every ramp where it is. Call on the control tick after the last
    /// [`Tract::target`] of a settled setting, so the values stay exactly put.
    pub fn hold(&mut self) {
        for bank in [&mut self.a, &mut self.b] {
            for ramp in [
                &mut bank.a1,
                &mut bank.a2,
                &mut bank.a3,
                &mut bank.k,
                &mut bank.mix_hp,
                &mut bank.mix_bp,
            ] {
                ramp.step = F4::splat(0.0);
            }
        }
        self.voicing.step = 0.0;
        self.frication.step = 0.0;
    }

    /// True while frication noise is (still) fed in.
    pub fn fricating(&self) -> bool {
        self.frication.value > 1e-6 || self.frication.step > 0.0
    }

    /// Silences every filter.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// True while every filter state is a finite number.
    pub fn is_finite(&self) -> bool {
        [
            self.a.ic1, self.a.ic2, self.b.ic1, self.b.ic2, self.out_a, self.out_b,
        ]
        .iter()
        .all(|v| v.to_array().iter().all(|x| x.is_finite()))
    }

    /// Clears denormal-sized states (call once per block).
    pub fn flush(&mut self) {
        self.a.flush();
        self.b.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oral() -> TractSetting {
        TractSetting {
            formants: [700.0, 1200.0, 2500.0, 3500.0, 4500.0],
            bandwidths: [80.0, 90.0, 120.0, 200.0, 300.0],
            nasal_pole: (270.0, 100.0),
            nasal_zero: (270.0, 100.0),
            voicing: 1.0,
            frication: 0.0,
            bands: [(4000.0, 800.0, 0.0), (6000.0, 1000.0, 0.0)],
        }
    }

    fn run(setting: &TractSetting, input: impl Fn(usize) -> f32, n: usize) -> Vec<f32> {
        let mut t = Tract::default();
        (0..n)
            .map(|i| {
                if i % CONTROL_BLOCK == 0 {
                    t.target(setting, 48000.0);
                }
                t.tick(input(i), 0.0, 0.0)
            })
            .collect()
    }

    #[test]
    fn unity_gain_at_dc_with_the_nasal_pair_cancelled() {
        let out = run(&oral(), |_| 1.0, 48000);
        let settled = out[24000..].iter().sum::<f32>() / 24000.0;
        assert!((settled - 1.0).abs() < 1e-3, "{settled}");
    }

    #[test]
    fn predicted_power_matches_a_rendered_pulse_train() {
        // An impulse train has equal power at every harmonic: (2/T²)·… per harmonic for
        // unit impulses every T samples, i.e. 2/T² mean square each.
        let s = oral();
        let period = 200; // 240 Hz
        let out = run(&s, |i| if i % period == 0 { 1.0 } else { 0.0 }, 96000);
        let measured = out[48000..].iter().map(|y| y * y).sum::<f32>() / 48000.0;
        let p = 2.0 / (period * period) as f32;
        let predicted = predicted_power(&s, 48000.0 / period as f32, 48000.0, |_| p);
        // Harmonics above 64 are left out of the prediction; at 240 Hz they are F5's
        // skirt and above, a small share.
        assert!(
            (predicted / measured - 1.0).abs() < 0.05,
            "predicted {predicted}, measured {measured}"
        );
    }

    #[test]
    fn the_pipeline_delays_by_its_latency() {
        let out = run(&oral(), |i| if i == 0 { 1.0 } else { 0.0 }, 64);
        assert!(out[..LATENCY].iter().all(|&y| y == 0.0));
        assert!(out[LATENCY] != 0.0);
    }

    #[test]
    fn matches_a_plain_scalar_cascade() {
        use nxs_dsp::{Svf, SvfCoefficients};
        let s = oral();
        let impulse = |i: usize| if i == 0 { 1.0 } else { 0.0 };
        let simd = run(&s, impulse, 2000);
        let mut filters = [Svf::default(); FORMANTS];
        let scalar: Vec<f32> = (0..2000)
            .map(|i| {
                let mut x = impulse(i);
                for (k, f) in filters.iter_mut().enumerate() {
                    x = f.resonate(
                        x,
                        SvfCoefficients::resonance(s.formants[k], s.bandwidths[k], 48000.0),
                    );
                }
                x
            })
            .collect();
        for i in 0..2000 - LATENCY {
            assert!((simd[i + LATENCY] - scalar[i]).abs() < 1e-4, "sample {i}");
        }
    }
}
