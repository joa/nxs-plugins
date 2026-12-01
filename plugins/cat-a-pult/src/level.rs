//! The level match: Drive changes character, not loudness.
//!
//! Each type's static compensation brings a sine at the reference level (a band
//! peaking at −12 dBFS) back to its own RMS. Other levels, other signals and the way
//! the ear weighs new harmonics leave a rest, and this takes it away: it compares the
//! loudness of the summed bands before shaping (dry) with the summed shaped bands
//! (before Tone and Gain, which are meant to change level) and applies their ratio as
//! one gain to every shaped band.
//!
//! - **On the sum, not per band.** Where a split runs through a sound, both bands
//!   carry it, in phase. Once both distort it their outputs no longer add in phase,
//!   and up to 3 dB of it is gone from the sum, whatever each band's own level says. A
//!   match per band can't see that; a match on the sum hears what the listener hears.
//! - **K-weighted**, the weighting of a loudness meter (BS.1770), summed over L and R
//!   so the image doesn't move, on every second sample (loudness needs no more than
//!   the host rate) after an 18 kHz low-pass: what a type makes between 24 and 48 kHz
//!   never reaches the listener, but it would alias into the detector, and the K
//!   weighting would count it 4 dB louder.
//! - **Averaged over 2 s**, near loudness's 3 s short-term window. Not faster: at
//!   0.3 s it followed a beat's own rise and fall and gave back the dynamics the types
//!   took (drums' crest factor fell by 5 dB instead of 8).
//! - **Bounded and gated**: −30..+12 dB, and it holds still while the input is
//!   silent (−90 dBFS) rather than divide silence by silence.

use nxs_dsp::crossover::butterworth;
use nxs_dsp::loudness::KWeighting;
use nxs_dsp::svf::{Svf, SvfCoefficients};

const SECONDS: f64 = 2.0;
/// −30 and +12 dB.
const MIN_GAIN: f64 = 0.031_622_776_601_683_79;
const MAX_GAIN: f64 = 3.981_071_705_534_973;
const GATE: f64 = 1e-9;
const AUDIBLE_HZ: f32 = 18000.0;

/// One signal's detector: low-pass, then K weighting at half the rate.
#[derive(Clone, Copy, Debug)]
struct Detector {
    audible: [Svf; 2],
    weigh: KWeighting,
}

impl Detector {
    fn new(rate: f64) -> Self {
        Self {
            audible: [Svf::default(); 2],
            weigh: KWeighting::new(rate / 2.0),
        }
    }

    /// Feeds one high-rate sample; on every second one (`weigh`), returns its
    /// K-weighted power.
    #[inline]
    fn tick(&mut self, x: f32, c: SvfCoefficients, weigh: bool) -> f64 {
        let [a, b] = &mut self.audible;
        let heard = b.tick(a.tick(x, c).lp, c).lp;
        if weigh {
            let k = self.weigh.tick(heard as f64);
            k * k
        } else {
            0.0
        }
    }
}

pub struct LevelMatch {
    dry: [Detector; 2],
    wet: [Detector; 2],
    audible: SvfCoefficients,
    k: f64,
    power_dry: f64,
    power_wet: f64,
    gain: f64,
    odd: bool,
}

impl LevelMatch {
    /// For the high rate.
    pub fn new(rate: f64) -> Self {
        Self {
            dry: [Detector::new(rate); 2],
            wet: [Detector::new(rate); 2],
            audible: butterworth(AUDIBLE_HZ, rate as f32),
            k: 1.0 - (-1.0 / (SECONDS * rate / 2.0)).exp(),
            power_dry: 0.0,
            power_wet: 0.0,
            gain: 1.0,
            odd: false,
        }
    }

    pub fn reset(&mut self) {
        let rate_gain = (self.k, self.audible);
        *self = Self {
            dry: [Detector {
                audible: [Svf::default(); 2],
                ..self.dry[0]
            }; 2],
            wet: [Detector {
                audible: [Svf::default(); 2],
                ..self.wet[0]
            }; 2],
            audible: rate_gain.1,
            k: rate_gain.0,
            power_dry: 0.0,
            power_wet: 0.0,
            gain: 1.0,
            odd: false,
        };
        for d in self.dry.iter_mut().chain(self.wet.iter_mut()) {
            d.weigh.reset();
        }
    }

    /// The gain to apply now.
    pub fn gain(&self) -> f64 {
        self.gain
    }

    pub fn gain_db(&self) -> f32 {
        20.0 * self.gain.log10() as f32
    }

    /// Weighs some samples: `dry` and `wet` are [channel][sample] at the high rate.
    /// The gain only follows at [`LevelMatch::update`].
    pub fn weigh(&mut self, dry: [&[f32]; 2], wet: [&[f32]; 2]) {
        let c = self.audible;
        for i in 0..dry[0].len() {
            self.odd = !self.odd;
            let weigh = self.odd;
            let (mut pd, mut pw) = (0.0, 0.0);
            for ch in 0..2 {
                pd += self.dry[ch].tick(dry[ch][i], c, weigh);
                pw += self.wet[ch].tick(wet[ch][i], c, weigh);
            }
            if weigh {
                self.power_dry += self.k * (pd - self.power_dry);
                self.power_wet += self.k * (pw - self.power_wet);
            }
        }
        // In silence both averages decay for ever; stop them at 1e-30 (−300 dB)
        // before the slow denormal range. (The gate already holds the gain there.)
        for power in [&mut self.power_dry, &mut self.power_wet] {
            if *power < 1e-30 {
                *power = 0.0;
            }
        }
    }

    /// Sets the gain from what was weighed so far: once per chunk of the stream.
    pub fn update(&mut self) {
        if self.power_dry > GATE {
            let ratio = (self.power_dry / self.power_wet.max(1e-30)).sqrt();
            self.gain = ratio.clamp(MIN_GAIN, MAX_GAIN);
        }
    }
}
