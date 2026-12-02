//! The candidate lives, each wrapping the repo's code exactly as it stands, behind one
//! stereo, in-place interface. Nothing here changes how a life sounds: settings are
//! the only thing chosen, and they are listed where each life is built.

#![allow(dead_code)]

use nxs::{Audio, Host, Plugin, Transport};
use nxs_dsp::biquad::{Biquad, Coefficients, Shape};
use nxs_dsp::fdn::{Fdn, FdnSettings};
use nxs_dsp::ladder::{Ladder, LadderCoefficients};
use nxs_dsp::modal::{self, LANE, ModalBank};
use nxs_dsp::saturate::TanhAdaa;
use nxs_dsp::svf::{Svf, SvfCoefficients};

/// Builds a fresh life (every measurement starts from one).
pub type Make = Box<dyn Fn() -> Box<dyn Life>>;

/// One life: stereo in, stereo out, in place, any block length.
pub trait Life {
    fn name(&self) -> String;
    fn process(&mut self, left: &mut [f32], right: &mut [f32]);
    fn reset(&mut self);
}

/// Runs a life over whole signals in blocks of 64 (lives with control grids carry
/// them across blocks themselves).
pub fn run(life: &mut dyn Life, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (left.to_vec(), right.to_vec());
    for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
        life.process(a, b);
    }
    (l, r)
}

pub fn run_mono(life: &mut dyn Life, x: &[f32]) -> Vec<f32> {
    run(life, x, x).0
}

// ---------- Clean ----------

pub struct Clean;

impl Life for Clean {
    fn name(&self) -> String {
        "Clean".into()
    }
    fn process(&mut self, _: &mut [f32], _: &mut [f32]) {}
    fn reset(&mut self) {}
}

// ---------- Crush: Caticom's ----------

/// `plugins/caticom/src/effects.rs` `Crush`: a fixed grid of 2^(bits−1) levels per
/// unit, rounded to nearest, then held for `factor` samples.
pub struct CaticomCrush {
    crush: nxs_caticom::effects::Crush,
    pub bits: u32,
    pub factor: u32,
}

impl CaticomCrush {
    pub fn new(bits: u32, factor: u32) -> Self {
        Self {
            crush: Default::default(),
            bits,
            factor,
        }
    }
}

impl Life for CaticomCrush {
    fn name(&self) -> String {
        format!("Crush (Caticom) {} bits, hold {}", self.bits, self.factor)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            [*l, *r] = self.crush.tick([*l, *r], self.bits, self.factor);
        }
    }
    fn reset(&mut self) {
        self.crush.reset();
    }
}

// ---------- Crush: Cat-a-pult's, the whole plugin with every band on Crush ----------

/// Cat-a-pult as shipped, every band set to Crush at `drive` dB, Tone 0, Mix 100 %.
/// Its Crush can't run outside a band (it sits behind the band's emphasis and
/// oversampling), so the life is the whole plugin.
pub struct CatapultCrush {
    plugin: nxs_cat_a_pult::CatAPult,
    values: Vec<f32>,
    pub drive: f32,
    rate: f32,
}

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

impl CatapultCrush {
    pub fn new(drive: f32, rate: f32) -> Self {
        // Ids from plugins/cat-a-pult/plugin.json: splits 160/2500, then per band
        // (Type, Gain, Drive, Tone), Mix, Output, Preset, Bypass.
        let mut values = vec![160.0, 2500.0];
        for _ in 0..3 {
            values.extend([4.0, 0.0, drive, 0.0]);
        }
        values.extend([1.0, 0.0, 0.0, 0.0]);
        let plugin = nxs_cat_a_pult::CatAPult::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            drive,
            rate,
        }
    }
}

impl Life for CatapultCrush {
    fn name(&self) -> String {
        format!("Crush (Cat-a-pult) drive {} dB", self.drive)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (inl, inr) = (left.to_vec(), right.to_vec());
        let host = Host::from_values(&self.values, STOPPED);
        self.plugin.process(
            &host,
            Audio {
                in_left: &inl,
                in_right: &inr,
                out_left: left,
                out_right: right,
            },
        );
    }
    fn reset(&mut self) {
        self.plugin.reset();
    }
}

// ---------- Vowel: Nyan Vocalist's tract ----------

/// `plugins/nyan-vocalist/src/tract.rs`, fed the echo as its voiced source (breath and
/// frication 0), set to one row of the shipped table at `f0` and tract length 1.
pub struct Vowel {
    tracts: [nxs_nyan_vocalist::tract::Tract; 2],
    setting: nxs_nyan_vocalist::tract::TractSetting,
    pub row: nxs_nyan_vocalist::phonemes::Row,
    rate: f32,
    counter: usize,
}

impl Vowel {
    pub fn new(row: nxs_nyan_vocalist::phonemes::Row, f0: f32, rate: f32) -> Self {
        let setting = nxs_nyan_vocalist::phonemes::Targets::builtin().setting(row, f0, 1.0);
        Self {
            tracts: Default::default(),
            setting,
            row,
            rate,
            counter: 0,
        }
    }

    pub fn setting(&self) -> nxs_nyan_vocalist::tract::TractSetting {
        self.setting
    }
}

impl Life for Vowel {
    fn name(&self) -> String {
        format!("Vowel {}", self.row.name())
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        use nxs_nyan_vocalist::tract::CONTROL_BLOCK;
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            // The voice aims the tract once per control block; a steady vowel aims
            // at the same setting every time.
            if self.counter.is_multiple_of(CONTROL_BLOCK) {
                for t in &mut self.tracts {
                    t.target(&self.setting, self.rate);
                }
            }
            self.counter += 1;
            *l = self.tracts[0].tick(*l, 0.0, 0.0);
            *r = self.tracts[1].tick(*r, 0.0, 0.0);
        }
        for t in &mut self.tracts {
            t.flush();
        }
    }
    fn reset(&mut self) {
        for t in &mut self.tracts {
            t.reset();
        }
        self.counter = 0;
    }
}

// ---------- Whisker: the modal bank with a Whiskers material ----------

/// `crates/dsp/src/modal.rs` tuned as Whiskers tunes one whisker: every mode at
/// note × measured ratio, T60 = decay × measured relative decay, input gain
/// `unit_energy_gain(r)·a`. The amplitudes a are equal (Σa² = 1): Whiskers' Tone tilt
/// is a design choice, not part of the material.
pub struct Whisker {
    banks: [ModalBank; 2],
    lanes: usize,
    pub material: nxs_whiskers::materials::Material,
    pub note_hz: f64,
    pub decay: f64,
    input: Vec<f32>,
}

impl Whisker {
    pub fn new(
        material: nxs_whiskers::materials::Material,
        note_hz: f64,
        decay: f64,
        rate: f32,
    ) -> Self {
        let modes = material.modes_at(note_hz);
        let m = modes.as_slice();
        let lanes = m.len().div_ceil(LANE);
        let mut banks = [ModalBank::new(lanes), ModalBank::new(lanes)];
        let a = 1.0 / (m.len() as f32).sqrt();
        for bank in &mut banks {
            for (k, &(ratio, relative_t60)) in m.iter().enumerate() {
                let p = modal::pole(
                    (note_hz * ratio) as f32,
                    (decay * relative_t60) as f32,
                    rate,
                );
                let r = (p.0 * p.0 + p.1 * p.1).sqrt();
                bank.set_pole(k, p);
                bank.set_input(k, modal::unit_energy_gain(r) * a);
                bank.set_output(k, 1.0, 0.0);
            }
        }
        Self {
            banks,
            lanes,
            material,
            note_hz,
            decay,
            input: vec![0.0; lanes],
        }
    }

    /// The exact peak gain over frequency, from the poles: the mode's complex
    /// one-pole answers a unit sine on its own frequency with Im z of amplitude
    /// about g/(2(1−r)); neighbours add. Evaluated on a fine grid around every mode.
    pub fn exact_peak_db(&self, rate: f64) -> (f64, f64) {
        let modes = self.material.modes_at(self.note_hz);
        let m = modes.as_slice();
        let a = 1.0 / (m.len() as f64).sqrt();
        let params: Vec<(f64, f64, f64)> = m
            .iter()
            .map(|&(ratio, rel)| {
                let (pa, pb) = modal::pole(
                    (self.note_hz * ratio) as f32,
                    (self.decay * rel) as f32,
                    rate as f32,
                );
                let r = ((pa as f64).powi(2) + (pb as f64).powi(2)).sqrt();
                let w = (pb as f64).atan2(pa as f64);
                (r, w, modal::unit_energy_gain(r as f32) as f64 * a)
            })
            .collect();
        // y = Im z, z[n] = p z[n−1] + g x[n]: H(e^{jθ}) = g/2j · (1/(1 − p e^{−jθ}) − 1/(1 − p̄ e^{−jθ})).
        let response = |theta: f64| -> f64 {
            let (mut re, mut im) = (0.0, 0.0);
            for &(r, w, g) in &params {
                if r == 0.0 {
                    continue;
                }
                for (sign, part) in [(1.0, 1.0), (-1.0, -1.0)] {
                    // 1/(1 − r e^{j(sign·w − θ)})
                    let phi = sign * w - theta;
                    let (dr, di) = (1.0 - r * phi.cos(), -r * phi.sin());
                    let d = dr * dr + di * di;
                    let (qr, qi) = (dr / d, -di / d);
                    // times g/(2j)·part: g/(2j) = −j·g/2
                    re += part * g / 2.0 * qi;
                    im += part * -g / 2.0 * qr;
                }
            }
            (re * re + im * im).sqrt()
        };
        let mut best = (0.0, 0.0);
        for &(r, w, _) in &params {
            if r == 0.0 {
                continue;
            }
            let half_width = (1.0 - r) * 20.0;
            for i in -400..=400 {
                let theta = w + half_width * i as f64 / 400.0;
                let g = response(theta);
                if g > best.1 {
                    best = (theta * rate / std::f64::consts::TAU, g);
                }
            }
        }
        (best.0, 20.0 * best.1.log10())
    }
}

impl Life for Whisker {
    fn name(&self) -> String {
        format!(
            "Whisker {:?} {:.1} Hz, decay {} s",
            self.material, self.note_hz, self.decay
        )
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            self.input.fill(*l);
            *l = self.banks[0].tick(0..self.lanes, &self.input).0;
            self.input.fill(*r);
            *r = self.banks[1].tick(0..self.lanes, &self.input).0;
        }
        for bank in &mut self.banks {
            bank.settle(0..self.lanes);
        }
    }
    fn reset(&mut self) {
        for bank in &mut self.banks {
            bank.clear();
        }
    }
}

// ---------- Thin: two candidates ----------

/// `svf.rs` band-pass with unity gain at its centre.
pub struct ThinBand {
    svf: [Svf; 2],
    c: SvfCoefficients,
    pub hz: f32,
    pub q: f32,
}

impl ThinBand {
    pub fn new(hz: f32, q: f32, rate: f32) -> Self {
        Self {
            svf: Default::default(),
            c: SvfCoefficients::resonance(hz, hz / q, rate),
            hz,
            q,
        }
    }
}

impl Life for ThinBand {
    fn name(&self) -> String {
        format!("Thin (SVF band) {} Hz, Q {}", self.hz, self.q)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            *l = self.svf[0].band(*l, self.c);
            *r = self.svf[1].band(*r, self.c);
        }
    }
    fn reset(&mut self) {
        self.svf = Default::default();
    }
}

/// A "telephone" band: `biquad.rs` matched high-pass (Q 0.707) into an `svf.rs`
/// Butterworth low-pass.
pub struct ThinPhone {
    hp: [Biquad; 2],
    lp: [Svf; 2],
    c: SvfCoefficients,
    pub low: f64,
    pub high: f32,
}

impl ThinPhone {
    pub fn new(low: f64, high: f32, rate: f32) -> Self {
        let hp = Coefficients::matched(
            Shape::HighPass {
                hz: low,
                q: std::f64::consts::FRAC_1_SQRT_2,
            },
            rate as f64,
        );
        Self {
            hp: [Biquad::new(hp), Biquad::new(hp)],
            lp: Default::default(),
            c: SvfCoefficients {
                g: (std::f32::consts::PI * high / rate).tan(),
                k: std::f32::consts::SQRT_2,
            },
            low,
            high,
        }
    }
}

impl Life for ThinPhone {
    fn name(&self) -> String {
        format!("Thin (phone) {}–{} Hz", self.low, self.high)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            *l = self.lp[0].tick(self.hp[0].tick(*l), self.c).lp;
            *r = self.lp[1].tick(self.hp[1].tick(*r), self.c).lp;
        }
    }
    fn reset(&mut self) {
        for h in &mut self.hp {
            h.reset();
        }
        self.lp = Default::default();
    }
}

// ---------- Saturation: tanh with ADAA ----------

/// `saturate.rs` `TanhAdaa` with `drive` dB in front and its inverse after, so quiet
/// signals pass at unity and |out| ≤ |in| (tanh(g·x)/g).
pub struct Saturate {
    shapers: [TanhAdaa; 2],
    pub drive_db: f32,
}

impl Saturate {
    pub fn new(drive_db: f32) -> Self {
        Self {
            shapers: Default::default(),
            drive_db,
        }
    }
}

impl Life for Saturate {
    fn name(&self) -> String {
        format!("Saturate (tanh ADAA) drive {} dB", self.drive_db)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let g = 10f32.powf(self.drive_db / 20.0);
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            *l = self.shapers[0].tick(*l * g) / g;
            *r = self.shapers[1].tick(*r * g) / g;
        }
    }
    fn reset(&mut self) {
        self.shapers = Default::default();
    }
}

// ---------- Dark: the ladder ----------

/// `ladder.rs` 24 dB/oct low-pass at `cutoff`, feedback k.
pub struct Dark {
    ladders: [Ladder; 2],
    c: LadderCoefficients,
    pub cutoff: f32,
    pub k: f32,
}

impl Dark {
    pub fn new(cutoff: f32, k: f32, rate: f32) -> Self {
        Self {
            ladders: Default::default(),
            c: LadderCoefficients::new(cutoff, k, rate),
            cutoff,
            k,
        }
    }
}

impl Life for Dark {
    fn name(&self) -> String {
        format!("Dark (ladder) {} Hz, k {}", self.cutoff, self.k)
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            *l = self.ladders[0].tick(*l, &self.c);
            *r = self.ladders[1].tick(*r, &self.c);
        }
        for l in &mut self.ladders {
            l.flush();
        }
    }
    fn reset(&mut self) {
        for l in &mut self.ladders {
            l.reset();
        }
    }
}

// ---------- Ghost: the FDN ----------

/// `fdn.rs` (the lengths Boots & Cats uses are its own; these are prime-ish times
/// near 30–50 ms), fed the mid, wet only.
pub struct Ghost {
    fdn: Fdn,
    pub rt60: f32,
    pub damping: f32,
}

impl Ghost {
    pub fn new(rt60: f32, damping: f32, rate: f32) -> Self {
        Self {
            fdn: Fdn::new(
                FdnSettings {
                    rt60,
                    damping_hz: damping,
                    lengths: [0.0297, 0.0371, 0.0411, 0.0437],
                },
                rate,
            ),
            rt60,
            damping,
        }
    }
}

impl Life for Ghost {
    fn name(&self) -> String {
        format!(
            "Ghost (FDN) RT60 {} s, damping {} Hz",
            self.rt60, self.damping
        )
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            (*l, *r) = self.fdn.tick(0.5 * (*l + *r));
        }
    }
    fn reset(&mut self) {
        self.fdn.reset();
    }
}

// ---------- Wobble: Sedere's BBD chorus ----------

/// `plugins/sedere-di-gatto/src/chorus.rs` in mode I (dry + wet, as shipped).
pub struct Wobble {
    chorus: nxs_sedere_di_gatto::chorus::Chorus,
}

impl Wobble {
    pub fn new(rate: f32) -> Self {
        Self {
            chorus: nxs_sedere_di_gatto::chorus::Chorus::new(
                rate,
                nxs_sedere_di_gatto::chorus::Mode::One,
            ),
        }
    }
}

impl Life for Wobble {
    fn name(&self) -> String {
        "Wobble (BBD chorus I)".into()
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            (*l, *r) = self.chorus.tick(*l, *r);
        }
    }
    fn reset(&mut self) {
        self.chorus.reset();
    }
}
