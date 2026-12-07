//! Warmth: gentle tape-like saturation that doesn't alias or dull the top.
//!
//! ```text
//!  x ─ 2× up ─ pre-emphasis ─ tanh ADAA (drive, bias) ─ 2× down ─ DC block ─ y
//! ```
//!
//! - **tanh with first-order ADAA** (`nxs_dsp::TanhAdaa`): the mean of tanh over each
//!   sample interval instead of its value at one instant, which suppresses the
//!   harmonics that would fold back.
//! - **2× oversampling**: harmonics up to 48 kHz (at 48 kHz) are removed by the
//!   decimator instead of folding. ADAA handles the higher ones.
//! - **Pre-emphasis**: in its linear region ADAA averages neighbouring samples, a
//!   cos(ω/2) low-pass (−2 dB at 20 kHz even at 2×). A 5-tap linear-phase FIR fitted
//!   by least squares to 1/cos(ω/2) over the audio band cancels it, so with little
//!   drive the stage is flat to within hundredths of a dB.
//! - **Bias**: a small offset before the curve makes it asymmetric, which adds the
//!   even harmonics people call "warm". The offset's own output (tanh of the bias)
//!   is subtracted and a 2 Hz high-pass removes what is left of the DC.
//! - **Unity small-signal gain**: the output is divided by the curve's slope at the
//!   bias point times the drive, so turning Warmth up adds colour, not level.
//! - **Exactly off at 0**: at 0% the stage crossfades (50 ms) to a plain 40-sample
//!   delay, so a neutral setting is bit-transparent rather than "flat to 0.1 dB".
//!   Faded out, the stage sleeps (costs nothing); turned up again it restarts from
//!   silence and fades in [`WARMUP`] samples (2.7 ms at 48 kHz) later, once filled.
//!
//! Latency: 38.5 samples (halfbands) + 1 (FIR) + 0.25 (ADAA) = 39.75 samples; the
//! bypass delay is the nearest whole number, 40. During the crossfade the two
//! differ by a quarter sample, a dip of at most 0.5 dB at 20 kHz for 50 ms.

use nxs_dsp::halfband::{Decimator, Interpolator};
use nxs_dsp::{Smoothed, TanhAdaa};

/// Integer latency the rest of the plugin aligns to (39.75 rounded). It lives in
/// `nxs-dsp`, so Marjaryasana's Final Cat Pro setting reads the same number.
pub const LATENCY: usize = nxs_dsp::latency::final_cat_pro::WARMTH;
const SMOOTHING_SECONDS: f32 = 0.05;

/// Symmetric 5-tap FIR [h2, h1, h0, h1, h2] at 2× the sample rate whose response
/// times cos(ω/2) is flat up to `top` Hz (least squares over 400 points).
pub fn pre_emphasis(sample_rate: f64, top: f64) -> [f32; 3] {
    let rate = 2.0 * sample_rate;
    // Normal equations for h0 + 2·h1·cos ω + 2·h2·cos 2ω ≈ 1/cos(ω/2).
    let mut m = [[0.0_f64; 3]; 3];
    let mut v = [0.0_f64; 3];
    for i in 0..400 {
        let w = 2.0 * std::f64::consts::PI * (top * i as f64 / 399.0) / rate;
        let basis = [1.0, 2.0 * w.cos(), 2.0 * (2.0 * w).cos()];
        let target = 1.0 / (w / 2.0).cos();
        for r in 0..3 {
            for c in 0..3 {
                m[r][c] += basis[r] * basis[c];
            }
            v[r] += basis[r] * target;
        }
    }
    // Cramer's rule is plenty for 3×3.
    let det = |a: [[f64; 3]; 3]| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let d = det(m);
    let mut h = [0.0_f32; 3];
    for (k, out) in h.iter_mut().enumerate() {
        let mut mk = m;
        for r in 0..3 {
            mk[r][k] = v[r];
        }
        *out = (det(mk) / d) as f32;
    }
    h
}

#[derive(Clone, Debug)]
struct Channel {
    up: Interpolator,
    down: Decimator,
    fir: [f32; 5],
    adaa: TanhAdaa,
    dc_x: f32,
    dc_y: f32,
}

impl Channel {
    fn new() -> Self {
        Self {
            up: Interpolator::new(),
            down: Decimator::new(),
            fir: [0.0; 5],
            adaa: TanhAdaa::default(),
            dc_x: 0.0,
            dc_y: 0.0,
        }
    }

    fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
        self.fir = [0.0; 5];
        self.adaa = TanhAdaa::default();
        self.dc_x = 0.0;
        self.dc_y = 0.0;
    }
}

/// The curve for one amount: drive and bias in front of tanh, and what makes the
/// stage unity-gain with no DC around the bias point.
#[derive(Clone, Copy, Debug)]
struct Shape {
    drive: f32,
    bias: f32,
    /// tanh(bias), subtracted so silence stays silent.
    offset: f32,
    /// 1 / (drive · tanh'(bias)).
    norm: f32,
}

impl Shape {
    /// Drive (linear) and bias for an amount: −20 dB of drive at 0 (the curve is
    /// then linear to within 0.01 dB at full scale) up to +12 dB at 1.
    fn of(amount: f32) -> Self {
        let drive = 10f32.powf((-20.0 + 32.0 * amount) / 20.0);
        let bias = 0.2 * amount;
        let offset = bias.tanh();
        let slope = 1.0 - offset * offset; // tanh' at the bias point
        Self {
            drive,
            bias,
            offset,
            norm: 1.0 / (drive * slope),
        }
    }
}

/// Samples a woken stage runs before it fades in. By then its halfbands and FIR
/// have filled (about 80 samples) and it plays what a stage that never slept would,
/// but for the 2 Hz DC blocker's state.
pub const WARMUP: usize = 128;

pub struct Warmth {
    channels: [Channel; 2],
    h: [f32; 3],
    amount: Smoothed,
    /// The curve for the amount `shape_for`, worked out again only when the amount
    /// moves: otherwise a powf and a tanh every sample.
    shape: Shape,
    shape_for: f32,
    dc_coefficient: f32,
    /// 1 while Warmth is above 0, gliding to 0 (the plain delay) when it reaches 0.
    engaged: Smoothed,
    delay: [[f32; LATENCY]; 2],
    delay_pos: usize,
    /// Faded out and staying out: the oversampled stage doesn't run at all. At 0 %
    /// it would cost most of the plugin's CPU for a signal nobody hears.
    asleep: bool,
    /// Samples left to warm up after waking ([`WARMUP`]).
    warmup: usize,
    /// For tests: never sleep, to compare against.
    insomniac: bool,
}

impl Warmth {
    pub fn new(sample_rate: f32, amount: f32) -> Self {
        let top = (20000.0_f64).min(0.45 * sample_rate as f64);
        let engaged = if amount > 0.0 { 1.0 } else { 0.0 };
        Self {
            channels: [Channel::new(), Channel::new()],
            h: pre_emphasis(sample_rate as f64, top),
            amount: Smoothed::new(amount, SMOOTHING_SECONDS, sample_rate),
            shape: Shape::of(amount),
            shape_for: f32::NAN,
            dc_coefficient: (-2.0 * std::f32::consts::PI * 2.0 / sample_rate).exp(),
            engaged: Smoothed::new(engaged, SMOOTHING_SECONDS / 3.0, sample_rate),
            delay: [[0.0; LATENCY]; 2],
            delay_pos: 0,
            asleep: engaged == 0.0,
            warmup: 0,
            insomniac: false,
        }
    }

    /// A stage that keeps running at 0 %, as it did before it learned to sleep. For
    /// tests that measure what sleeping changes.
    #[doc(hidden)]
    pub fn insomniac(sample_rate: f32, amount: f32) -> Self {
        Self {
            asleep: false,
            insomniac: true,
            ..Self::new(sample_rate, amount)
        }
    }

    /// Amount 0..1.
    pub fn set_amount(&mut self, amount: f32) {
        let amount = amount.clamp(0.0, 1.0);
        self.amount.set_target(amount);
        self.engaged
            .set_target(if amount > 0.0 { 1.0 } else { 0.0 });
    }

    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> (f32, f32) {
        // The plain delay: the input LATENCY samples back.
        let delayed = [self.delay[0][self.delay_pos], self.delay[1][self.delay_pos]];
        self.delay[0][self.delay_pos] = left;
        self.delay[1][self.delay_pos] = right;
        self.delay_pos = (self.delay_pos + 1) % LATENCY;

        if self.asleep {
            if self.engaged.target() == 0.0 {
                self.amount.tick();
                return (delayed[0], delayed[1]);
            }
            // Woken: start the stage from silence and hold both glides until it has
            // filled, so it fades in as an awake stage would, a few ms later.
            self.asleep = false;
            self.warmup = WARMUP;
            for c in &mut self.channels {
                c.reset();
            }
        }
        let (amount, engaged) = if self.warmup > 0 {
            self.warmup -= 1;
            (self.amount.value(), self.engaged.value())
        } else {
            (self.amount.tick(), self.engaged.tick())
        };
        let out = self.stage(left, right, amount);
        if engaged == 0.0 {
            if !self.insomniac && self.warmup == 0 && self.engaged.target() == 0.0 {
                self.asleep = true;
            }
            return (delayed[0], delayed[1]);
        }
        let mix = |wet: f32, dry: f32| dry + engaged * (wet - dry);
        (mix(out[0], delayed[0]), mix(out[1], delayed[1]))
    }

    /// The oversampled saturation of one stereo sample.
    #[inline]
    fn stage(&mut self, left: f32, right: f32, amount: f32) -> [f32; 2] {
        if amount != self.shape_for {
            self.shape_for = amount;
            self.shape = Shape::of(amount);
        }
        let Shape {
            drive,
            bias,
            offset,
            norm,
        } = self.shape;
        let h = self.h;
        let dc = self.dc_coefficient;
        let mut out = [left, right];
        for (channel, sample) in self.channels.iter_mut().zip(out.iter_mut()) {
            let (a, b) = channel.up.process(*sample);
            let mut high = [0.0_f32; 2];
            for (x, y) in [a, b].into_iter().zip(high.iter_mut()) {
                let fir = &mut channel.fir;
                fir.copy_within(0..4, 1);
                fir[0] = x;
                let emphasised =
                    h[0] * fir[2] + h[1] * (fir[1] + fir[3]) + h[2] * (fir[0] + fir[4]);
                *y = (channel.adaa.tick(drive * emphasised + bias) - offset) * norm;
            }
            let y = channel.down.process(high[0], high[1]);
            // One-pole DC blocker: y[n] = x[n] − x[n−1] + R·y[n−1]. In silence its
            // state decays for ever; it stops at 1e-15 (−300 dBFS) instead of
            // crawling through the slow denormal range.
            let blocked = y - channel.dc_x + dc * channel.dc_y;
            channel.dc_x = y;
            channel.dc_y = if blocked.abs() < 1e-15 { 0.0 } else { blocked };
            *sample = blocked;
        }
        out
    }

    /// As a fresh stage at the current amount.
    pub fn reset(&mut self) {
        for c in &mut self.channels {
            c.reset();
        }
        self.delay = [[0.0; LATENCY]; 2];
        self.delay_pos = 0;
        self.amount.settle();
        self.engaged.settle();
        self.shape_for = f32::NAN;
        self.asleep = !self.insomniac && self.engaged.value() == 0.0;
        self.warmup = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pre_emphasis_cancels_the_adaa_average_in_the_audio_band() {
        for rate in [44100.0, 48000.0, 96000.0] {
            let top = (20000.0_f64).min(0.45 * rate);
            let h = pre_emphasis(rate, top);
            let mut worst: f64 = 0.0;
            for i in 0..=200 {
                let f = 20.0 + (top - 20.0) * i as f64 / 200.0;
                let w = 2.0 * std::f64::consts::PI * f / (2.0 * rate);
                let fir =
                    h[0] as f64 + 2.0 * h[1] as f64 * w.cos() + 2.0 * h[2] as f64 * (2.0 * w).cos();
                worst = worst.max((20.0 * (fir * (w / 2.0).cos()).log10()).abs());
            }
            assert!(worst < 0.03, "{rate} Hz: {worst} dB");
        }
    }

    #[test]
    fn at_zero_it_is_a_plain_delay_of_its_latency() {
        let mut w = Warmth::new(48000.0, 0.0);
        let x: Vec<f32> = (0..4800).map(|n| (n as f32 * 0.37).sin()).collect();
        for (n, &v) in x.iter().enumerate() {
            let (l, r) = w.tick(v, -v);
            let expected = if n >= LATENCY { x[n - LATENCY] } else { 0.0 };
            assert_eq!((l, r), (expected, -expected));
        }
    }

    #[test]
    fn waking_from_sleep_fades_in_like_a_stage_that_never_slept() {
        // Both sit at 0 % on a sine, then go to 50 %. The sleeper wakes, warms up
        // and fades in WARMUP samples late; so the insomniac is turned up that much
        // later, and the two fade-ins line up. What is left is the restarted DC
        // blocker's state: a slow offset, faded in with the stage. A click would be
        // a jump from one sample to the next in the difference.
        let rate = 48000.0;
        let x =
            |n: usize| 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * n as f64 / rate).sin() as f32;
        let turn_up = 72000; // 1.5 s: long asleep, the amount glide long over
        let mut sleeper = Warmth::new(rate as f32, 0.0);
        let mut insomniac = Warmth::insomniac(rate as f32, 0.0);
        let (mut worst, mut worst_step, mut previous) = (0.0_f32, 0.0_f32, 0.0_f32);
        for n in 0..turn_up + 48000 {
            if n == turn_up {
                sleeper.set_amount(0.5);
            }
            if n == turn_up + WARMUP {
                insomniac.set_amount(0.5);
            }
            let (a, _) = sleeper.tick(x(n), x(n));
            let (b, _) = insomniac.tick(x(n), x(n));
            let d = a - b;
            worst = worst.max(d.abs());
            worst_step = worst_step.max((d - previous).abs());
            previous = d;
        }
        println!("waking: difference up to {worst:e}, sample to sample {worst_step:e} (sine 0.5)");
        // Measured 5.6e-4 (−59 dB re the sine) and 1.3e-6 (−112 dB); limits rounded up.
        assert!(worst < 1e-3, "{worst}");
        assert!(worst_step < 5e-6, "{worst_step}");
    }

    #[test]
    fn engaged_it_is_the_same_delay_to_within_a_quarter_sample() {
        // A sine through the oversampled path lines up with the plain delay.
        let mut w = Warmth::new(48000.0, 0.0);
        w.set_amount(1e-6); // engaged, but no audible drive
        // 1 kHz: high enough that the 2 Hz DC blocker turns the phase by only 0.002 rad.
        let f = 1000.0 / 48000.0;
        let x = |t: f64| (2.0 * std::f64::consts::PI * f * t).sin() as f32 * 0.5;
        let mut worst = 0.0_f32;
        for n in 0..48000 {
            let (y, _) = w.tick(x(n as f64), 0.0);
            if n > 24000 {
                worst = worst.max((y - x(n as f64 - 39.75)).abs());
            }
        }
        assert!(worst < 2e-3, "{worst}");
    }
}
