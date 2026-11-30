//! What happens to the summed voices.
//!
//! ```text
//!  bus (2×) ─► console filters ─► Growl Drive ─► halfband ─► Crush ─► Downsample ─► Width
//!              [console]          [departure]                [departure]           [departure]
//! ```

use nxs_dsp::TanhAdaa;
use nxs_dsp::svf::{Svf, SvfCoefficients, fast_tan};

/// A first-order filter in its topology-preserving form: the analog one-pole,
/// bilinear-transformed with the cutoff prewarped, so −3 dB lands exactly on `hz`.
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    g: f32,
    s: f32,
}

impl OnePole {
    pub fn new(hz: f32, sample_rate: f32) -> Self {
        let t = fast_tan(core::f32::consts::PI * hz.min(0.45 * sample_rate) / sample_rate);
        Self {
            g: t / (1.0 + t),
            s: 0.0,
        }
    }

    /// (low-pass, high-pass) of one sample.
    #[inline]
    pub fn tick(&mut self, x: f32) -> (f32, f32) {
        let v = (x - self.s) * self.g;
        let lp = v + self.s;
        self.s = lp + v;
        if self.s.abs() < 1e-20 {
            self.s = 0.0;
        }
        (lp, x - lp)
    }

    pub fn reset(&mut self) {
        self.s = 0.0;
    }
}

/// The console's output stage [Mixer: <https://www.nesdev.org/wiki/APU_Mixer>].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConsoleFilter {
    Off,
    /// First-order high-pass at 37 Hz: all the Famicom specifies (its RF stage is
    /// uncharacterised and not modelled).
    Famicom,
    /// First-order high-pass at 90 Hz and first-order low-pass at 14 kHz. Older
    /// revisions of the page added a 440 Hz high-pass; it was withdrawn as wrong in
    /// October 2026 and isn't here.
    Nes,
}

impl ConsoleFilter {
    pub fn from_param(value: f32) -> Self {
        match value.round() as i32 {
            0 => Self::Off,
            2 => Self::Nes,
            _ => Self::Famicom,
        }
    }
}

/// The console filters for both channels.
pub struct ConsoleOutput {
    famicom: [OnePole; 2],
    nes_high: [OnePole; 2],
    nes_low: [OnePole; 2],
}

impl ConsoleOutput {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            famicom: [OnePole::new(37.0, sample_rate); 2],
            nes_high: [OnePole::new(90.0, sample_rate); 2],
            nes_low: [OnePole::new(14_000.0, sample_rate); 2],
        }
    }

    #[inline]
    pub fn tick(&mut self, mode: ConsoleFilter, ch: usize, x: f32) -> f32 {
        match mode {
            ConsoleFilter::Off => x,
            ConsoleFilter::Famicom => self.famicom[ch].tick(x).1,
            ConsoleFilter::Nes => {
                let high = self.nes_high[ch].tick(x).1;
                self.nes_low[ch].tick(high).0
            }
        }
    }

    pub fn reset(&mut self) {
        for f in self
            .famicom
            .iter_mut()
            .chain(self.nes_high.iter_mut())
            .chain(self.nes_low.iter_mut())
        {
            f.reset();
        }
    }
}

/// Growl Drive (departure): an asymmetric tanh. The bias shifts the curve, so the
/// positive and negative halves clip differently. That adds even harmonics, the
/// growl.
///
/// ```text
///   y = tanh(g·x + b) − tanh(b)      (0 in, 0 out; b > 0 squashes the top first)
/// ```
///
/// tanh is evaluated with first-order antiderivative anti-aliasing ([`TanhAdaa`]), at
/// twice the host rate, before the halfband. The bias leaves a DC offset on loud
/// signals, which a 10 Hz high-pass removes.
pub struct Drive {
    shaper: [TanhAdaa; 2],
    dc: [OnePole; 2],
    /// The shaper has seen an input (its antiderivative needs a previous value).
    primed: [bool; 2],
}

impl Drive {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            shaper: [TanhAdaa::default(); 2],
            dc: [OnePole::new(10.0, sample_rate); 2],
            primed: [false; 2],
        }
    }

    /// Gain into the curve, bias, and how much of the driven signal to use, for the
    /// Drive (0..1) and Bias (0..1) knobs.
    pub fn settings(drive: f32, bias: f32) -> (f32, f32, f32) {
        let drive = drive.clamp(0.0, 1.0);
        (
            nxs_dsp::db_to_gain(36.0 * drive),
            0.9 * bias.clamp(0.0, 1.0),
            (4.0 * drive).min(1.0),
        )
    }

    /// One sample. At `wet` 0 the input passes untouched (the shaper only follows it,
    /// so switching on can't jump).
    #[inline]
    pub fn tick(&mut self, ch: usize, x: f32, gain: f32, bias: f32, wet: f32) -> f32 {
        if !self.primed[ch] {
            self.shaper[ch].follow(gain * x + bias);
            self.primed[ch] = true;
        }
        if wet <= 0.0 {
            self.shaper[ch].follow(gain * x + bias);
            self.dc[ch].tick(0.0);
            return x;
        }
        let y = (self.shaper[ch].tick(gain * x + bias) - bias.tanh()) / gain.sqrt();
        let y = self.dc[ch].tick(y).1;
        x + (y - x) * wet
    }

    pub fn reset(&mut self) {
        for ch in 0..2 {
            self.shaper[ch].reset();
            self.dc[ch].reset();
            self.primed[ch] = false;
        }
    }
}

/// Bitcrush and sample-and-hold downsampling (departure): deliberate quantisation and
/// aliasing, after the band-limited chain. 16 bits and 1× are off.
#[derive(Clone, Copy, Debug, Default)]
pub struct Crush {
    held: [f32; 2],
    count: u32,
}

impl Crush {
    #[inline]
    pub fn tick(&mut self, x: [f32; 2], bits: u32, factor: u32) -> [f32; 2] {
        let quantised = if bits >= 16 {
            x
        } else {
            let levels = (1u32 << (bits.max(2) - 1)) as f32;
            x.map(|v| (v * levels).round() / levels)
        };
        if factor <= 1 {
            self.count = 0;
            return quantised;
        }
        if self.count == 0 {
            self.held = quantised;
        }
        self.count = (self.count + 1) % factor;
        self.held
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Width (departure): mid/side, the side scaled, and high-passed first so the low end
/// stays mono. The high-pass is fourth order (two Butterworth sections): at half the
/// Mono Below frequency the side is 24 dB down, at a quarter 48 dB.
pub struct Width {
    side: [Svf; 2],
    coefficients: SvfCoefficients,
    hz: f32,
    sample_rate: f32,
}

impl Width {
    pub fn new(sample_rate: f32) -> Self {
        let mut w = Self {
            side: [Svf::default(); 2],
            coefficients: SvfCoefficients { g: 0.0, k: 1.0 },
            hz: 0.0,
            sample_rate,
        };
        w.set_corner(120.0);
        w
    }

    pub fn set_corner(&mut self, hz: f32) {
        if hz != self.hz {
            self.hz = hz;
            self.coefficients = SvfCoefficients {
                g: fast_tan(core::f32::consts::PI * hz / self.sample_rate),
                k: core::f32::consts::SQRT_2,
            };
        }
    }

    #[inline]
    pub fn tick(&mut self, l: f32, r: f32, width: f32) -> (f32, f32) {
        let mid = 0.5 * (l + r);
        let side = 0.5 * (l - r);
        let side = self.side[0].tick(side, self.coefficients).hp;
        let side = self.side[1].tick(side, self.coefficients).hp * width;
        (mid + side, mid - side)
    }

    pub fn flush(&mut self) {
        for s in self.side.iter_mut() {
            s.flush();
        }
    }

    pub fn reset(&mut self) {
        for s in self.side.iter_mut() {
            s.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_at(mut filter: impl FnMut(f32, usize) -> f32, hz: f32, rate: f32) -> f32 {
        let (mut peak, n) = (0.0_f32, (rate * 2.0) as usize);
        for i in 0..n {
            let y = filter(
                (2.0 * core::f32::consts::PI * hz * i as f32 / rate).sin(),
                i,
            );
            if i > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * peak.log10()
    }

    #[test]
    fn one_poles_are_3_db_down_at_their_corner() {
        let rate = 96_000.0;
        let mut lp = OnePole::new(14_000.0, rate);
        let db = gain_at(|x, _| lp.tick(x).0, 14_000.0, rate);
        assert!((db + 3.01).abs() < 0.1, "{db}");
        let mut hp = OnePole::new(37.0, rate);
        let db = gain_at(|x, _| hp.tick(x).1, 37.0, rate);
        assert!((db + 3.01).abs() < 0.1, "{db}");
    }

    #[test]
    fn drive_is_silent_for_silence_and_bounded() {
        let mut d = Drive::new(96_000.0);
        let (g, b, w) = Drive::settings(1.0, 1.0);
        for _ in 0..1000 {
            assert_eq!(d.tick(0, 0.0, g, b, w), 0.0);
        }
        for i in 0..96_000 {
            let y = d.tick(0, 4.0 * (i as f32 * 0.01).sin(), g, b, w);
            assert!(y.is_finite() && y.abs() < 4.0);
        }
    }

    #[test]
    fn crush_quantises_and_holds() {
        let mut c = Crush::default();
        assert_eq!(c.tick([0.3, -0.3], 2, 1), [0.5, -0.5]);
        assert_eq!(c.tick([0.3, 0.1], 16, 1), [0.3, 0.1]);
        let mut c = Crush::default();
        let held: Vec<f32> = (0..6).map(|i| c.tick([i as f32, 0.0], 16, 3)[0]).collect();
        assert_eq!(held, [0.0, 0.0, 0.0, 3.0, 3.0, 3.0]);
    }

    #[test]
    fn width_keeps_mono_mono_and_the_low_side_out() {
        let rate = 48_000.0;
        let mut w = Width::new(rate);
        for i in 0..1000 {
            let x = (i as f32 * 0.1).sin();
            let (l, r) = w.tick(x, x, 2.0);
            assert!((l - x).abs() < 1e-6 && (r - x).abs() < 1e-6);
        }
        // A side-only 30 Hz tone (a quarter of 120 Hz) is about 48 dB down.
        let mut w = Width::new(rate);
        let db = gain_at(|x, _| w.tick(x, -x, 1.0).0, 30.0, rate);
        assert!(db < -40.0, "{db}");
    }
}
