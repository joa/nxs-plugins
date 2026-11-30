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
//!
//! Latency: 38.5 samples (halfbands) + 1 (FIR) + 0.25 (ADAA) = 39.75 samples; the
//! bypass delay is the nearest whole number, 40. During the crossfade the two
//! differ by a quarter sample, a dip of at most 0.5 dB at 20 kHz for 50 ms.

use nxs_dsp::halfband::{Decimator, Interpolator};
use nxs_dsp::{Smoothed, TanhAdaa};

/// Integer latency the rest of the plugin aligns to (39.75 rounded).
pub const LATENCY: usize = 40;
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
}

pub struct Warmth {
    channels: [Channel; 2],
    h: [f32; 3],
    amount: Smoothed,
    dc_coefficient: f32,
    /// 1 while Warmth is above 0, gliding to 0 (the plain delay) when it reaches 0.
    engaged: Smoothed,
    delay: [[f32; LATENCY]; 2],
    delay_pos: usize,
}

impl Warmth {
    pub fn new(sample_rate: f32, amount: f32) -> Self {
        let top = (20000.0_f64).min(0.45 * sample_rate as f64);
        Self {
            channels: [Channel::new(), Channel::new()],
            h: pre_emphasis(sample_rate as f64, top),
            amount: Smoothed::new(amount, SMOOTHING_SECONDS, sample_rate),
            dc_coefficient: (-2.0 * std::f32::consts::PI * 2.0 / sample_rate).exp(),
            engaged: Smoothed::new(
                if amount > 0.0 { 1.0 } else { 0.0 },
                SMOOTHING_SECONDS / 3.0,
                sample_rate,
            ),
            delay: [[0.0; LATENCY]; 2],
            delay_pos: 0,
        }
    }

    /// Amount 0..1.
    pub fn set_amount(&mut self, amount: f32) {
        let amount = amount.clamp(0.0, 1.0);
        self.amount.set_target(amount);
        self.engaged
            .set_target(if amount > 0.0 { 1.0 } else { 0.0 });
    }

    /// Drive (linear) and bias for an amount: −20 dB of drive at 0 (the curve is
    /// then linear to within 0.01 dB at full scale) up to +12 dB at 1.
    fn curve(amount: f32) -> (f32, f32) {
        let drive = 10f32.powf((-20.0 + 32.0 * amount) / 20.0);
        (drive, 0.2 * amount)
    }

    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> (f32, f32) {
        let (drive, bias) = Self::curve(self.amount.tick());
        let offset = bias.tanh();
        let slope = 1.0 - offset * offset; // tanh' at the bias point
        let norm = 1.0 / (drive * slope);
        let h = self.h;
        let dc = self.dc_coefficient;
        // The plain delay: the input LATENCY samples back.
        let delayed = [self.delay[0][self.delay_pos], self.delay[1][self.delay_pos]];
        self.delay[0][self.delay_pos] = left;
        self.delay[1][self.delay_pos] = right;
        self.delay_pos = (self.delay_pos + 1) % LATENCY;
        let engaged = self.engaged.tick();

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
            // One-pole DC blocker: y[n] = x[n] − x[n−1] + R·y[n−1].
            let blocked = y - channel.dc_x + dc * channel.dc_y;
            channel.dc_x = y;
            channel.dc_y = blocked;
            *sample = blocked;
        }
        if engaged == 0.0 {
            return (delayed[0], delayed[1]);
        }
        let mix = |wet: f32, dry: f32| dry + engaged * (wet - dry);
        (mix(out[0], delayed[0]), mix(out[1], delayed[1]))
    }

    pub fn reset(&mut self) {
        for c in &mut self.channels {
            *c = Channel::new();
        }
        self.delay = [[0.0; LATENCY]; 2];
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
