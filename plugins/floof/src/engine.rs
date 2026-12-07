//! Floof's spectral engine: STFT in, one wet spectrum per bin, WOLA out.
//!
//! The design and its sources are in `docs/floof/design.md`; section numbers below
//! refer to it.
//!
//! ```text
//!  in ─► ring ─► window ─► FFT ─► |X|, φ, ω ─► onsets ─► freeze ─► Blur ─► Smear ─► trim
//!                                                                              │ T_c[k]
//!  out ◄─ OLA ◄─ window ◄─ IFFT ◄─ Shatter ◄─ phases: live bins keep φ, the rest ─┘
//!                                            advance at ω, locked to their peak
//! ```
//!
//! A frame is cut every hop R = N/4 samples and its work is split into eight jobs,
//! one every R/8 samples (§10), counted in samples across calls: whatever the block
//! sizes, the same jobs run at the same samples, so the output is identical. A
//! frame's output joins the overlap-add one hop after the frame ends, which makes the
//! latency N + R.

use crate::kernels::Kernels;
use nxs_dsp::KWeighting;
use nxs_dsp::level_match::LevelTracker;
use nxs_dsp::phase::princarg;
use nxs_dsp::stft;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Jobs per frame (§10).
pub const JOBS: usize = 8;
/// Frames of magnitudes kept for a freeze capture (§6), and how many it averages.
pub const HISTORY: usize = 12;
pub const CAPTURE: usize = 6;
/// Fewer clean frames than this, and a capture takes every loud frame instead.
pub const MIN_CLEAN: usize = 2;
/// Freeze crossfade, seconds.
pub const FREEZE_FADE: f32 = 0.15;
/// Smear's decay time limits, seconds (§7). Below the minimum only at Smear 0 (off).
pub const T60_MIN: f32 = 0.05;
pub const T60_MAX: f32 = 30.0;
/// Tilt's exponent at ±100 %: T60 scales by (f / 1 kHz)^(tilt · 0.75).
pub const TILT_EXPONENT: f32 = 0.75;
/// The level trim only reduces, by this much at most, dB (§7).
pub const TRIM_RANGE_DB: f32 = 12.0;
/// Shatter: copies per peak region and the largest spread, semitones (§8).
pub const COPIES: usize = 3;
pub const SPREAD_SEMITONES: f32 = 2.0;
const SHATTER_SEED: u32 = 0x5EED_F100;
/// Frozen bins whose neighbours' frequencies differ by this many bins on average
/// start to be dithered, and are fully dithered (±½ bin) from the second (§6).
const NOISY_FROM: f32 = 0.1;
const NOISY_AT: f32 = 0.4;
/// Seeds the frequency dither of incoherent frozen bins (§6).
const DITHER_SEED: u32 = 0xF4EE_2E00;
/// Onsets (§9): frames in the moving median, its factor, a floor on the flux (the
/// mean rise per bin, dB), the rise that flags a bin (6 dB), the quietest bin that
/// can be flagged, and the floor added to every power before taking its log
/// (−100 dB; powers where a full-scale sine reads 1).
const MEDIAN_FRAMES: usize = 8;
const ONSET_RATIO: f32 = 1.5;
const ONSET_FLOOR: f32 = 1.0;
const LOG_FLOOR: f32 = 1e-10;
const FLAG_RISE: f32 = 4.0;
const FLAG_FLOOR: f32 = 1e-9;
/// A frame is loud enough to capture above −60 dBFS mean square (both channels).
const LOUD: f32 = 1e-6;
/// Recursive states below this, relative to a full-scale sine's bin magnitude, are
/// zero (−200 dB; §10, "Denormals").
const FLUSH: f32 = 1e-10;
/// Params are smoothed per frame with this time constant, seconds.
const PARAM_SMOOTHING: f32 = 0.05;
/// Display: log bands from 20 Hz to 20 kHz, and its floor, dB.
pub const BANDS: usize = 192;
pub const DISPLAY_FLOOR_DB: f32 = -120.0;

/// What the user set, as plain values (read from the host once per block).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub freeze: bool,
    /// Smear's T60 at 1 kHz, seconds; 0 is off.
    pub smear: f32,
    /// −1 … +1.
    pub tilt: f32,
    /// Seconds; 0 is off.
    pub blur: f32,
    /// 0 … 1.
    pub shatter: f32,
    /// Transients: true is Keep, false is Smear.
    pub keep_transients: bool,
    /// Shatter's largest distance at 100 %, semitones. Not a param: the plugin uses
    /// [`SPREAD_SEMITONES`], 2, chosen over 5 by the listening check (§15, pair 3).
    pub spread_semitones: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            freeze: false,
            smear: 0.0,
            tilt: 0.0,
            blur: 0.0,
            shatter: 0.0,
            keep_transients: true,
            spread_semitones: SPREAD_SEMITONES,
        }
    }
}

/// A per-frame one-pole that lands exactly on its target (as `nxs_dsp::Smoothed`).
#[derive(Clone, Copy, Debug)]
struct FrameSmoother {
    value: f32,
    target: f32,
    coefficient: f32,
}

impl FrameSmoother {
    fn new(value: f32, frame_rate: f32) -> Self {
        Self {
            value,
            target: value,
            coefficient: 1.0 - (-1.0 / (PARAM_SMOOTHING * frame_rate)).exp(),
        }
    }
    fn tick(&mut self) -> f32 {
        let next = self.value + (self.target - self.value) * self.coefficient;
        self.value = if next == self.value || (self.target - next).abs() < 1e-5 {
            self.target
        } else {
            next
        };
        self.value
    }
}

/// One frame of the freeze history (§6).
#[derive(Clone)]
struct Snapshot {
    mag: [Box<[f32]>; 2],
    /// Phase-increment deviation of the reference channel, radians per hop.
    deviation: Box<[f32]>,
    /// Phase offset to the region's peak, and each channel's offset to the reference.
    to_peak: Box<[f32]>,
    to_reference: [Box<[f32]>; 2],
    clean: bool,
    loud: bool,
}

/// Per-bin phase state of the synthesised bins (§5).
#[derive(Clone)]
struct PhaseParams {
    omega: Box<[f32]>,
    to_peak: Box<[f32]>,
    to_reference: [Box<[f32]>; 2],
}

impl PhaseParams {
    fn new(bins: usize) -> Self {
        Self {
            omega: zeros(bins),
            to_peak: zeros(bins),
            to_reference: [zeros(bins), zeros(bins)],
        }
    }
    fn clear(&mut self) {
        self.omega.fill(0.0);
        self.to_peak.fill(0.0);
        for d in &mut self.to_reference {
            d.fill(0.0);
        }
    }
}

fn zeros(n: usize) -> Box<[f32]> {
    vec![0.0; n].into_boxed_slice()
}

/// Everything the engine remembers: cloneable, so a measurement can run the same
/// state through both kernels (§14 P1a).
#[derive(Clone)]
pub struct State {
    // Sizes and tables.
    pub n: usize,
    pub hop: usize,
    pub bins: usize,
    sample_rate: f32,
    window: Box<[f32]>,
    /// The WOLA gain derived from the window (§3).
    gain: f32,
    /// Per-bin K-weighting power gain, and ln(f / 1 kHz) for Tilt.
    k_weight: Box<[f32]>,
    log_f: Box<[f32]>,
    band_lo: Box<[u16]>,
    band_hi: Box<[u16]>,
    /// Magnitude of a full-scale sine's bin (N/4): the reference level.
    full_scale: f32,

    // Time.
    input: [Box<[f32]>; 2],
    ola: [Box<[f32]>; 2],
    mask: usize,
    now: u64,
    /// Samples since the last job, and the next job.
    since_job: usize,
    next_job: usize,
    frame_start: u64,
    frames: u64,

    // The frame being worked on.
    pub frame: [Box<[f32]>; 2],
    pub re: [Box<[f32]>; 2],
    pub im: [Box<[f32]>; 2],
    pub power: [Box<[f32]>; 2],
    pub mag: [Box<[f32]>; 2],
    pub phase: [Box<[f32]>; 2],
    previous_phase: [Box<[f32]>; 2],
    /// The louder channel per bin (0 or 1).
    reference: Box<[u8]>,
    /// This frame's measured phase parameters (§5), from the analysis.
    now_params: PhaseParams,
    deviation: Box<[f32]>,
    /// Region peak per bin, for analysis and for the target.
    peak_of: Box<[u16]>,
    peaks: Box<[u16]>,
    peak_count: usize,
    region_start: Box<[u16]>,
    region_end: Box<[u16]>,

    // Onsets (§9).
    previous_power: Box<[f32]>,
    flux_history: [f32; MEDIAN_FRAMES],
    flux_pos: usize,
    flag: Box<[u8]>,
    /// This frame's kept transient bins (Transients: Keep), which pass untouched.
    kept: Box<[u8]>,
    onset_hold: u8,

    // Freeze (§6).
    history: Box<[Snapshot]>,
    history_pos: usize,
    history_len: usize,
    captured: bool,
    freeze_mag: [Box<[f32]>; 2],
    freeze_params: PhaseParams,
    pub freeze_amount: f32,

    // Blur, Smear and the level (§7).
    blur: [Box<[f32]>; 2],
    hold: [Box<[f32]>; 2],
    source: [Box<[f32]>; 2],
    decay: Box<[f32]>,
    decay_for: (f32, f32),
    tracker: LevelTracker,
    pub trim_db: f32,

    // The wet spectrum.
    pub target: [Box<[f32]>; 2],
    pub live_power: [Box<[f32]>; 2],
    pub live: Box<[u8]>,
    stored: PhaseParams,
    /// Last output phase per bin, of the reference (§5).
    last_phase: Box<[f32]>,
    pub synth_phase: [Box<[f32]>; 2],
    shatter_power: [Box<[f32]>; 2],
    best: Box<[f32]>,
    source_bin: Box<[u16]>,
    quarter_turns: Box<[u8]>,
    original_share: Box<[f32]>,
    /// Each copy's shift in bins and rotation in quarter turns, per (peak bin,
    /// copy). Every rotation advances by its shift every hop, whether its peak is
    /// sounding or not: so a copy whose shift changes keeps its phase, and the
    /// rotations never depend on what played before (§8).
    copy_shift: Box<[i16]>,
    copy_turns: Box<[u8]>,
    copy_spread: f32,

    // Params.
    targets: Settings,
    smear: FrameSmoother,
    tilt: FrameSmoother,
    blur_time: FrameSmoother,
    shatter: FrameSmoother,
    settings: Settings,

    // Display.
    pub display_live: Box<[f32]>,
    pub display_wet: Box<[f32]>,
}

pub struct Engine<K: Kernels> {
    pub state: State,
    kernels: K,
}

/// FFT size for a sample rate: 2048 up to 48 kHz, scaled with the rate above, so a
/// hop stays about 10.7 ms (§2).
pub fn fft_size(sample_rate: f32) -> usize {
    if sample_rate <= 50_000.0 {
        2048
    } else if sample_rate <= 100_000.0 {
        4096
    } else {
        8192
    }
}

/// The latency, samples: N + R (§10).
pub fn latency(sample_rate: f32) -> usize {
    let n = fft_size(sample_rate);
    n + n / 4
}

impl<K: Kernels> Engine<K> {
    pub fn new(sample_rate: f32, settings: Settings) -> Self {
        let n = fft_size(sample_rate);
        let hop = n / 4;
        let bins = n / 2 + 1;
        let window64 = stft::hann(n);
        let (_, gain) = stft::wola_gain(&window64, hop, 1e-9).expect("Hann² at N/4 is COLA");
        let window: Box<[f32]> = window64.iter().map(|&w| w as f32).collect();
        let k = KWeighting::new(sample_rate as f64);
        let hz = |b: usize| b as f64 * sample_rate as f64 / n as f64;
        let k_weight = (0..bins)
            .map(|b| k.power_gain(hz(b).max(1.0), sample_rate as f64) as f32)
            .collect();
        let log_f = (0..bins)
            .map(|b| (hz(b.max(1)) / 1000.0).ln() as f32)
            .collect();
        let (band_lo, band_hi) = bands(n, sample_rate);
        let frame_rate = sample_rate / hop as f32;
        let ring = 2 * n;
        let snapshot = || Snapshot {
            mag: [zeros(bins), zeros(bins)],
            deviation: zeros(bins),
            to_peak: zeros(bins),
            to_reference: [zeros(bins), zeros(bins)],
            clean: false,
            loud: false,
        };
        let pair = || [zeros(bins), zeros(bins)];
        let state = State {
            n,
            hop,
            bins,
            sample_rate,
            window,
            gain: gain as f32,
            k_weight,
            log_f,
            band_lo,
            band_hi,
            full_scale: n as f32 / 4.0,
            input: [zeros(ring), zeros(ring)],
            ola: [zeros(ring), zeros(ring)],
            mask: ring - 1,
            now: 0,
            since_job: 0,
            next_job: 0,
            frame_start: 0,
            frames: 0,
            frame: [zeros(n), zeros(n)],
            re: pair(),
            im: pair(),
            power: pair(),
            mag: pair(),
            phase: pair(),
            previous_phase: pair(),
            reference: vec![0; bins].into(),
            now_params: PhaseParams::new(bins),
            deviation: zeros(bins),
            peak_of: (0..bins as u16).collect(),
            peaks: vec![0; bins].into(),
            peak_count: 0,
            region_start: vec![0; bins].into(),
            region_end: vec![0; bins].into(),
            previous_power: zeros(bins),
            flux_history: [0.0; MEDIAN_FRAMES],
            flux_pos: 0,
            flag: vec![0; bins].into(),
            kept: vec![0; bins].into(),
            onset_hold: 0,
            history: (0..HISTORY).map(|_| snapshot()).collect(),
            history_pos: 0,
            history_len: 0,
            captured: false,
            freeze_mag: pair(),
            freeze_params: PhaseParams::new(bins),
            freeze_amount: if settings.freeze { 1.0 } else { 0.0 },
            blur: pair(),
            hold: pair(),
            source: pair(),
            decay: zeros(bins),
            decay_for: (-1.0, 0.0),
            tracker: LevelTracker::new(sample_rate, hop, 0.0, TRIM_RANGE_DB, 0.0),
            trim_db: 0.0,
            target: pair(),
            live_power: pair(),
            live: vec![0; bins].into(),
            stored: PhaseParams::new(bins),
            last_phase: zeros(bins),
            synth_phase: pair(),
            shatter_power: pair(),
            best: zeros(bins),
            source_bin: vec![0; bins].into(),
            quarter_turns: vec![0; bins].into(),
            original_share: zeros(bins),
            copy_shift: vec![0; bins * COPIES].into(),
            copy_turns: vec![0; bins * COPIES].into(),
            copy_spread: 0.0,
            targets: settings,
            smear: FrameSmoother::new(settings.smear, frame_rate),
            tilt: FrameSmoother::new(settings.tilt, frame_rate),
            blur_time: FrameSmoother::new(settings.blur, frame_rate),
            shatter: FrameSmoother::new(settings.shatter, frame_rate),
            settings,
            display_live: vec![DISPLAY_FLOOR_DB; BANDS].into(),
            display_wet: vec![DISPLAY_FLOOR_DB; BANDS].into(),
        };
        Self {
            state,
            kernels: K::new(n),
        }
    }

    /// Another engine with the same state and other kernels (§14 P1).
    pub fn with_state<L: Kernels>(&self) -> Engine<L> {
        Engine {
            state: self.state.clone(),
            kernels: L::new(self.state.n),
        }
    }

    /// The settings to move towards; read at the next frame.
    pub fn set(&mut self, settings: Settings) {
        self.state.targets = settings;
    }

    /// Back to what `new` built for the settings last given.
    pub fn reset(&mut self) {
        let targets = self.state.targets;
        let rate = self.state.sample_rate;
        // Rebuilding allocates; reset() runs between blocks, but the rule is no
        // allocation outside `new`, so every field is cleared in place instead.
        let s = &mut self.state;
        for c in 0..2 {
            for buffer in [
                &mut s.input[c],
                &mut s.ola[c],
                &mut s.frame[c],
                &mut s.re[c],
                &mut s.im[c],
                &mut s.power[c],
                &mut s.mag[c],
                &mut s.phase[c],
                &mut s.previous_phase[c],
                &mut s.freeze_mag[c],
                &mut s.blur[c],
                &mut s.hold[c],
                &mut s.source[c],
                &mut s.target[c],
                &mut s.live_power[c],
                &mut s.synth_phase[c],
                &mut s.shatter_power[c],
            ] {
                buffer.fill(0.0);
            }
        }
        s.now = 0;
        s.since_job = 0;
        s.next_job = 0;
        s.frame_start = 0;
        s.frames = 0;
        s.reference.fill(0);
        s.now_params.clear();
        s.deviation.fill(0.0);
        for (b, p) in s.peak_of.iter_mut().enumerate() {
            *p = b as u16;
        }
        s.peaks.fill(0);
        s.peak_count = 0;
        s.region_start.fill(0);
        s.region_end.fill(0);
        s.previous_power.fill(0.0);
        s.flux_history = [0.0; MEDIAN_FRAMES];
        s.flux_pos = 0;
        s.flag.fill(0);
        s.kept.fill(0);
        s.onset_hold = 0;
        for h in s.history.iter_mut() {
            for b in h.mag.iter_mut().chain(h.to_reference.iter_mut()) {
                b.fill(0.0);
            }
            h.deviation.fill(0.0);
            h.to_peak.fill(0.0);
            h.clean = false;
            h.loud = false;
        }
        s.history_pos = 0;
        s.history_len = 0;
        s.captured = false;
        s.freeze_params.clear();
        s.freeze_amount = if targets.freeze { 1.0 } else { 0.0 };
        s.decay.fill(0.0);
        s.decay_for = (-1.0, 0.0);
        s.tracker.reset();
        s.trim_db = 0.0;
        s.live.fill(0);
        s.stored.clear();
        s.last_phase.fill(0.0);
        s.best.fill(0.0);
        s.source_bin.fill(0);
        s.quarter_turns.fill(0);
        s.original_share.fill(0.0);
        s.copy_shift.fill(0);
        s.copy_turns.fill(0);
        s.copy_spread = 0.0;
        let frame_rate = rate / s.hop as f32;
        s.smear = FrameSmoother::new(targets.smear, frame_rate);
        s.tilt = FrameSmoother::new(targets.tilt, frame_rate);
        s.blur_time = FrameSmoother::new(targets.blur, frame_rate);
        s.shatter = FrameSmoother::new(targets.shatter, frame_rate);
        s.settings = targets;
        s.display_live.fill(DISPLAY_FLOOR_DB);
        s.display_wet.fill(DISPLAY_FLOOR_DB);
    }

    /// Runs a block: `input` in, the wet signal (delayed by the latency) out.
    pub fn process(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        let frames = output[0].len();
        let job_len = self.state.hop / JOBS;
        let mut i = 0;
        while i < frames {
            let len = (job_len - self.state.since_job).min(frames - i);
            {
                let s = &mut self.state;
                for c in 0..2 {
                    let (ring, ola) = (&mut s.input[c], &mut s.ola[c]);
                    for j in 0..len {
                        let at = (s.now as usize + j) & s.mask;
                        ring[at] = input[c][i + j];
                        output[c][i + j] = ola[at];
                        ola[at] = 0.0;
                    }
                }
                s.now += len as u64;
                s.since_job += len;
            }
            i += len;
            if self.state.since_job == job_len {
                self.state.since_job = 0;
                let job = self.state.next_job;
                self.state.next_job = (job + 1) % JOBS;
                self.job(job);
            }
        }
    }

    /// One of the eight jobs of a frame (§10).
    pub fn job(&mut self, job: usize) {
        match job {
            0 => {
                self.state.frame_start = self.state.now;
                self.analyse_channel(0);
            }
            1 => self.analyse_channel(1),
            2 => self.measure(),
            3 => self.shape(),
            4 => self.find_peaks(),
            5 => self.synthesise(),
            6 => self.overlap_add(0),
            _ => {
                self.overlap_add(1);
                self.state.frames += 1;
            }
        }
    }

    /// Jobs 1–2: window the newest N samples and transform them.
    fn analyse_channel(&mut self, c: usize) {
        let s = &mut self.state;
        let start = s.frame_start as usize + s.input[c].len() - s.n;
        for (i, (f, w)) in s.frame[c].iter_mut().zip(s.window.iter()).enumerate() {
            *f = s.input[c][(start + i) & s.mask] * w;
        }
        self.kernels
            .forward(&s.frame[c], &mut s.re[c], &mut s.im[c]);
    }

    /// Job 3: magnitudes, phases, the reference channel, instantaneous frequency, and
    /// this frame's phase offsets (§5).
    fn measure(&mut self) {
        let s = &mut self.state;
        let bins = s.bins;
        for c in 0..2 {
            for k in 0..bins {
                let (re, im) = (s.re[c][k], s.im[c][k]);
                let p = re * re + im * im;
                s.power[c][k] = p;
                s.mag[c][k] = p.sqrt();
                s.phase[c][k] = K::atan2(im, re);
            }
        }
        let bin_turn = TAU / s.n as f32;
        for k in 0..bins {
            let r = (s.power[1][k] > s.power[0][k]) as usize;
            s.reference[k] = r as u8;
            // The advance a bin-centred partial makes in a hop, wrapped exactly:
            // 2π·k·R/N with k·R reduced mod N first.
            let expected = ((k * s.hop) % s.n) as f32 * bin_turn;
            let d = princarg(s.phase[r][k] - s.previous_phase[r][k] - expected);
            s.deviation[k] = d;
            s.now_params.omega[k] = k as f32 * bin_turn + d / s.hop as f32;
        }
        for c in 0..2 {
            s.previous_phase[c].copy_from_slice(&s.phase[c]);
        }
        // Peaks of the analysis spectrum, for the offsets to each region's peak.
        for k in 0..bins {
            s.target[0][k] = s.power[0][k] + s.power[1][k];
        }
        regions(
            &s.target[0],
            &mut s.peaks,
            &mut s.peak_count,
            &mut s.region_start,
            &mut s.region_end,
            &mut s.peak_of,
        );
        for k in 0..bins {
            let r = s.reference[k] as usize;
            let p = s.peak_of[k] as usize;
            let rp = s.reference[p] as usize;
            s.now_params.to_peak[k] = princarg(s.phase[r][k] - s.phase[rp][p]);
            for c in 0..2 {
                s.now_params.to_reference[c][k] = princarg(s.phase[c][k] - s.phase[r][k]);
            }
        }
    }

    /// Job 4: params, onsets, the freeze history and capture, Blur, Smear and the
    /// level trim. Leaves the target magnitude T and the live power per channel.
    fn shape(&mut self) {
        let s = &mut self.state;
        let bins = s.bins;
        let fs2 = s.full_scale * s.full_scale;

        // Params, smoothed per frame.
        let t = s.targets;
        s.settings = Settings {
            freeze: t.freeze,
            smear: s.smear_target(),
            tilt: {
                s.tilt.target = t.tilt;
                s.tilt.tick()
            },
            blur: {
                s.blur_time.target = t.blur;
                s.blur_time.tick()
            },
            shatter: {
                s.shatter.target = t.shatter;
                s.shatter.tick()
            },
            keep_transients: t.keep_transients,
            spread_semitones: t.spread_semitones,
        };
        let settings = s.settings;
        s.update_decay();
        let beta = if settings.blur <= 0.0 {
            1.0
        } else {
            1.0 - (-(s.hop as f32) / (s.sample_rate * settings.blur)).exp()
        };

        // Onsets: rectified spectral flux on the reference power, against a moving
        // median (Bello eq. 21, causal), flagging bins that rose by 6 dB (Röbel).
        // The flux is taken in dB (the mean rise per bin): in linear power the
        // beating between a pad's partials outweighs a click, and every frame of a
        // steady pad read as an onset. In dB a steady pad rises 0.1–0.2 dB per
        // frame, a new note 2–3 dB and a click 14–30 dB; steady noise (2.5 dB)
        // is what the moving median absorbs.
        let mut flux = 0.0;
        for k in 0..bins {
            let p = s.power[0][k].max(s.power[1][k]) / fs2;
            let rise = 10.0 * ((p + LOG_FLOOR) / (s.previous_power[k] + LOG_FLOOR)).log10();
            flux += rise.max(0.0);
        }
        flux /= bins as f32;
        let threshold = ONSET_RATIO * median(&s.flux_history) + ONSET_FLOOR;
        let onset = flux > threshold;
        s.flux_history[s.flux_pos] = flux;
        s.flux_pos = (s.flux_pos + 1) % MEDIAN_FRAMES;
        let hold = (s.n / s.hop) as u8;
        for k in 0..bins {
            let p = s.power[0][k].max(s.power[1][k]) / fs2;
            if onset && p >= FLAG_RISE * s.previous_power[k] && p > FLAG_FLOOR {
                s.flag[k] = hold;
            }
            s.previous_power[k] = p;
        }
        if onset {
            s.onset_hold = hold;
            // The frame before may hold the onset in its window's quiet tail, too
            // weak to trip the detector: it is no longer clean either.
            let previous = (s.history_pos + HISTORY - 1) % HISTORY;
            s.history[previous].clean = false;
        }

        // The freeze history: this frame, marked clean when no onset is in its window.
        let mean_square = (0..bins)
            .map(|k| s.power[0][k] + s.power[1][k])
            .sum::<f32>()
            * (16.0 / (3.0 * s.n as f32 * s.n as f32));
        {
            let h = &mut s.history[s.history_pos];
            for c in 0..2 {
                h.mag[c].copy_from_slice(&s.mag[c]);
                h.to_reference[c].copy_from_slice(&s.now_params.to_reference[c]);
            }
            h.deviation.copy_from_slice(&s.deviation);
            h.to_peak.copy_from_slice(&s.now_params.to_peak);
            h.clean = s.onset_hold == 0;
            h.loud = mean_square > LOUD;
        }
        s.history_pos = (s.history_pos + 1) % HISTORY;
        s.history_len = (s.history_len + 1).min(HISTORY);

        // Freeze: capture once per press, then crossfade (§6, §10).
        if settings.freeze {
            if !s.captured {
                s.captured = capture::<K>(s);
            }
        } else {
            s.captured = false;
        }
        let x_target = if !settings.freeze {
            0.0
        } else if s.captured {
            1.0
        } else {
            s.freeze_amount
        };
        let step = s.hop as f32 / (s.sample_rate * FREEZE_FADE);
        s.freeze_amount += (x_target - s.freeze_amount).clamp(-step, step);
        let x = s.freeze_amount;

        // Source, Blur, Smear. With Transients on Keep, the bins an onset raised pass
        // unblurred, and an onset frame (every frame whose window holds the onset)
        // writes nothing into Blur or the hold: its other bins keep the blur they
        // had and the hold only decays. Writing a hit's energy into the bins it did
        // not flag (where a held partial is louder) reshaped whole frames around it
        // (§14 T: −21 dB of pre-echo from Smear alone). Each bin still decides live
        // or synthesised on its own, so held partials keep their phase, which is
        // what Röbel's per-bin argument protects.
        let keep = settings.keep_transients;
        let onset_frame = keep && s.onset_hold > 0;
        let floor_power = FLUSH * FLUSH * fs2;
        let floor_mag = FLUSH * s.full_scale;
        let (mut level_in, mut level_out) = (0.0f64, 0.0f64);
        for c in 0..2 {
            let (mut sum_in, mut sum_out) = (0.0f32, 0.0f32);
            for k in 0..bins {
                let flagged = onset_frame;
                // The bins the onset raised pass whole, through Shatter too.
                let kept = keep && s.flag[k] > 0;
                s.kept[k] = kept as u8;
                let live = (1.0 - x) * s.power[c][k];
                let frozen = s.freeze_mag[c][k];
                let q = live + x * frozen * frozen;
                let source = if kept {
                    q
                } else if onset_frame && beta < 1.0 {
                    s.blur[c][k]
                } else {
                    let b = if beta >= 1.0 {
                        q
                    } else {
                        let b = s.blur[c][k] + beta * (q - s.blur[c][k]);
                        if b < floor_power || !b.is_finite() {
                            0.0
                        } else {
                            b
                        }
                    };
                    s.blur[c][k] = b;
                    b
                };
                s.live_power[c][k] = live.min(source);
                let m = source.sqrt();
                s.source[c][k] = m;
                let g = s.decay[k];
                let held = if g == 0.0 {
                    s.hold[c][k] = m;
                    m
                } else {
                    let decayed = g * s.hold[c][k];
                    let decayed = if decayed < floor_mag || !decayed.is_finite() {
                        0.0
                    } else {
                        decayed
                    };
                    if flagged {
                        // A kept transient is never written into the hold.
                        s.hold[c][k] = decayed;
                        m.max(decayed)
                    } else {
                        let h = m.max(decayed);
                        s.hold[c][k] = h;
                        h
                    }
                };
                s.target[c][k] = held;
                let w = s.k_weight[k];
                sum_in += w * source;
                sum_out += w * held * held;
            }
            level_in += sum_in as f64;
            level_out += sum_out as f64;
        }
        // The trim: K-weighted powers, normalised to mean square per sample
        // (Parseval, with Σw² = 3N/8 and each bin standing for two).
        let norm = 3.0 * (s.n as f64) * (s.n as f64) / 16.0;
        s.trim_db = s.tracker.step(level_in / norm, level_out / norm);
        if s.trim_db != 0.0 {
            let trim = 10f32.powf(s.trim_db / 20.0);
            for c in 0..2 {
                for k in 0..bins {
                    let t = s.target[c][k] * trim;
                    // A kept transient passes at its own level.
                    s.target[c][k] = if s.kept[k] != 0 {
                        t.max(s.source[c][k])
                    } else {
                        t
                    };
                }
            }
        }

        // Every flag and the onset hold age by a frame.
        for f in s.flag.iter_mut() {
            *f = f.saturating_sub(1);
        }
        s.onset_hold = s.onset_hold.saturating_sub(1);
    }

    /// Job 5: peaks and regions of the target (§5), and the display.
    fn find_peaks(&mut self) {
        let s = &mut self.state;
        for k in 0..s.bins {
            s.best[k] = s.target[0][k] * s.target[0][k] + s.target[1][k] * s.target[1][k];
        }
        regions(
            &s.best,
            &mut s.peaks,
            &mut s.peak_count,
            &mut s.region_start,
            &mut s.region_end,
            &mut s.peak_of,
        );
        // Display: the input, per band, as the louder of each band's bins.
        let fs2 = s.full_scale * s.full_scale;
        for b in 0..BANDS {
            let (lo, hi) = (s.band_lo[b] as usize, s.band_hi[b] as usize);
            let mut p = 0.0f32;
            for k in lo..hi {
                p = p.max(s.power[0][k] + s.power[1][k]);
            }
            s.display_live[b] = to_db(0.5 * p / fs2);
        }
    }

    /// Job 6: the phase of every bin (live, or advanced and locked), Shatter, and the
    /// output spectrum, written over the analysis spectrum.
    fn synthesise(&mut self) {
        let s = &mut self.state;
        let bins = s.bins;
        let hop = s.hop as f32;
        let frozen = s.freeze_amount >= 0.5;
        let tiny = 1e-12 * s.full_scale;

        // Live or synthesised, per bin (§4): the input owns most of the target.
        for k in 0..bins {
            let r = s.reference[k] as usize;
            let t = s.target[r][k];
            s.live[k] = (s.live_power[r][k] >= 0.5 * t * t && s.mag[r][k] > tiny) as u8;
        }

        // Phases, region by region (§5). With no peaks at all, every bin is its own.
        if s.peak_count == 0 {
            for k in 1..bins - 1 {
                s.peaks[k - 1] = k as u16;
                s.region_start[k - 1] = k as u16;
                s.region_end[k - 1] = k as u16 + 1;
            }
            s.peak_count = bins - 2;
        }
        for i in 0..s.peak_count {
            let p = s.peaks[i] as usize;
            let (start, end) = (s.region_start[i] as usize, s.region_end[i] as usize);
            let params = if frozen { &s.freeze_params } else { &s.stored };
            let peak_phase = if s.live[p] != 0 {
                s.phase[s.reference[p] as usize][p]
            } else {
                princarg(s.last_phase[p] + hop * params.omega[p])
            };
            for k in start..end {
                if s.live[k] != 0 {
                    let r = s.reference[k] as usize;
                    s.last_phase[k] = s.phase[r][k];
                    s.stored.omega[k] = s.now_params.omega[k];
                    s.stored.to_peak[k] = s.now_params.to_peak[k];
                    for c in 0..2 {
                        s.stored.to_reference[c][k] = s.now_params.to_reference[c][k];
                        s.synth_phase[c][k] = s.phase[c][k];
                    }
                } else {
                    let params = if frozen { &s.freeze_params } else { &s.stored };
                    let psi = if k == p {
                        peak_phase
                    } else {
                        princarg(peak_phase + params.to_peak[k] - params.to_peak[p])
                    };
                    s.last_phase[k] = psi;
                    for c in 0..2 {
                        s.synth_phase[c][k] = psi + params.to_reference[c][k];
                    }
                }
            }
        }

        // Shatter (§8): each region keeps 1 − a of its power and sends a/3 to each of
        // three copies, moved by a seeded number of bins. Power adds; the phase
        // comes from the largest contributor.
        let a = s.settings.shatter;
        for c in 0..2 {
            for k in 0..bins {
                s.shatter_power[c][k] = if a == 0.0 {
                    s.target[c][k] * s.target[c][k]
                } else {
                    0.0
                };
            }
        }
        s.best.fill(-1.0);
        for k in 0..bins {
            s.source_bin[k] = k as u16;
            s.quarter_turns[k] = 0;
            s.original_share[k] = 1.0;
        }
        if a > 0.0 {
            // What is not moved stays whole: DC, Nyquist and kept transients (§9:
            // they pass untouched).
            for k in 0..bins {
                if k == 0 || k == bins - 1 || s.kept[k] != 0 {
                    for c in 0..2 {
                        s.shatter_power[c][k] = s.target[c][k] * s.target[c][k];
                    }
                    s.best[k] = s.shatter_power[0][k] + s.shatter_power[1][k];
                }
            }
            let spread = a * s.settings.spread_semitones;
            let copy = a / COPIES as f32;
            if spread != s.copy_spread {
                s.copy_spread = spread;
                for p in 0..bins {
                    for j in 0..COPIES {
                        let d = spread * unit_hash(SHATTER_SEED, p as u32, j as u32);
                        s.copy_shift[p * COPIES + j] =
                            (p as f32 * ((d / 12.0).exp2() - 1.0)).round() as i16;
                    }
                }
            }
            for (t, &shift) in s.copy_turns.iter_mut().zip(s.copy_shift.iter()) {
                *t = ((*t as i32 + shift as i32).rem_euclid(4)) as u8;
            }
            for i in 0..s.peak_count {
                let p = s.peaks[i] as usize;
                let (start, end) = (s.region_start[i] as usize, s.region_end[i] as usize);
                let mut shifts = [0i32; COPIES];
                let mut turns = [0u8; COPIES];
                let mut share = 1.0 - a;
                for (j, shift) in shifts.iter_mut().enumerate() {
                    *shift = s.copy_shift[p * COPIES + j] as i32;
                    if *shift == 0 {
                        share += copy;
                    }
                    turns[j] = s.copy_turns[p * COPIES + j];
                }
                for k in start..end {
                    if s.kept[k] != 0 {
                        continue;
                    }
                    s.original_share[k] = share;
                    let w0 = s.target[0][k] * s.target[0][k];
                    let w1 = s.target[1][k] * s.target[1][k];
                    let w = share * (w0 + w1);
                    s.shatter_power[0][k] += share * w0;
                    s.shatter_power[1][k] += share * w1;
                    if w > s.best[k] {
                        s.best[k] = w;
                        s.source_bin[k] = k as u16;
                        s.quarter_turns[k] = 0;
                    }
                }
                for (j, &shift) in shifts.iter().enumerate() {
                    if shift == 0 {
                        continue;
                    }
                    for k in start..end {
                        let d = k as i64 + shift as i64;
                        if s.kept[k] != 0 || d < 1 || d >= bins as i64 - 1 {
                            continue;
                        }
                        let d = d as usize;
                        let w0 = copy * s.target[0][k] * s.target[0][k];
                        let w1 = copy * s.target[1][k] * s.target[1][k];
                        s.shatter_power[0][d] += w0;
                        s.shatter_power[1][d] += w1;
                        if w0 + w1 > s.best[d] {
                            s.best[d] = w0 + w1;
                            s.source_bin[d] = k as u16;
                            s.quarter_turns[d] = turns[j];
                        }
                    }
                }
            }
        }

        // The output spectrum: live bins scale the input; the rest take their phase.
        for k in 0..bins {
            let src = s.source_bin[k] as usize;
            let r = s.reference[k] as usize;
            let live = s.live[k] != 0
                && src == k
                && s.original_share[k] * s.live_power[r][k] >= 0.5 * s.shatter_power[r][k];
            let real_bin = k == 0 || k == bins - 1;
            for c in 0..2 {
                let m = s.shatter_power[c][k].sqrt();
                let (re, im) = if m == 0.0 {
                    (0.0, 0.0)
                } else if live && s.mag[c][k] > tiny {
                    let g = m / s.mag[c][k];
                    (s.re[c][k] * g, s.im[c][k] * g)
                } else if real_bin {
                    // DC and Nyquist are real: they keep their sign (§4).
                    (if s.re[c][k] < 0.0 { -m } else { m }, 0.0)
                } else {
                    let phi = s.synth_phase[c][src] + s.quarter_turns[k] as f32 * FRAC_PI_2;
                    let (sin, cos) = K::sin_cos(princarg(phi));
                    (m * cos, m * sin)
                };
                s.re[c][k] = re;
                s.im[c][k] = im;
            }
        }

        // Display: the wet spectrum, per band.
        let fs2 = s.full_scale * s.full_scale;
        for b in 0..BANDS {
            let (lo, hi) = (s.band_lo[b] as usize, s.band_hi[b] as usize);
            let mut p = 0.0f32;
            for k in lo..hi {
                p = p.max(s.shatter_power[0][k] + s.shatter_power[1][k]);
            }
            s.display_wet[b] = to_db(0.5 * p / fs2);
        }
    }

    /// Jobs 7–8: inverse transform, synthesis window and overlap-add, one hop after
    /// the frame's end (latency N + R).
    fn overlap_add(&mut self, c: usize) {
        let s = &mut self.state;
        self.kernels.inverse(&s.re[c], &s.im[c], &mut s.frame[c]);
        let base = (s.frame_start + s.hop as u64) as usize;
        let g = s.gain;
        for (i, (&y, &w)) in s.frame[c].iter().zip(s.window.iter()).enumerate() {
            let at = (base + i) & s.mask;
            let v = s.ola[c][at] + y * w * g;
            // Flushed where it is written as f32 (§10, "Denormals").
            s.ola[c][at] = if v.abs() < 1e-30 { 0.0 } else { v };
        }
    }
}

impl State {
    /// How many f32 values in each array of the state are subnormal (§14 R3): wasm
    /// has no flush-to-zero mode, so one there costs CPU in every frame that reads it.
    /// For tests; it allocates.
    pub fn subnormals(&self) -> Vec<(&'static str, usize)> {
        fn count(xs: &[f32]) -> usize {
            xs.iter().filter(|v| v.is_subnormal()).count()
        }
        fn params(p: &PhaseParams) -> usize {
            count(&p.omega)
                + count(&p.to_peak)
                + p.to_reference.iter().map(|x| count(x)).sum::<usize>()
        }
        let two = |xs: &[Box<[f32]>; 2]| count(&xs[0]) + count(&xs[1]);
        let history: usize = self
            .history
            .iter()
            .map(|h| two(&h.mag) + count(&h.deviation) + count(&h.to_peak) + two(&h.to_reference))
            .sum();
        let scalars = [
            self.freeze_amount,
            self.trim_db,
            self.smear.value,
            self.tilt.value,
            self.blur_time.value,
            self.shatter.value,
        ];
        vec![
            ("input", two(&self.input)),
            ("overlap-add", two(&self.ola)),
            ("frame", two(&self.frame)),
            ("spectrum", two(&self.re) + two(&self.im)),
            ("power and magnitude", two(&self.power) + two(&self.mag)),
            ("phase", two(&self.phase) + two(&self.previous_phase)),
            ("blur", two(&self.blur)),
            ("hold", two(&self.hold)),
            ("source", two(&self.source)),
            ("target", two(&self.target) + two(&self.live_power)),
            (
                "freeze",
                two(&self.freeze_mag) + params(&self.freeze_params),
            ),
            ("history", history),
            (
                "phase params",
                params(&self.now_params) + params(&self.stored),
            ),
            (
                "synthesis",
                two(&self.synth_phase) + count(&self.last_phase),
            ),
            (
                "shatter",
                two(&self.shatter_power) + count(&self.best) + count(&self.original_share),
            ),
            (
                "onsets",
                count(&self.previous_power) + count(&self.flux_history),
            ),
            ("deviation", count(&self.deviation)),
            ("scalars", count(&scalars)),
        ]
    }

    /// This frame's spectral peaks, as bins (§14 P1 compares them).
    pub fn peaks(&self) -> &[u16] {
        &self.peaks[..self.peak_count]
    }

    /// A kept onset is sounding (for the display).
    pub fn transient(&self) -> bool {
        self.onset_hold > 0
    }

    /// Smear's T60, smoothed. Off (0) is reached exactly.
    fn smear_target(&mut self) -> f32 {
        self.smear.target = self.targets.smear.clamp(0.0, T60_MAX);
        self.smear.tick()
    }

    /// The per-bin decay per frame for the current Smear and Tilt (§7), recomputed
    /// only when either moves.
    fn update_decay(&mut self) {
        let key = (self.settings.smear, self.settings.tilt);
        if key == self.decay_for {
            return;
        }
        self.decay_for = key;
        let (t60, tilt) = key;
        if t60 <= 0.0 {
            self.decay.fill(0.0);
            return;
        }
        // g = 10^(−3·R / (fs·T60)): 60 dB down after T60.
        let per_second = -3.0 * std::f32::consts::LN_10 * self.hop as f32 / self.sample_rate;
        for (g, &lf) in self.decay.iter_mut().zip(self.log_f.iter()) {
            let t = (t60 * (tilt * TILT_EXPONENT * lf).exp()).clamp(T60_MIN, T60_MAX);
            *g = (per_second / t).exp();
        }
    }
}

/// Freeze capture (§6): the power mean of the newest clean, loud frames, and their
/// phase parameters. False if there is nothing worth freezing yet.
fn capture<K: Kernels>(s: &mut State) -> bool {
    let mut chosen = [0usize; HISTORY];
    let mut count = 0;
    for back in 1..=s.history_len {
        let i = (s.history_pos + HISTORY - back) % HISTORY;
        let h = &s.history[i];
        if h.clean && h.loud && count < CAPTURE {
            chosen[count] = i;
            count += 1;
        }
    }
    if count < CAPTURE {
        if s.history_len < HISTORY {
            // Still filling (after a reset): wait for clean, loud frames.
            return false;
        }
        if count < MIN_CLEAN {
            count = 0;
            for back in 1..=HISTORY {
                let i = (s.history_pos + HISTORY - back) % HISTORY;
                if s.history[i].loud {
                    chosen[count] = i;
                    count += 1;
                }
            }
            if count == 0 {
                return false;
            }
        }
    }
    let chosen = &chosen[..count];
    let bins = s.bins;
    let bin_turn = TAU / s.n as f32;
    for k in 0..bins {
        for c in 0..2 {
            let p: f32 = chosen.iter().map(|&i| s.history[i].mag[c][k].powi(2)).sum();
            s.freeze_mag[c][k] = (p / count as f32).sqrt();
        }
        // ω: the circular mean of the chosen frames' deviations.
        let d = circular_mean::<K>(chosen.iter().map(|&i| s.history[i].deviation[k]));
        s.freeze_params.omega[k] = k as f32 * bin_turn + d / s.hop as f32;
        // The phase offsets from the newest chosen frame (§6). They are relative to
        // each frame's louder channel, which can differ from frame to frame, so
        // they are not averaged.
        let newest = &s.history[chosen[0]];
        s.freeze_params.to_peak[k] = newest.to_peak[k];
        for c in 0..2 {
            s.freeze_params.to_reference[c][k] = newest.to_reference[c][k];
        }
    }
    // Noise, frozen, must not repeat. Its bins measure frequencies close to their
    // bin centres, and a sum of bin-centred sinusoids repeats every N samples
    // (§14 F4 found 0.38 at lag N). A partial is told apart from noise by its
    // neighbours: every bin of a sinusoid's main lobe measures the same frequency,
    // while neighbouring noise bins disagree by about a bin. Where they disagree,
    // the frequency is moved within its bin by a seeded amount; a partial's stays
    // exact. (`best` is free scratch until job 5.)
    for k in 1..bins - 1 {
        let w = &s.freeze_params.omega;
        let spread = 0.5 * ((w[k - 1] - w[k]).abs() + (w[k + 1] - w[k]).abs()) / bin_turn;
        let noisy = ((spread - NOISY_FROM) / (NOISY_AT - NOISY_FROM)).clamp(0.0, 1.0);
        s.best[k] = 0.5 * unit_hash(DITHER_SEED, k as u32, 0) * noisy * bin_turn;
    }
    for k in 1..bins - 1 {
        s.freeze_params.omega[k] += s.best[k];
    }
    true
}

/// The mean direction of some angles.
fn circular_mean<K: Kernels>(angles: impl Iterator<Item = f32>) -> f32 {
    let (mut sin, mut cos) = (0.0, 0.0);
    for a in angles {
        let (s, c) = K::sin_cos(a);
        sin += s;
        cos += c;
    }
    K::atan2(sin, cos)
}

/// Peaks (a bin above its four nearest neighbours, LD97) and their regions, which
/// end at the lowest bin between two peaks. Bins outside any region are their own.
fn regions(
    power: &[f32],
    peaks: &mut [u16],
    count: &mut usize,
    start: &mut [u16],
    end: &mut [u16],
    peak_of: &mut [u16],
) {
    let bins = power.len();
    let mut n = 0;
    for k in 2..bins - 2 {
        let p = power[k];
        if p > power[k - 1] && p > power[k - 2] && p >= power[k + 1] && p >= power[k + 2] {
            peaks[n] = k as u16;
            n += 1;
        }
    }
    *count = n;
    for (k, p) in peak_of.iter_mut().enumerate() {
        *p = k as u16;
    }
    if n == 0 {
        return;
    }
    // Boundaries: the lowest bin between neighbouring peaks starts the next region.
    let mut lo = 1;
    for i in 0..n {
        let p = peaks[i] as usize;
        let hi = if i + 1 < n {
            let next = peaks[i + 1] as usize;
            let mut m = p + 1;
            for k in p + 1..next {
                if power[k] < power[m] {
                    m = k;
                }
            }
            m
        } else {
            bins - 1
        };
        start[i] = lo as u16;
        end[i] = hi as u16;
        for q in &mut peak_of[lo..hi] {
            *q = p as u16;
        }
        lo = hi;
    }
}

/// The median of a few values, without allocating.
fn median(values: &[f32; MEDIAN_FRAMES]) -> f32 {
    let mut v = *values;
    v.sort_unstable_by(f32::total_cmp);
    0.5 * (v[MEDIAN_FRAMES / 2 - 1] + v[MEDIAN_FRAMES / 2])
}

/// A seeded value in [−1, 1] for (peak, copy): the same input shatters the same way.
fn unit_hash(seed: u32, peak: u32, copy: u32) -> f32 {
    let mut h = seed ^ peak.wrapping_mul(0x9E37_79B9) ^ copy.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    (h as f32 / u32::MAX as f32) * 2.0 - 1.0
}

/// Power (full-scale sine = 1) to dB, floored for the display.
fn to_db(power: f32) -> f32 {
    if power <= 1e-12 {
        DISPLAY_FLOOR_DB
    } else {
        (10.0 * power.log10()).max(DISPLAY_FLOOR_DB)
    }
}

/// The display's log bands, 20 Hz – 20 kHz, as bin ranges (at least one bin each).
fn bands(n: usize, sample_rate: f32) -> (Box<[u16]>, Box<[u16]>) {
    let bin_hz = sample_rate / n as f32;
    let top = (sample_rate / 2.0).min(20_000.0);
    let edge = |b: usize| 20.0 * (top / 20.0).powf(b as f32 / BANDS as f32);
    let last = n / 2;
    let mut lo = Vec::with_capacity(BANDS);
    let mut hi = Vec::with_capacity(BANDS);
    for b in 0..BANDS {
        let l = ((edge(b) / bin_hz).round() as usize).clamp(1, last);
        let h = ((edge(b + 1) / bin_hz).round() as usize).clamp(l + 1, last + 1);
        lo.push(l as u16);
        hi.push(h as u16);
    }
    (lo.into(), hi.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_cover_the_bins_between_peaks() {
        let mut power = vec![0.0f32; 40];
        for (k, v) in [
            (10, 5.0),
            (11, 2.0),
            (9, 2.0),
            (25, 4.0),
            (24, 1.0),
            (26, 1.0),
        ] {
            power[k] = v;
        }
        power[17] = -1.0; // the valley
        let mut peaks = vec![0u16; 40];
        let (mut start, mut end, mut of) = (vec![0u16; 40], vec![0u16; 40], vec![0u16; 40]);
        let mut count = 0;
        regions(
            &power, &mut peaks, &mut count, &mut start, &mut end, &mut of,
        );
        assert_eq!(count, 2);
        assert_eq!(&peaks[..2], &[10, 25]);
        assert_eq!((start[0], end[0], start[1], end[1]), (1, 17, 17, 39));
        assert_eq!((of[16], of[17], of[38]), (10, 25, 25));
    }

    #[test]
    fn median_of_eight() {
        let v = [5.0, 1.0, 7.0, 3.0, 2.0, 8.0, 4.0, 6.0];
        assert_eq!(median(&v), 4.5);
    }

    #[test]
    fn unit_hash_spans_minus_one_to_one() {
        let (mut lo, mut hi) = (1.0f32, -1.0f32);
        for p in 0..1000 {
            for j in 0..3 {
                let u = unit_hash(SHATTER_SEED, p, j);
                lo = lo.min(u);
                hi = hi.max(u);
            }
        }
        assert!(lo < -0.99 && hi > 0.99 && lo >= -1.0 && hi <= 1.0);
    }
}
