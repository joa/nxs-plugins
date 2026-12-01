//! The five types, as one stage each that runs at twice the host rate.
//!
//! Every stage sees the same thing, the band signal through the emphasis filter, and
//! has the same linear behaviour: a pure delay of [`STAGE_DELAY`] samples. So a type
//! can be swapped for another, or faded out to the plain delay, without combing.
//!
//! | Type    | Device                         | Anti-aliasing                  |
//! |---------|--------------------------------|--------------------------------|
//! | Exciter | Chebyshev harmonic generator   | 2× oversampling (orders ≤ 7)   |
//! | Warmth  | cold-biased triode stage       | ADAA (tabulated), 4×           |
//! | Drive   | diode clipper                  | ADAA (tabulated), 4×           |
//! | Bite    | sine wavefolder with bias      | ADAA (closed form), 4×         |
//! | Crush   | rails, quantiser, sample-and-hold | none: it aliases on purpose |
//!
//! Why each one, and the measurements: docs/cat-a-pult.md.

use nxs_dsp::oversample::{Down, Up, halfband};
use nxs_dsp::shaper::{
    Adaa, Curve, EMPHASIS_DELAY, EMPHASIS_HALF, Emphasis, Fold, Rail, Table, emphasis,
};

use crate::curves;

/// Which types run at 4× rather than 2× (Exciter, Warmth, Drive, Bite, Crush), chosen
/// by measured aliasing against measured CPU: docs/cat-a-pult.md, "Anti-aliasing".
pub const QUAD: [bool; 5] = [false, true, true, true, false];

/// Drive range, dB.
pub const DRIVE_MAX: f32 = 48.0;
/// The reference level drive is calibrated at: a band peaking at −12 dBFS.
pub const REFERENCE_PEAK: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Exciter,
    Warmth,
    Drive,
    Bite,
    Crush,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Exciter,
        Kind::Warmth,
        Kind::Drive,
        Kind::Bite,
        Kind::Crush,
    ];

    /// From the Type param's plain value.
    pub fn from_param(value: f32) -> Kind {
        Self::ALL[(value.round().max(0.0) as usize).min(4)]
    }

    /// For the three curve types: the input u at full drive for a band peaking at the
    /// reference level. The knee of every curve is at u ≈ 1, so 32 is 30 dB past it;
    /// the folder stops at 3.5 folds (u = 3.5π), past which its harmonics outrun what
    /// 2× oversampling and ADAA can keep from aliasing in the top band.
    fn full_drive_u(self) -> f64 {
        match self {
            Kind::Bite => 3.5 * std::f64::consts::PI,
            // Crush drives into its rails less, 9.5 dB past them at full: at 18 dB the
            // clip made a square of everything and the quantiser's steps, its own
            // sound, vanished (it measured 1.1 dB from Drive).
            Kind::Crush => 3.0,
            _ => 32.0,
        }
    }

    /// The gain in front of the curve at `drive_db`.
    pub fn pre_gain(self, drive_db: f32) -> f64 {
        let at_full = self.full_drive_u() / REFERENCE_PEAK;
        at_full * 10f64.powf((drive_db - DRIVE_MAX) as f64 / 20.0)
    }
}

/// The curves, built once (the two tables take a few tens of milliseconds) and shared
/// by every band and channel.
pub struct Curves {
    pub warmth: Table,
    pub drive: Table,
    pub fold: Fold,
    /// Crush's converter rails.
    pub rail: Rail,
    /// The emphasis taps for 2× and 4×.
    pub emphasis: [f64; EMPHASIS_HALF],
    pub emphasis4: [f64; EMPHASIS_HALF],
    /// The inner halfband's taps.
    pub inner: Vec<f64>,
    /// Which types run at 4× (indexed by `Kind as usize`).
    pub quad: [bool; 5],
    /// Static level compensation per curve type and whole dB of drive: the gain that
    /// brings a sine at the reference level back to its own RMS. The adaptive level
    /// match in the band only corrects what is left (other levels, other signals).
    compensation: [[f32; DRIVE_STEPS]; 4],
}

const DRIVE_STEPS: usize = DRIVE_MAX as usize + 1;

impl Curves {
    /// For a host running at `sample_rate` (the stages run at twice that).
    pub fn new(sample_rate: f32) -> Self {
        // Flat up to 20 kHz, or 0.45 of the host rate if that is lower.
        let top = (20000.0_f64).min(0.45 * sample_rate as f64);
        let mut curves = Self {
            emphasis: emphasis(2.0 * sample_rate as f64, top),
            emphasis4: emphasis(4.0 * sample_rate as f64, top),
            inner: halfband(INNER_TAPS, 100.0),
            quad: QUAD,
            warmth: curves::warmth_table(),
            drive: curves::drive_table(),
            fold: Fold::new(curves::FOLD_BIAS),
            rail: curves::CRUSH_RAIL,
            compensation: [[1.0; DRIVE_STEPS]; 4],
        };
        for (i, kind) in [Kind::Warmth, Kind::Drive, Kind::Bite, Kind::Crush]
            .into_iter()
            .enumerate()
        {
            for d in 0..DRIVE_STEPS {
                let g = kind.pre_gain(d as f32);
                // RMS of f(g·A·sin) over one period, 256 points (exact for these
                // smooth periodic integrands far beyond what level matching needs).
                let n = 256;
                let power: f64 = (0..n)
                    .map(|j| {
                        let x = REFERENCE_PEAK
                            * (2.0 * std::f64::consts::PI * j as f64 / n as f64).sin();
                        let y = curves.value(kind, g * x);
                        y * y
                    })
                    .sum::<f64>()
                    / n as f64;
                let input = REFERENCE_PEAK * REFERENCE_PEAK / 2.0;
                curves.compensation[i][d] = (input / power.max(1e-30)).sqrt() as f32;
            }
        }
        curves
    }

    /// Whether `kind` runs at 4×.
    #[inline]
    pub fn quad(&self, kind: Kind) -> bool {
        self.quad[kind as usize]
    }

    fn value(&self, kind: Kind, u: f64) -> f64 {
        match kind {
            Kind::Warmth => self.warmth.value(u),
            Kind::Drive => self.drive.value(u),
            Kind::Bite => self.fold.value(u),
            Kind::Crush => self.rail.value(u),
            Kind::Exciter => u,
        }
    }

    /// Static compensation at `drive_db` (linear in dB between whole dB).
    pub fn compensation(&self, kind: Kind, drive_db: f32) -> f32 {
        let row = match kind {
            Kind::Warmth => &self.compensation[0],
            Kind::Drive => &self.compensation[1],
            Kind::Bite => &self.compensation[2],
            Kind::Crush => &self.compensation[3],
            Kind::Exciter => return 1.0,
        };
        let d = drive_db.clamp(0.0, DRIVE_MAX);
        let i = (d as usize).min(DRIVE_STEPS - 2);
        let t = d - i as f32;
        let (a, b) = (row[i].ln(), row[i + 1].ln());
        (a + t * (b - a)).exp()
    }
}

/// What a stage needs to know for one sample, smoothed by the band.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    /// Gain in front of the curve.
    pub pre_gain: f64,
    /// Output gain of the curve types (1/pre-gain and the static level match).
    pub compensation: f64,
    /// Exciter: level of the harmonics relative to the band.
    pub amount: f64,
    /// Exciter: each order's weight relative to the one below (0..1).
    pub ratio: f64,
    /// Crush: quantiser step relative to the band's envelope.
    pub step: f64,
    /// Crush: high-rate samples per held sample (≥ 1).
    pub hold: f64,
}

impl Settings {
    /// The settings of `kind` at `drive_db`.
    pub fn of(kind: Kind, drive_db: f32, curves: &Curves) -> Self {
        let t = (drive_db / DRIVE_MAX).clamp(0.0, 1.0) as f64;
        let mut s = Settings {
            pre_gain: 1.0,
            compensation: 1.0,
            amount: 0.0,
            ratio: 0.0,
            step: 0.0,
            hold: 1.0,
        };
        match kind {
            Kind::Exciter => {
                // Harmonics at −36 dB at 0 (where the band is still faded out), −21 dB
                // at 24 and −6 dB at full; the comb fills in from H2/H3 towards a
                // 7th-order series as drive rises.
                s.amount = 10f64.powf((-36.0 + 30.0 * t) / 20.0);
                s.ratio = 0.3 + 0.4 * t;
                let weights: f64 = (0..6).map(|i| s.ratio.powi(2 * i)).sum();
                s.compensation = 1.0 / (1.0 + s.amount * s.amount * weights).sqrt();
            }
            Kind::Crush => {
                // Into the rails like the curves, then 10 bits and no hold at 0 down to
                // 3 bits and a hold of 16 high-rate samples (6 kHz at a 48 kHz host).
                let bits = 10.0 - 7.0 * t;
                s.step = 2f64.powf(1.0 - bits);
                s.hold = 2f64.powf(4.0 * t);
                s.pre_gain = kind.pre_gain(drive_db);
                s.compensation = curves.compensation(kind, drive_db) as f64;
            }
            _ => {
                s.pre_gain = kind.pre_gain(drive_db);
                s.compensation = curves.compensation(kind, drive_db) as f64;
            }
        }
        s
    }
}

/// The envelope the Exciter works relative to: √2·RMS (a sine's peak), from a mean
/// square averaged over 20 ms, rising and falling alike. (A faster rise biases a
/// mean square towards the peaks of x², so a sine read as √2 too loud.)
///
/// Not an instant peak follower: at 2× a 2.5 kHz sine has 38.4 samples per period,
/// so the sampled peaks wander with a 5-period cycle, and a peak envelope ripples
/// with it. Dividing by that put sidebands 500 Hz from every harmonic, inharmonic
/// and measured at −48 dB. A mean square averages the sampling out.
const ENVELOPE_SECONDS: f64 = 0.02;
/// Headroom of the Exciter's normalised input: the envelope ripples by a few percent
/// and transients overshoot it, and Chebyshev polynomials grow fast beyond ±1.
const EXCITER_HEADROOM: f64 = 1.1;

/// The inner halfband (2× → 4×): 27 taps, 98.6 dB.
pub const INNER_TAPS: usize = 27;
/// Delay of a 4× stage at 2×: the inner pair (27 − 2)/2 = 12.5, plus emphasis and ADAA
/// at 4× (5 samples there, 2.5 here).
const QUAD_DELAY: usize = (INNER_TAPS - 2 + EMPHASIS_DELAY) / 2;
const _: () = assert!((INNER_TAPS - 2 + EMPHASIS_DELAY).is_multiple_of(2));
/// Every stage's delay at 2×: the slower path's, the other one padded to it.
pub const STAGE_DELAY: usize = QUAD_DELAY;
/// Padding of the 2× path.
const PAD: usize = STAGE_DELAY - EMPHASIS_DELAY;

/// One band, one channel: the state every type keeps.
#[derive(Clone, Debug)]
pub struct Stage {
    emphasis: Emphasis,
    /// The last emphasised sample, for the two-tap average of the plain stages.
    previous: f64,
    /// The 4× path: upsampler, emphasis at 4×, this sample's two 4× values and the
    /// last one before them.
    up: Box<Up>,
    emphasis4: Emphasis,
    quad: [f64; 2],
    previous4: f64,
    adaa: [Adaa; 3],
    /// On the heap: the stack is 64 KiB, and a plugin built by value would carry
    /// every band's filter rings through it.
    down: Box<[Down; 5]>,
    /// Per type, the 2× path's padding to [`STAGE_DELAY`].
    pads: [[f64; PAD]; 5],
    pad_pos: usize,
    /// Mean square of the averaged signal; the envelope is √(2·mean square).
    mean_square: f64,
    envelope_k: f64,
    phase: f64,
    held: f64,
}

impl Stage {
    pub fn new(rate: f64, inner: &[f64]) -> Self {
        Self {
            emphasis: Emphasis::default(),
            previous: 0.0,
            up: Box::new(Up::new(inner)),
            emphasis4: Emphasis::default(),
            quad: [0.0; 2],
            previous4: 0.0,
            adaa: [Adaa::default(); 3],
            down: Box::new(core::array::from_fn(|_| Down::new(inner))),
            pads: [[0.0; PAD]; 5],
            pad_pos: 0,
            mean_square: 0.0,
            envelope_k: 1.0 - (-1.0 / (ENVELOPE_SECONDS * rate)).exp(),
            phase: 0.0,
            held: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.emphasis.reset();
        self.previous = 0.0;
        self.up.reset();
        self.emphasis4.reset();
        self.quad = [0.0; 2];
        self.previous4 = 0.0;
        self.adaa = [Adaa::default(); 3];
        for d in self.down.iter_mut() {
            d.reset();
        }
        self.pads = [[0.0; PAD]; 5];
        self.pad_pos = 0;
        self.mean_square = 0.0;
        self.phase = 0.0;
        self.held = 0.0;
    }

    /// Call now and then (once per chunk): in silence the envelope's mean square
    /// decays for ever. It stops at 1e-30 (an envelope of −297 dBFS) instead of
    /// crawling into the slow denormal range.
    pub fn flush(&mut self) {
        if self.mean_square < 1e-30 {
            self.mean_square = 0.0;
        }
    }

    /// Feeds one sample: the emphasis and the envelope at 2×, and with `quad` the 4×
    /// path too. Returns the emphasised sample for [`Stage::shape`].
    #[inline]
    pub fn feed(&mut self, curves: &Curves, x: f64, quad: bool) -> f64 {
        let e = self.emphasis.tick(&curves.emphasis, x);
        let average = 0.5 * (e + self.previous);
        self.mean_square += self.envelope_k * (average * average - self.mean_square);
        if quad {
            let (a, b) = self.up.process(x);
            self.quad = [
                self.emphasis4.tick(&curves.emphasis4, a),
                self.emphasis4.tick(&curves.emphasis4, b),
            ];
        }
        e
    }

    /// Makes `kind` ready to start mid-stream: its ADAA must not average against a
    /// sample from long ago. (Its decimator and padding start from silence; the type
    /// fade has them at a weight below 1 % while they fill.)
    pub fn wake(&mut self, kind: Kind, curves: &Curves, e: f64, s: &Settings) {
        let slot = kind as usize;
        self.down[slot].reset();
        self.pads[slot] = [0.0; PAD];
        let u = s.pre_gain * if curves.quad(kind) { self.previous4 } else { e };
        match kind {
            Kind::Warmth => self.adaa[0].seed(&curves.warmth, u),
            Kind::Drive => self.adaa[1].seed(&curves.drive, u),
            Kind::Bite => self.adaa[2].seed(&curves.fold, u),
            Kind::Crush => {
                self.phase = 0.0;
                self.held = 0.5 * (e + self.previous);
            }
            Kind::Exciter => {}
        }
    }

    /// One type's curve on one sample `e` whose predecessor was `previous`.
    #[inline]
    fn curve(&mut self, kind: Kind, curves: &Curves, e: f64, previous: f64, s: &Settings) -> f64 {
        let u = s.pre_gain * e;
        match kind {
            Kind::Warmth => self.adaa[0].tick(&curves.warmth, u),
            Kind::Drive => self.adaa[1].tick(&curves.drive, u),
            Kind::Bite => self.adaa[2].tick(&curves.fold, u),
            Kind::Exciter => {
                // Normalised so a steady sine spans ±1/headroom. A transient that runs
                // ahead of the envelope sets the scale itself (so the polynomials
                // never see more than ±1) and gets its harmonics scaled down by how
                // far ahead it is: an exciter brightens tones, it doesn't spit at
                // every attack.
                let average = 0.5 * (e + previous);
                let steady = EXCITER_HEADROOM * self.envelope();
                let envelope = steady.max(average.abs()).max(1e-12);
                let calm = (steady / envelope) * (steady / envelope);
                let x = average / envelope;
                // T2..T7 by the recurrence T(k+1) = 2x·T(k) − T(k−1), each order
                // `ratio` quieter than the last.
                let (mut t_prev, mut t) = (1.0, x);
                let (mut weight, mut sum) = (1.0, 0.0);
                for _ in 2..=7 {
                    let next = 2.0 * x * t - t_prev;
                    t_prev = t;
                    t = next;
                    sum += weight * t;
                    weight *= s.ratio;
                }
                average + s.amount * calm * envelope * sum
            }
            Kind::Crush => {
                // A converter run too hot: the rails, then a fixed grid of levels
                // between them, sampled every `hold` samples. Mid-tread, so quiet
                // detail below half a step falls silent.
                let average = 0.5 * (e + previous);
                self.phase += 1.0;
                if self.phase >= s.hold {
                    self.phase -= s.hold;
                    let v = curves.rail.value(s.pre_gain * average);
                    self.held = s.step * (v / s.step).round();
                }
                self.held
            }
        }
    }

    /// `kind`'s output for the emphasised sample `e`, delayed by [`STAGE_DELAY`].
    #[inline]
    pub fn shape(&mut self, kind: Kind, curves: &Curves, e: f64, s: &Settings) -> f64 {
        let slot = kind as usize;
        if curves.quad(kind) {
            let [a, b] = self.quad;
            let ya = self.curve(kind, curves, a, self.previous4, s);
            let yb = self.curve(kind, curves, b, a, s);
            s.compensation * self.down[slot].process(ya, yb)
        } else {
            let y = s.compensation * self.curve(kind, curves, e, self.previous, s);
            let pad = &mut self.pads[slot][self.pad_pos];
            core::mem::replace(pad, y)
        }
    }

    #[inline]
    fn envelope(&self) -> f64 {
        (2.0 * self.mean_square).sqrt()
    }

    /// The last emphasised sample.
    pub fn last(&self) -> f64 {
        self.previous
    }

    /// Call once per sample after the types have run.
    #[inline]
    pub fn advance(&mut self, e: f64) {
        self.previous = e;
        self.previous4 = self.quad[1];
        self.pad_pos = if self.pad_pos + 1 == PAD {
            0
        } else {
            self.pad_pos + 1
        };
    }
}
