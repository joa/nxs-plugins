//! Final Cat Pro: a master-bus effect that matches a mix's spectrum to a genre.
//!
//! It does what Matchering does (average the mid and side spectra, compare them with
//! a reference, EQ the difference away), but the reference is a statistic over many
//! released tracks of a genre, built into the plugin (`genres.rs`, made by
//! tools/genre-tables), and the EQ is four filters a person can read and adjust.
//!
//! ```text
//!  in ─ trim ─┬─ M/S EQ (4 + 4 filters) ─ glue comp ─ warmth (2×) ─ width ─ limiter ─┬─ out
//!             │       ▲                                                              │
//!             └─ ltas ┘  learn → correction vs genre → fit → + offsets × depth       │
//!  in ─ delay (latency) ─ × loudness match ─────────────── bypass crossfade ─────────┘
//! ```
//!
//! - **Learn** integrates the input's mid/side spectrum (ltas-1, `nxs_dsp::spectrum`,
//!   an exponential average over about 8 s). Off freezes it; the UI saves the frozen
//!   spectrum in the custom state, so a reload or an offline render matches the same.
//!   A stop (`reset`) goes back to that saved spectrum, or to nothing if there is
//!   none, as a fresh instance would: what was learned since is forgotten, so the
//!   next play sounds like the render.
//! - **Correction** per 1/3-octave band: towards the genre's median, at most ±6 dB,
//!   and nothing while the band already sits between the genre's 10th and 90th
//!   percentile (`matching.rs`). Fitted to a low shelf, two bells and a high shelf
//!   with matched (uncramped) responses, scaled by Match Depth, plus the user's
//!   offsets (Sub, Body, Bite, Air).
//! - **Ceiling** is a lookahead true-peak limiter (`nxs_dsp::limiter`), so the
//!   plugin has latency: [`latency`] samples (151 at 48 kHz, 3.1 ms). NXS has no way to
//!   report it to the host; on the master bus it only shifts the whole mix.
//! - **Bypass** plays the input (delayed by the same latency) at the processed
//!   signal's short-term loudness, so a comparison hears tone, not level.
//! - **Custom** (the last Genre) matches a reference track instead of a genre. The UI
//!   decodes and measures the user's file locally (`reference.js`, the same ltas-1)
//!   and saves only the 62 band values in the custom state ("reference"). With one
//!   track all three percentile rows are that track, so the dead band is gone and
//!   the match is as close as four filters at ±6 dB get.

pub mod genres;
pub mod matching;
pub mod warmth;

use nxs::{Audio, Host, Plugin, SharedBuffer, State};
use nxs_dsp::biquad::{Biquad, Coefficients, Shape};
use nxs_dsp::compressor::Compressor;
use nxs_dsp::limiter::Limiter;
use nxs_dsp::loudness::LoudnessMeter;
use nxs_dsp::spectrum::{BANDS, BandAnalyzer, LongTermSpectrum, audible, band_centre};
use nxs_dsp::{Smoothed, TruePeak, db_to_gain};

use genres::GENRES;
use warmth::Warmth;

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const TRIM: u32 = 0;
    pub const GENRE: u32 = 1;
    pub const DEPTH: u32 = 2;
    pub const LEARN: u32 = 3;
    /// Sub, Body, Bite, Air: offsets for the four filters, in filter order.
    pub const OFFSETS: [u32; 4] = [4, 5, 6, 7];
    pub const GLUE: u32 = 8;
    pub const WARMTH: u32 = 9;
    pub const WIDTH: u32 = 10;
    pub const MONO_BELOW: u32 = 11;
    pub const CEILING: u32 = 12;
    pub const BYPASS: u32 = 13;
    /// The Genre choice after the tables: match the reference track.
    pub const CUSTOM: usize = super::GENRES.len();
}

/// A reference's side below this everywhere (dB re loudness) is a mono file: its side
/// is not matched, or every mix would be pulled towards mono.
const MONO_SIDE_DB: f32 = -70.0;

/// [10th, 50th, 90th percentile] per band, dB re loudness, as in `genres.rs`.
type Percentiles = [[f32; BANDS]; 3];

/// A reference track as a target: three equal percentile rows, so `matching` treats it
/// like a genre whose tracks all sound like it.
#[derive(Clone, Copy)]
struct Reference {
    mid: Percentiles,
    /// None for a mono reference.
    side: Option<Percentiles>,
}

impl Reference {
    fn new(mid: &[f32; BANDS], side: &[f32; BANDS]) -> Self {
        let stereo = side.iter().any(|&v| v > MONO_SIDE_DB);
        Self {
            mid: [*mid; 3],
            side: stereo.then_some([*side; 3]),
        }
    }
}

/// Time constant of the Learn average, seconds.
const LEARN_SECONDS: f64 = 8.0;
/// Weight of each new frame in the lively display spectrum.
const DISPLAY_ALPHA: f64 = 0.35;
/// EQ gains glide to new values with this time constant (genre changes, Learn).
const EQ_GLIDE_SECONDS: f32 = 0.15;
/// Samples per control step: EQ coefficients update at most this often.
const CHUNK: usize = 32;
/// Points of the EQ curve sent to the UI, log-spaced 20 Hz – 20 kHz.
const CURVE_POINTS: usize = 48;
/// Peak meters fall back by this time constant after a peak.
const METER_RELEASE_SECONDS: f32 = 0.4;
/// Bypass crossfade time.
const BYPASS_FADE_SECONDS: f32 = 0.02;
/// How far the bypass loudness match may move the dry signal, dB.
const MATCH_LIMIT_DB: f64 = 12.0;

/// Indices into the `meters` buffer (the UI reads the same layout).
pub mod meters {
    pub const IN_PEAK: usize = 0; // L, R: dBFS
    pub const OUT_PEAK: usize = 2; // L, R: dBFS
    pub const TRUE_PEAK: usize = 4; // dBTP, with a falling hold
    pub const TRUE_PEAK_MAX: usize = 5; // dBTP since playback started
    pub const MOMENTARY: usize = 6; // LUFS
    pub const SHORT_TERM: usize = 7; // LUFS
    pub const INTEGRATED: usize = 8; // LUFS since playback started
    pub const COMPRESSOR: usize = 9; // gain reduction, dB (≤ 0)
    pub const LIMITER: usize = 10; // gain reduction, dB (≤ 0)
    pub const LATENCY: usize = 11; // samples
    pub const CONFIDENCE: usize = 12; // how much of the learned spectrum is real, 0..1
    pub const BYPASS_MATCH: usize = 13; // dB applied to the dry signal in bypass
    pub const TRACKS: usize = 14; // tracks behind the genre's table (1: a reference, 0: none)
    pub const LEN: usize = 15;
}

/// The plugin's total latency in samples at `sample_rate`.
pub fn latency(sample_rate: f32) -> usize {
    warmth::LATENCY + Limiter::new(sample_rate).latency()
}

/// One side (mid or side) of the matching EQ.
///
/// Gains glide towards their targets, and the filters' coefficients move with them a
/// little every sample: designed once per chunk (32 samples) for where the gains will
/// be at its end, and interpolated linearly in between. Stepping them once per chunk
/// instead leaves a faint zipper in the top octave when the EQ moves (measured at
/// −71 dBFS on a tonal mix, budgets.rs "clicks").
#[derive(Clone, Copy)]
struct Eq {
    filters: [Biquad; 4],
    /// Per-sample change of each filter's [b0, b1, b2, a1, a2] within this chunk.
    deltas: [[f32; 5]; 4],
    moving: bool,
    gains: [f32; 4],
    targets: [f32; 4],
}

impl Eq {
    fn new() -> Self {
        Self {
            filters: [Biquad::default(); 4],
            deltas: [[0.0; 5]; 4],
            moving: false,
            gains: [0.0; 4],
            targets: [0.0; 4],
        }
    }

    /// Glides the gains towards their targets over the next chunk, and sets the
    /// filters to move to the matching coefficients by its end.
    fn glide(&mut self, k: f32, sample_rate: f64) {
        self.moving = false;
        for i in 0..4 {
            let before = self.gains[i];
            self.gains[i] += k * (self.targets[i] - self.gains[i]);
            if (self.targets[i] - self.gains[i]).abs() < 1e-3 {
                self.gains[i] = self.targets[i];
            }
            let c = &self.filters[i].coefficients;
            let now = [c.b[0], c.b[1], c.b[2], c.a[0], c.a[1]];
            let next = if self.gains[i] != before {
                let t = Coefficients::matched(matching::shape(i, self.gains[i]), sample_rate);
                [t.b[0], t.b[1], t.b[2], t.a[0], t.a[1]]
            } else {
                now
            };
            for j in 0..5 {
                self.deltas[i][j] = (next[j] - now[j]) / CHUNK as f32;
            }
            self.moving |= next != now;
        }
    }

    /// Straight to the targets, no glide: for the first chunk after `new` or `reset`,
    /// when there is no sound yet for a jump to be heard in.
    fn snap(&mut self, sample_rate: f64) {
        self.gains = self.targets;
        for (i, f) in self.filters.iter_mut().enumerate() {
            f.coefficients = Coefficients::matched(matching::shape(i, self.gains[i]), sample_rate);
        }
        self.deltas = [[0.0; 5]; 4];
        self.moving = false;
    }

    #[inline]
    fn tick(&mut self, x: f32) -> f32 {
        let mut y = x;
        for (f, d) in self.filters.iter_mut().zip(&self.deltas) {
            if self.moving {
                let c = &mut f.coefficients;
                c.b[0] += d[0];
                c.b[1] += d[1];
                c.b[2] += d[2];
                c.a[0] += d[3];
                c.a[1] += d[4];
            }
            y = f.tick(y);
        }
        y
    }
}

pub struct FinalCatPro {
    rate: f32,
    trim: Smoothed,

    analyzer: BandAnalyzer,
    learned: LongTermSpectrum,
    display: LongTermSpectrum,
    learn_alpha: f64,
    learning: bool,
    /// Set by a newly learned frame or a param change: correction and fit need
    /// redoing.
    dirty: bool,
    /// The spectrum the custom state holds ("learned"), or None. A fresh instance
    /// starts from it, and so does `reset`.
    seed: Option<LongTermSpectrum>,
    genre: usize,
    /// The reference track Custom matches, from the custom state.
    reference: Option<Reference>,
    depth: f32,
    offsets: [f32; 4],
    correction_mid: [f32; BANDS],
    mid: Eq,
    side: Eq,
    glide: f32,
    /// Samples left in the current control chunk. Chunks run on one grid through the
    /// whole stream, whatever the host's block size: restarting them every call made
    /// the EQ glide up to 32 times faster at a block size of 1.
    chunk_left: usize,
    /// Set by `new` and `reset`: the first chunk sets the EQ to the match at once.
    /// Gliding there from flat faded every play after a stop in.
    snap: bool,

    compressor: Compressor,
    warmth: Warmth,
    width: Smoothed,
    mono_below: f32,
    side_high_pass: [Biquad; 2],
    /// 1 while Mono Below is on, gliding to 0 (the side unfiltered) at 0 Hz.
    mono_engaged: Smoothed,
    limiter: Limiter,

    dry: [Vec<f32>; 2],
    dry_pos: usize,
    bypass: Smoothed,
    match_gain: Smoothed,
    out_meter: LoudnessMeter,
    wet_meter: LoudnessMeter,
    dry_meter: LoudnessMeter,
    out_true_peak: [TruePeak; 2],
    in_peak: [f32; 2],
    out_peak: [f32; 2],
    true_peak_hold: f32,
    true_peak_max: f32,
    compressor_hold: f32,
    limiter_hold: f32,
    meter_fall: f32,
    playing: bool,
    /// The loudness readings changed (a new 100 ms step) since the meters last showed
    /// them; and the same for the display spectrum (a new analyser frame). Working
    /// them out costs a pass over the 4000-bin loudness histogram and 110 logarithms
    /// and powers, too much for every call at a block size of 1.
    loudness_due: bool,
    bars_due: bool,

    meters: SharedBuffer,
    spectrum: SharedBuffer,
    learned_view: SharedBuffer,
    target_view: SharedBuffer,
    eq_view: SharedBuffer,
    curve_view: SharedBuffer,
    state_text: Box<[u8]>,
    restored: bool,
}

impl Plugin for FinalCatPro {
    const NUM_PARAMS: i32 = params::BYPASS as i32 + 1;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let analyzer = BandAnalyzer::new(sample_rate);
        let learn_alpha = analyzer.hop() as f64 / (LEARN_SECONDS * sample_rate as f64);
        let limiter = Limiter::new(sample_rate);
        let total_latency = warmth::LATENCY + limiter.latency();
        let mut plugin = Self {
            rate: sample_rate,
            trim: Smoothed::new(db_to_gain(host.param(params::TRIM)), 0.02, sample_rate),
            analyzer,
            learned: LongTermSpectrum::default(),
            display: LongTermSpectrum::default(),
            learn_alpha,
            learning: true,
            dirty: true,
            seed: None,
            genre: 0,
            reference: None,
            depth: 1.0,
            offsets: [0.0; 4],
            correction_mid: [0.0; BANDS],
            mid: Eq::new(),
            side: Eq::new(),
            glide: 1.0 - (-(CHUNK as f32) / (EQ_GLIDE_SECONDS * sample_rate)).exp(),
            chunk_left: 0,
            snap: true,
            compressor: Compressor::new(sample_rate),
            warmth: Warmth::new(sample_rate, host.param(params::WARMTH)),
            width: Smoothed::new(host.param(params::WIDTH), 0.02, sample_rate),
            mono_below: -1.0,
            side_high_pass: [Biquad::default(); 2],
            mono_engaged: Smoothed::new(
                if host.param(params::MONO_BELOW) > 0.0 {
                    1.0
                } else {
                    0.0
                },
                0.02,
                sample_rate,
            ),
            limiter,
            dry: [vec![0.0; total_latency + 1], vec![0.0; total_latency + 1]],
            dry_pos: 0,
            bypass: Smoothed::new(
                host.param(params::BYPASS),
                BYPASS_FADE_SECONDS / 3.0,
                sample_rate,
            ),
            match_gain: Smoothed::new(1.0, 0.3, sample_rate),
            out_meter: LoudnessMeter::new(sample_rate),
            wet_meter: LoudnessMeter::new(sample_rate),
            dry_meter: LoudnessMeter::new(sample_rate),
            out_true_peak: [TruePeak::new(), TruePeak::new()],
            in_peak: [0.0; 2],
            out_peak: [0.0; 2],
            true_peak_hold: 0.0,
            true_peak_max: 0.0,
            compressor_hold: 0.0,
            limiter_hold: 0.0,
            meter_fall: 0.0,
            playing: false,
            loudness_due: true,
            bars_due: true,
            meters: SharedBuffer::expose("meters", meters::LEN).0,
            spectrum: SharedBuffer::expose("spectrum", 16).0,
            learned_view: SharedBuffer::expose("learned", 2 * BANDS).0,
            target_view: SharedBuffer::expose("target", 3 * BANDS).0,
            eq_view: SharedBuffer::expose("eq", 8 + BANDS).0,
            curve_view: SharedBuffer::expose("curve", CURVE_POINTS).0,
            state_text: vec![0; 4096].into_boxed_slice(),
            restored: false,
        };
        plugin.meter_fall = (-1.0 / (METER_RELEASE_SECONDS * sample_rate)).exp();
        plugin.read_params(host);
        plugin.update_side_high_pass(host.param(params::MONO_BELOW));
        plugin
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.read_params(host);
        let playing = host.transport().position_quarters.is_some();
        if playing && !self.playing {
            // A new pass over the song: integrated loudness and max true peak restart.
            self.out_meter.reset_integrated();
            self.true_peak_max = 0.0;
            self.loudness_due = true;
        }
        self.playing = playing;

        let frames = audio.frames();
        let sample_rate = self.rate as f64;
        let mut block_in = [0.0_f32; 2];
        let mut start = 0;
        while start < frames {
            if self.chunk_left == 0 {
                // A new chunk: the control work for the next CHUNK samples of the stream.
                if self.dirty {
                    self.rematch();
                }
                if self.snap {
                    self.snap = false;
                    self.mid.snap(sample_rate);
                    self.side.snap(sample_rate);
                } else {
                    self.mid.glide(self.glide, sample_rate);
                    self.side.glide(self.glide, sample_rate);
                }
                self.update_side_high_pass(host.param(params::MONO_BELOW));
                self.chunk_left = CHUNK;
            }
            let end = (start + self.chunk_left).min(frames);
            self.chunk_left -= end - start;
            for i in start..end {
                let (raw_l, raw_r) = (finite(audio.in_left[i]), finite(audio.in_right[i]));
                block_in = [block_in[0].max(raw_l.abs()), block_in[1].max(raw_r.abs())];
                let (l, r) = self.process_frame(raw_l, raw_r);
                audio.out_left[i] = l;
                audio.out_right[i] = r;
            }
            start = end;
        }

        // A fault disables the device; a broken state is better cleared quietly.
        if audio
            .out_left
            .iter()
            .chain(audio.out_right.iter())
            .any(|s| !s.is_finite())
        {
            audio.out_left.fill(0.0);
            audio.out_right.fill(0.0);
            self.reset();
        }
        self.update_meters(block_in, frames);
    }

    /// Back to exactly what a fresh instance with the same params and custom state
    /// would be. The host resets on every stop and around offline renders, so
    /// anything kept here (a spectrum learned since the last save, a loudness
    /// reading, a glide) would make the next play differ from the render.
    fn reset(&mut self) {
        // Learning starts over from the saved spectrum, or from nothing.
        match &self.seed {
            Some(seed) => self.learned = seed.clone(),
            None => self.learned.clear(),
        }
        self.restored = self.seed.is_some();
        self.display.clear();
        self.analyzer.reset();
        self.dirty = true;
        self.correction_mid = [0.0; BANDS];
        // A fresh EQ, set straight to the match at the first chunk.
        self.mid = Eq::new();
        self.side = Eq::new();
        self.chunk_left = 0;
        self.snap = true;

        self.trim.settle();
        self.compressor.reset();
        self.warmth.reset();
        self.width.settle();
        for f in &mut self.side_high_pass {
            f.reset();
        }
        // Designed again from the param at the next chunk, as `new` does.
        self.mono_below = -1.0;
        self.mono_engaged.settle();
        self.limiter.reset();

        for d in &mut self.dry {
            d.fill(0.0);
        }
        self.dry_pos = 0;
        self.bypass.settle();
        self.match_gain.set_immediate(1.0);
        self.out_meter.reset();
        self.wet_meter.reset();
        self.dry_meter.reset();
        for t in &mut self.out_true_peak {
            t.reset();
        }
        self.in_peak = [0.0; 2];
        self.out_peak = [0.0; 2];
        self.true_peak_hold = 0.0;
        self.true_peak_max = 0.0;
        self.compressor_hold = 0.0;
        self.limiter_hold = 0.0;
        self.playing = false;
        self.loudness_due = true;
        self.bars_due = true;
    }

    fn state_changed(&mut self, state: &State) {
        // The reference always follows the state: loaded, replaced or cleared.
        let reference = state
            .string("reference", &mut self.state_text)
            .and_then(|text| {
                let (mut mid, mut side) = ([0.0_f32; BANDS], [0.0_f32; BANDS]);
                parse_learned(text, &mut mid, &mut side).map(|_| Reference::new(&mid, &side))
            });
        if reference.is_some() || self.reference.is_some() {
            self.reference = reference;
            self.dirty = true;
        }

        // The saved spectrum, if there is a valid one: what a fresh instance (a
        // reload, an offline render) and every reset start from.
        self.seed = state
            .string("learned", &mut self.state_text)
            .and_then(|text| {
                let (mut mid, mut side) = ([0.0_f32; BANDS], [0.0_f32; BANDS]);
                parse_learned(text, &mut mid, &mut side).map(|confidence| {
                    let mut seed = LongTermSpectrum::default();
                    seed.restore(&mid, &side);
                    seed.confidence = confidence as f64;
                    seed
                })
            });

        // Once running, it only replaces the learned one while Learn is off; with
        // Learn on, what this instance hears wins over an older save.
        if self.restored && self.learning {
            return;
        }
        if let Some(seed) = &self.seed {
            self.learned = seed.clone();
            self.restored = true;
            self.dirty = true;
        }
    }
}

impl FinalCatPro {
    /// What the UI sees in an exposed buffer, by name (for tests and tools).
    pub fn view(&self, name: &str) -> &[f32] {
        match name {
            "meters" => self.meters.as_slice(),
            "spectrum" => self.spectrum.as_slice(),
            "learned" => self.learned_view.as_slice(),
            "target" => self.target_view.as_slice(),
            "eq" => self.eq_view.as_slice(),
            "curve" => self.curve_view.as_slice(),
            _ => &[],
        }
    }

    fn read_params(&mut self, host: &Host) {
        self.trim.set_target(db_to_gain(host.param(params::TRIM)));
        let genre = (host.param(params::GENRE).round().max(0.0) as usize).min(params::CUSTOM);
        let depth = host.param(params::DEPTH);
        let learning = host.param(params::LEARN) >= 0.5;
        let offsets = params::OFFSETS.map(|id| host.param(id));
        if genre != self.genre
            || depth != self.depth
            || offsets != self.offsets
            || learning != self.learning
        {
            self.dirty = true;
        }
        self.genre = genre;
        self.depth = depth;
        self.offsets = offsets;
        self.learning = learning;
        self.compressor.set_amount(host.param(params::GLUE));
        self.warmth.set_amount(host.param(params::WARMTH));
        self.width.set_target(host.param(params::WIDTH));
        self.limiter
            .set_ceiling(db_to_gain(host.param(params::CEILING)));
        self.bypass
            .set_target(if host.param(params::BYPASS) >= 0.5 {
                1.0
            } else {
                0.0
            });
    }

    /// Mono below the crossover: a 4th-order (Linkwitz–Riley) high-pass on the side
    /// signal. At 0 Hz the filtered side crossfades (20 ms) back to the unfiltered
    /// one, so "off" is exactly off; the filter itself never goes below 5 Hz.
    fn update_side_high_pass(&mut self, hz: f32) {
        self.mono_engaged
            .set_target(if hz > 0.0 { 1.0 } else { 0.0 });
        let hz = hz.max(5.0);
        if (hz - self.mono_below).abs() < 0.5 {
            return;
        }
        self.mono_below = hz;
        let c = Coefficients::matched(
            Shape::HighPass {
                hz: hz as f64,
                q: std::f64::consts::FRAC_1_SQRT_2,
            },
            self.rate as f64,
        );
        for f in &mut self.side_high_pass {
            f.coefficients = c;
        }
    }

    /// What the mix is matched to: the genre's table, or the reference in Custom
    /// (None while Custom has no reference yet). Mid, then side (None: leave it be).
    fn target(&self) -> Option<(&Percentiles, Option<&Percentiles>)> {
        if self.genre == params::CUSTOM {
            let r = self.reference.as_ref()?;
            Some((&r.mid, r.side.as_ref()))
        } else {
            let table = &GENRES[self.genre];
            Some((&table.mid, Some(&table.side)))
        }
    }

    /// Correction and fit from the learned spectrum and the target.
    fn rematch(&mut self) {
        self.dirty = false;
        let (mut mid, mut side) = ([0.0_f32; BANDS], [0.0_f32; BANDS]);
        self.learned.values(&mut mid, &mut side);
        let weights = matching::fit_weights();
        let sample_rate = self.rate as f64;
        let mut fitted = [[0.0_f32; 4]; 2];
        let mut correction_side = [0.0_f32; BANDS];
        let target = self.target();
        let target_mid = target.map(|(m, _)| *m);
        let target_side = target.and_then(|(_, s)| s.copied());
        if let (Some(target_mid), true) = (target_mid, self.learned.confidence > 0.0) {
            // A half-learned spectrum is half trusted: the correction grows with it.
            let trust = (self.learned.confidence as f32).min(1.0);
            matching::correction(&mid, &target_mid, &mut self.correction_mid);
            if let Some(target_side) = target_side {
                matching::correction(&side, &target_side, &mut correction_side);
            }
            for c in self
                .correction_mid
                .iter_mut()
                .chain(correction_side.iter_mut())
            {
                *c *= trust;
            }
            fitted[0] = matching::fit(&self.correction_mid, &weights, sample_rate);
            fitted[1] = matching::fit(&correction_side, &weights, sample_rate);
        } else {
            self.correction_mid = [0.0; BANDS];
        }
        for i in 0..4 {
            self.mid.targets[i] = self.depth * fitted[0][i] + self.offsets[i];
            self.side.targets[i] = self.depth * fitted[1][i] + self.offsets[i];
        }

        // The views that only change here.
        let learned = self.learned_view.as_mut_slice();
        learned[..BANDS].copy_from_slice(&mid);
        learned[BANDS..].copy_from_slice(&side);
        // No target: −100 dB, which the UI doesn't draw.
        let rows = target_mid.unwrap_or([[-100.0; BANDS]; 3]);
        let view = self.target_view.as_mut_slice();
        for (row, values) in rows.iter().enumerate() {
            view[row * BANDS..(row + 1) * BANDS].copy_from_slice(values);
        }
        let eq = self.eq_view.as_mut_slice();
        eq[..4].copy_from_slice(&self.mid.targets);
        eq[4..8].copy_from_slice(&self.side.targets);
        eq[8..].copy_from_slice(&self.correction_mid);
        let curve = self.curve_view.as_mut_slice();
        curve.fill(0.0);
        for (i, &gain) in self.mid.targets.iter().enumerate() {
            let c = Coefficients::matched(matching::shape(i, gain), sample_rate);
            for (p, value) in curve.iter_mut().enumerate() {
                *value += c.response_db(curve_hz(p), sample_rate) as f32;
            }
        }
    }

    #[inline]
    fn process_frame(&mut self, raw_l: f32, raw_r: f32) -> (f32, f32) {
        // Dry path for Bypass: the raw input, delayed by the latency.
        let len = self.dry[0].len();
        self.dry[0][self.dry_pos] = raw_l;
        self.dry[1][self.dry_pos] = raw_r;
        self.dry_pos = (self.dry_pos + 1) % len;
        let (dry_l, dry_r) = (self.dry[0][self.dry_pos], self.dry[1][self.dry_pos]);

        let trim = self.trim.tick();
        let (l, r) = (raw_l * trim, raw_r * trim);

        if let Some(frame) = self.analyzer.push(l, r) {
            // Only a frame that changes the learned spectrum needs a new match (`add`
            // skips silent ones).
            if self.learning && audible(&frame) {
                self.learned.add(&frame, self.learn_alpha);
                self.dirty = true;
            }
            self.display.add(&frame, DISPLAY_ALPHA);
            self.bars_due = true;
        }

        // Matching EQ, in mid/side.
        let m = self.mid.tick(0.5 * (l + r));
        let s = self.side.tick(0.5 * (l - r));
        let (l, r) = self.compressor.tick(m + s, m - s);
        let (l, r) = self.warmth.tick(l, r);

        // Width, with the side high-passed (mono bass).
        let m = 0.5 * (l + r);
        let side = 0.5 * (l - r);
        let first = self.side_high_pass[0].tick(side);
        let filtered = self.side_high_pass[1].tick(first);
        let s = (side + self.mono_engaged.tick() * (filtered - side)) * self.width.tick();
        let (wet_l, wet_r) = self.limiter.tick(m + s, m - s);

        // Bypass: the dry signal at the wet signal's loudness, crossfaded.
        if self.wet_meter.tick(wet_l, wet_r) & self.dry_meter.tick(dry_l, dry_r) {
            let (wet, dry) = (self.wet_meter.short_term(), self.dry_meter.short_term());
            if wet > -60.0 && dry > -60.0 {
                self.match_gain.set_target(db_to_gain(
                    (wet - dry).clamp(-MATCH_LIMIT_DB, MATCH_LIMIT_DB) as f32,
                ));
            }
        }
        let mix = self.bypass.tick();
        let g = self.match_gain.tick();
        let out_l = wet_l + mix * (g * dry_l - wet_l);
        let out_r = wet_r + mix * (g * dry_r - wet_r);

        self.loudness_due |= self.out_meter.tick(out_l, out_r);
        let tp = self.out_true_peak[0]
            .tick(out_l)
            .max(self.out_true_peak[1].tick(out_r));
        self.true_peak_hold = (self.true_peak_hold * self.meter_fall).max(tp);
        self.true_peak_max = self.true_peak_max.max(tp);
        self.out_peak = [
            (self.out_peak[0] * self.meter_fall).max(out_l.abs()),
            (self.out_peak[1] * self.meter_fall).max(out_r.abs()),
        ];
        (out_l, out_r)
    }

    fn update_meters(&mut self, block_in: [f32; 2], frames: usize) {
        // The held peaks fall towards 0 in silence; stop them before they reach the
        // slow denormal range (they are meters only, and 1e-15 is −300 dBFS).
        let [out_l, out_r] = &mut self.out_peak;
        for hold in [&mut self.true_peak_hold, out_l, out_r] {
            if *hold < 1e-15 {
                *hold = 0.0;
            }
        }
        let fall = self.meter_fall.powi(frames as i32);
        self.in_peak = [
            (self.in_peak[0] * fall).max(block_in[0]),
            (self.in_peak[1] * fall).max(block_in[1]),
        ];
        // Gain reduction: the deepest since the last block, released like the peaks.
        let release = |hold: f32, now: f32| now.min(hold * fall);
        self.compressor_hold = release(self.compressor_hold, self.compressor.take_reduction_db());
        self.limiter_hold = release(self.limiter_hold, self.limiter.take_reduction_db());

        let db = |x: f32| (20.0 * x.max(1e-6).log10()).max(-120.0);
        let lufs = |x: f64| (x as f32).max(-120.0);
        let tracks = match (self.genre == params::CUSTOM, &self.reference) {
            (false, _) => GENRES[self.genre].tracks as f32,
            (true, Some(_)) => 1.0,
            (true, None) => 0.0,
        };
        let m = self.meters.as_mut_slice();
        m[meters::IN_PEAK] = db(self.in_peak[0]);
        m[meters::IN_PEAK + 1] = db(self.in_peak[1]);
        m[meters::OUT_PEAK] = db(self.out_peak[0]);
        m[meters::OUT_PEAK + 1] = db(self.out_peak[1]);
        m[meters::TRUE_PEAK] = db(self.true_peak_hold);
        m[meters::TRUE_PEAK_MAX] = db(self.true_peak_max);
        if self.loudness_due {
            self.loudness_due = false;
            m[meters::MOMENTARY] = lufs(self.out_meter.momentary());
            m[meters::SHORT_TERM] = lufs(self.out_meter.short_term());
            m[meters::INTEGRATED] = lufs(self.out_meter.integrated());
        }
        m[meters::COMPRESSOR] = self.compressor_hold;
        m[meters::LIMITER] = self.limiter_hold;
        m[meters::LATENCY] = (self.dry[0].len() - 1) as f32;
        m[meters::CONFIDENCE] = self.learned.confidence as f32;
        m[meters::BYPASS_MATCH] = db(self.match_gain.value());
        m[meters::TRACKS] = tracks;

        if !self.bars_due {
            return;
        }
        self.bars_due = false;
        // 16 bars from the 31 bands: pairs, power-summed; the last band alone.
        let (mut mid, mut side) = ([0.0_f32; BANDS], [0.0_f32; BANDS]);
        self.display.values(&mut mid, &mut side);
        for (bar, value) in self.spectrum.as_mut_slice().iter_mut().enumerate() {
            let a = mid[2 * bar];
            let b = if 2 * bar + 1 < BANDS {
                mid[2 * bar + 1]
            } else {
                -200.0
            };
            *value = 10.0 * (10f32.powf(a / 10.0) + 10f32.powf(b / 10.0)).log10();
        }
    }
}

/// Frequency of point `p` of the UI's EQ curve.
pub fn curve_hz(p: usize) -> f64 {
    20.0 * 1000f64.powf(p as f64 / (CURVE_POINTS - 1) as f64)
}

/// Parses "m0,…,m30,s0,…,s30[,confidence]" (dB, then 0..1) without allocating.
/// Returns the confidence (1 if not given), or None if malformed. The confidence
/// makes a restored match exactly the one that was frozen: a spectrum learned for
/// 30 s is trusted 98%, and so is its reload.
fn parse_learned(text: &[u8], mid: &mut [f32; BANDS], side: &mut [f32; BANDS]) -> Option<f32> {
    let text = core::str::from_utf8(text).ok()?;
    let mut count = 0;
    let mut confidence = 1.0;
    for (i, part) in text.trim().trim_matches('"').split(',').enumerate() {
        let v = part.trim().parse::<f32>().ok()?;
        if !v.is_finite() || i > 2 * BANDS {
            return None;
        }
        if i < BANDS {
            mid[i] = v.clamp(-100.0, 20.0);
        } else if i < 2 * BANDS {
            side[i - BANDS] = v.clamp(-100.0, 20.0);
        } else {
            confidence = v.clamp(0.0, 1.0);
        }
        count += 1;
    }
    (count >= 2 * BANDS).then_some(confidence)
}

#[inline]
fn finite(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

/// Band centres, for tests and tools.
pub fn band_hz(b: usize) -> f64 {
    band_centre(b)
}

nxs::export_effect!(FinalCatPro);
