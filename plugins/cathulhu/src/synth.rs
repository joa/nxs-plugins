//! One voice: reads the model at its own model time and plays it as sinusoids plus
//! filtered noise (docs/cathulhu/design.md §6).
//!
//! `render` in learn.js is the reference, step for step, and a node test holds the two
//! together: every [`CONTROL`] samples the voice reads the model (two breakpoints, or
//! five taps with Blur), applies transposition and the timbre rules, and sets a target
//! amplitude and phase increment per oscillator; amplitudes ramp linearly to it.
//!
//! ```text
//!  model at τ ─► harmonics / lanes ─► 128 sines (F4) ─┐
//!            └─► 20 band levels ─► white ─► 2×SVF/band ┴─► × ADSR ─► out
//! ```

use nxs_dsp::simd::F4;
use nxs_dsp::{Adsr, Envelope, Noise};

use crate::model::{FLOOR_DB, MAX_FRAMES, MAX_HARMONICS, Model, NB, Tier, band_edges};

/// Samples between control updates.
pub const CONTROL: usize = 32;
const GROUPS: usize = MAX_HARMONICS / 4;
const BAND_GROUPS: usize = NB / 4;

/// Velocity response (design §3, E3e): gain ∝ (v / v_ref)^GAIN_EXPONENT, and a tilt of
/// TILT_PER_6DB dB per octave for every 6 dB of that gain. Must match `VELOCITY` in
/// learn.js.
pub const VELOCITY_GAIN_EXPONENT: f32 = 1.0;
pub const VELOCITY_TILT_PER_6DB: f32 = 0.47;

/// sin(2πq) for q in [−0.5, 0.5]: an odd degree-9 polynomial, fitted for minimum
/// maximum error (6e-6, −104.5 dB). Degree 11 reached −140 dB but cost two more
/// operations per four oscillators, about a tenth of the voice loop.
const SINE: [f32; 5] = [6.283_054, -41.331_12, 81.365_47, -74.470_79, 32.768_53];

#[inline(always)]
fn sine4(q: F4) -> F4 {
    let q2 = q * q;
    let mut p = F4::splat(SINE[4]);
    for &c in SINE[..4].iter().rev() {
        p = p * q2 + F4::splat(c);
    }
    p * q
}

/// 2^x for the amplitude path (relative error 2e-7): exponent bits plus a degree-5
/// polynomial on the fraction. Frequencies never go through it.
#[inline(always)]
fn exp2(x: f32) -> f32 {
    let x = x.clamp(-126.0, 126.0);
    let whole = x.floor();
    let t = x - whole;
    let p = 1.0
        + t * (0.693_156_2
            + t * (0.240_134_9 + t * (0.055_869_54 + t * (0.008_947_277 + t * 0.001_892_067))));
    p * f32::from_bits(((whole as i32 + 127) as u32) << 23)
}

/// Scalar version, for tests.
pub fn sine(q: f32) -> f32 {
    sine4(F4::splat(q)).to_array()[0]
}

/// What the params ask of every voice, read once per block.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// −1 (pure tone) … 1 (only air).
    pub tone: f32,
    /// Spectral tilt in dB per octave.
    pub bright: f32,
    /// 0: formants stay put; 1: they move with the note like a sampler.
    pub follow: f32,
    /// Formant shift in octaves.
    pub shift: f32,
    /// −1 … 1: less or more inharmonicity.
    pub stretch: f32,
    /// −1 … 1: softer or harder onset (the first 50 ms).
    pub attack: f32,
    /// Model time per real time (0 freezes at Position).
    pub speed: f32,
    /// Where notes start, 0 … 1 of the sound.
    pub position: f32,
    pub hold: bool,
    /// 0 … 1: averages ±blur × 500 ms of the model.
    pub blur: f32,
    /// How much of the measured velocity brightness to apply.
    pub velocity_bright: f32,
    /// How far the noise colour moves with the note (ratio^follow).
    pub noise_follow: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tone: 0.0,
            bright: 0.0,
            follow: 0.5,
            shift: 0.0,
            stretch: 0.0,
            attack: 0.0,
            speed: 1.0,
            position: 0.0,
            hold: false,
            blur: 0.0,
            velocity_bright: 1.0,
            noise_follow: 1.0,
        }
    }
}

/// LFO amounts for one voice and chunk.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wobble {
    pub cents: f32,
    pub position: f32,
    pub bright: f32,
}

#[derive(Clone, Copy, Default)]
struct BandGroup {
    g: F4,
    k: F4,
    a1: F4,
    s: [F4; 4],
    gain: F4,
    step: F4,
    norm: F4,
}

pub struct Voice {
    pub key: u8,
    pub velocity: u8,
    pub started: u64,
    pub envelope: Envelope,
    /// Pitch ratio against the model's root.
    ratio: f64,
    /// Every oscillator's phase in f64, advanced a whole chunk at a time. The f32
    /// phases restart from it every chunk, so rounding never adds up into drift (an
    /// f32 increment is off by ~1e-7, which over a second drifts a partial's phase
    /// by −55 dB).
    phase64: [f64; MAX_HARMONICS],
    increments64: [f64; MAX_HARMONICS],
    noise_ratio: f32,
    pub tau: f32,
    wander: f32,
    wander_velocity: f32,
    wander_noise: Noise,
    noise: Noise,
    phase: [F4; GROUPS],
    incr: [F4; GROUPS],
    amp: [F4; GROUPS],
    step: [F4; GROUPS],
    target: [f32; MAX_HARMONICS],
    groups: usize,
    /// Groups with sound in this chunk; the rest are skipped (their phases restart
    /// from `phase64` next chunk anyway).
    live: [bool; GROUPS],
    bands: [BandGroup; BAND_GROUPS],
    band_targets: [f32; NB],
    left: usize,
    /// Fades the voice out over 5 ms when it must go (model swap).
    pub kill: f32,
    kill_step: f32,
    /// Level of the last chunk (for the UI's playheads).
    pub level: f32,
    /// Stretch's factor per lane slot, for the lane frequency and the Stretch it was
    /// computed at. A `powf` per lane per control update is half of a full voice's
    /// time, and a static lane asks for the same one every time. A hit returns the
    /// very same bits, so frequencies stay exact (NaN: nothing stored yet).
    stretch_memo: [(f64, f64); MAX_HARMONICS],
    stretch_memo_at: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            key: 0,
            velocity: 100,
            started: 0,
            envelope: Envelope::default(),
            ratio: 1.0,
            phase64: [0.0; MAX_HARMONICS],
            increments64: [0.0; MAX_HARMONICS],
            noise_ratio: 1.0,
            tau: 0.0,
            wander: 0.0,
            wander_velocity: 0.0,
            wander_noise: Noise::new(10),
            noise: Noise::new(1),
            phase: [F4::default(); GROUPS],
            incr: [F4::default(); GROUPS],
            amp: [F4::default(); GROUPS],
            step: [F4::default(); GROUPS],
            target: [0.0; MAX_HARMONICS],
            groups: 0,
            live: [false; GROUPS],
            bands: [BandGroup::default(); BAND_GROUPS],
            band_targets: [0.0; NB],
            left: 0,
            kill: 1.0,
            kill_step: 0.0,
            level: 0.0,
            stretch_memo: [(f64::NAN, 1.0); MAX_HARMONICS],
            stretch_memo_at: 0.0,
        }
    }
}

/// Where the model is read: up to five (breakpoint, fraction) taps.
struct Taps {
    at: [(usize, f32); 5],
    count: usize,
}

impl Taps {
    fn value(&self, array: &[f32], width: usize, last: usize, i: usize) -> f32 {
        let mut sum = 0.0;
        for &(j, u) in &self.at[..self.count] {
            let a = array[j * width + i];
            let b = array[(j + 1).min(last) * width + i];
            sum += a + (b - a) * u;
        }
        sum / self.count as f32
    }
}

fn db(x: f32) -> f32 {
    if x > 0.0 { 20.0 * x.log10() } else { FLOOR_DB }
}

/// log₂ x for the amplitude path (absolute error 2.7e-5: at most 0.0006 dB of tilt):
/// the exponent bits plus a degree-5 polynomial on the mantissa.
#[inline(always)]
fn log2(x: f32) -> f32 {
    let bits = x.max(1e-30).to_bits();
    let exponent = ((bits >> 23) & 255) as f32 - 127.0;
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000) - 1.0;
    exponent
        + m * (1.441_837_6
            + m * (-0.708_757_5 + m * (0.415_577_3 + m * (-0.194_543_2 + m * 0.045_912_56))))
}

/// 10^(d/20), with silence at the floor.
fn from_db(d: f32) -> f32 {
    if d <= FLOOR_DB {
        0.0
    } else {
        exp2(d * 0.166_096_4)
    }
}

/// Where `hz` falls between the band centres, on log f: (band, fraction towards the
/// next). Located once and read on several envelope rows.
fn envelope_point(tables: &Tables, hz: f32) -> (usize, f32) {
    let centres = &tables.centres;
    if hz <= centres[0] {
        return (0, 0.0);
    }
    let b = centres[1..].partition_point(|&c| c < hz);
    if b >= NB - 1 {
        return (NB - 1, 0.0);
    }
    (
        b,
        (log2(hz) * core::f32::consts::LN_2 - tables.log_centres[b]) * tables.inverse_spans[b],
    )
}

/// A band envelope's value at a located point.
#[inline(always)]
fn envelope_at(row: &[f32], (b, u): (usize, f32)) -> f32 {
    if b + 1 < NB {
        row[b] + (row[b + 1] - row[b]) * u
    } else {
        row[b]
    }
}

/// Constants for every voice at one sample rate.
pub struct Tables {
    pub rate: f32,
    edges: [f32; NB + 1],
    centres: [f32; NB],
    log_centres: [f32; NB],
    /// 1 / ln(centre[b + 1] / centre[b]).
    inverse_spans: [f32; NB],
    /// log2(k) for harmonic k (index k), for the brightness tilt.
    log2_k: [f32; MAX_HARMONICS + 1],
}

impl Tables {
    pub fn new(rate: f32) -> Self {
        let edges = band_edges();
        let centres: [f32; NB] = core::array::from_fn(|b| (edges[b] * edges[b + 1]).sqrt());
        Self {
            rate,
            edges,
            centres,
            log_centres: core::array::from_fn(|b| centres[b].ln()),
            inverse_spans: core::array::from_fn(|b| {
                if b + 1 < NB {
                    1.0 / (centres[b + 1] / centres[b]).ln()
                } else {
                    0.0
                }
            }),
            log2_k: core::array::from_fn(|k| if k == 0 { 0.0 } else { (k as f32).log2() }),
        }
    }
}

impl Voice {
    /// Starts a note. `ratio` is the pitch ratio against the model's root.
    pub fn start(
        &mut self,
        model: &Model,
        settings: &Settings,
        tables: &Tables,
        ratio: f64,
        seed: u32,
    ) {
        let fresh = !self.envelope.is_active();
        self.ratio = ratio;
        self.noise_ratio = (ratio as f32).powf(settings.noise_follow);
        self.tau = (settings.position * model.duration).clamp(0.0, model.duration);
        self.wander = 0.0;
        self.wander_velocity = 0.0;
        self.wander_noise = Noise::new(seed.wrapping_mul(7).wrapping_add(3));
        self.left = 0;
        self.kill = 1.0;
        self.kill_step = 0.0;
        if fresh {
            // A voice that is still sounding keeps its phases and filter states, so a
            // stolen voice glides instead of clicking.
            self.noise = Noise::new(seed);
            self.phase = [F4::default(); GROUPS];
            self.phase64 = [0.0; MAX_HARMONICS];
            self.increments64 = [0.0; MAX_HARMONICS];
            self.amp = [F4::default(); GROUPS];
            for group in &mut self.bands {
                group.s = [F4::default(); 4];
                group.gain = F4::default();
            }
        }
        self.tune_bands(tables);
        self.envelope.gate_on();
    }

    /// Band-pass coefficients for this note's noise colour.
    fn tune_bands(&mut self, tables: &Tables) {
        let rate = tables.rate;
        for (gi, group) in self.bands.iter_mut().enumerate() {
            let mut g = [0.0; 4];
            let mut k = [1.0; 4];
            let mut norm = [0.0; 4];
            for i in 0..4 {
                let b = gi * 4 + i;
                let lo = tables.edges[b] * self.noise_ratio;
                let hi = tables.edges[b + 1] * self.noise_ratio;
                let fc = (lo * hi).sqrt();
                if fc >= 0.45 * rate {
                    continue;
                }
                // Each stage 1/0.6436 as wide as the band: the cascade's −3 dB width
                // is the band. Unit-variance noise through it has power 2·ENBW/rate,
                // with ENBW = π/4 × one stage's width.
                let stage = (hi - lo) / 0.6436;
                g[i] = (core::f32::consts::PI * fc / rate).tan();
                k[i] = stage / fc;
                norm[i] =
                    (rate / (2.0 * core::f32::consts::FRAC_PI_4 * stage)).sqrt() * 3f32.sqrt();
            }
            let a1: [f32; 4] = core::array::from_fn(|i| 1.0 / (1.0 + g[i] * (g[i] + k[i])));
            group.g = g.into();
            group.k = k.into();
            group.a1 = a1.into();
            group.norm = norm.into();
        }
    }

    pub fn release(&mut self) {
        self.envelope.gate_off();
    }

    /// Fades out over 5 ms.
    pub fn kill(&mut self, rate: f32) {
        self.kill_step = 1.0 / (0.005 * rate);
    }

    pub fn is_active(&self) -> bool {
        self.envelope.is_active() && self.kill > 0.0
    }

    /// Adds this voice into `out`.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        out: &mut [f32],
        model: &Model,
        settings: &Settings,
        tables: &Tables,
        adsr: &Adsr,
        velocity_db: f32,
        wobble: Wobble,
    ) {
        let mut i = 0;
        let mut energy = 0.0;
        while i < out.len() {
            if self.left == 0 {
                self.control(model, settings, tables, velocity_db, wobble);
            }
            let n = self.left.min(out.len() - i);
            for sample in &mut out[i..i + n] {
                let mut sum = F4::default();
                for g in 0..self.groups {
                    if !self.live[g] {
                        continue;
                    }
                    // Step first: the ramp reaches its target on the chunk's last sample (as learn.js).
                    self.amp[g] = self.amp[g] + self.step[g];
                    sum = sum + self.amp[g] * sine4(self.phase[g]);
                    let p = self.phase[g] + self.incr[g];
                    self.phase[g] = p - (p + F4::splat(0.5)).floor();
                }
                let x0 = F4::splat(self.noise.white());
                let two = F4::splat(2.0);
                for band in &mut self.bands {
                    let [s0, s1, s2, s3] = band.s;
                    let mut v1 = band.a1 * (s0 + band.g * (x0 - s1));
                    let mut v2 = s1 + band.g * v1;
                    let n0 = two * v1 - s0;
                    let n1 = two * v2 - s1;
                    let x1 = band.k * v1;
                    v1 = band.a1 * (s2 + band.g * (x1 - s3));
                    v2 = s3 + band.g * v1;
                    band.s = [n0, n1, two * v1 - s2, two * v2 - s3];
                    band.gain = band.gain + band.step;
                    sum = sum + band.gain * band.k * v1;
                }
                let [a, b, c, d] = sum.to_array();
                let y = (a + b + c + d) * self.envelope.tick(adsr) * self.kill;
                if self.kill_step > 0.0 {
                    self.kill = (self.kill - self.kill_step).max(0.0);
                }
                energy += y * y;
                *sample += y;
            }
            self.left -= n;
            i += n;
        }
        self.level = (energy / out.len().max(1) as f32).sqrt();
    }

    /// One control update: model time, then targets for every oscillator and band.
    #[allow(clippy::needless_range_loop)] // k is the harmonic number, not just an index
    fn control(
        &mut self,
        model: &Model,
        s: &Settings,
        tables: &Tables,
        velocity_db: f32,
        wobble: Wobble,
    ) {
        let rate = tables.rate;
        let n = CONTROL;
        // Land exactly on the targets, and move every phase a whole chunk on in f64.
        for g in 0..GROUPS {
            let t: [f32; 4] = core::array::from_fn(|i| self.target[g * 4 + i]);
            self.amp[g] = t.into();
        }
        for (p, inc) in self.phase64.iter_mut().zip(&self.increments64) {
            let next = *p + inc * n as f64;
            *p = next - (next + 0.5).floor();
        }
        for (gi, group) in self.bands.iter_mut().enumerate() {
            let t: [f32; 4] = core::array::from_fn(|i| self.band_targets[gi * 4 + i]);
            group.gain = F4::from(t) * group.norm;
        }

        // ── Model time ──
        let (h0, h1) = model.hold;
        if s.hold && self.envelope.is_gated() && self.tau >= h0 && h1 > h0 {
            // Wander inside the hold region: a slow, smoothed random walk.
            self.wander_velocity = (self.wander_velocity + 0.02 * self.wander_noise.white()) * 0.98;
            self.wander = (self.wander + self.wander_velocity * 0.002).clamp(0.0, 1.0);
            self.tau = h0 + (h1 - h0) * self.wander;
        } else {
            self.tau = (self.tau + s.speed * n as f32 / rate).min(model.duration);
        }
        let tau = (self.tau + wobble.position * model.duration).clamp(0.0, model.duration);
        let (j, u) = model.locate(tau);
        let reach = s.blur * 0.5;
        let mut taps = Taps {
            at: [(j, u); 5],
            count: 1,
        };
        if reach > 0.0 {
            for (t, d) in [-1.0, -0.5, 0.0, 0.5, 1.0].iter().enumerate() {
                taps.at[t] = model.locate((tau + d * reach).clamp(0.0, model.duration));
            }
            taps.count = 5;
        }
        let last = model.frames - 1;
        let next = (j + 1).min(last);
        let attack_db = if tau < 0.05 {
            s.attack * 12.0 * (1.0 - tau / 0.05)
        } else {
            0.0
        };
        let tone_db = if s.tone > 0.0 { db(1.0 - s.tone) } else { 0.0 };
        let air_db = if s.tone < 0.0 { db(1.0 + s.tone) } else { 0.0 };
        let velocity_tilt = VELOCITY_TILT_PER_6DB * s.velocity_bright * (velocity_db / 6.0);
        let tilt = s.bright + velocity_tilt + wobble.bright;
        // Frequencies in f64 (see `phase64`).
        let ratio = self.ratio * 2f64.powf(wobble.cents as f64 / 1200.0);
        let rate64 = rate as f64;
        let fade_lo = 0.4 * rate64;
        let fade_hi = 0.45 * rate64;
        let fade = |hz: f64| {
            if hz > fade_lo {
                ((fade_hi - hz) / (fade_hi - fade_lo)) as f32
            } else {
                1.0
            }
        };
        let u64 = u as f64;

        self.target.fill(0.0);
        let mut o = 0;
        let sources = model.source_count;
        if let Some(per_source) = MAX_HARMONICS.checked_div(sources) {
            let scale = (self.ratio.powf(1.0 - s.follow as f64) / 2f64.powf(s.shift as f64)) as f32;
            for (si, source) in model.sources[..sources].iter().enumerate() {
                let at = si * MAX_FRAMES;
                let (f0a, f0b) = (model.f0[at + j], model.f0[at + next]);
                // Linear in Hz between breakpoints (≤ 255 ms apart), as learn.js.
                let f0 = if f0a > 0.0 && f0b > 0.0 {
                    f0a + (f0b - f0a) * u64
                } else {
                    f0a.max(f0b)
                };
                let b = (if s.stretch < 0.0 {
                    source.b * (1.0 + s.stretch)
                } else {
                    source.b + s.stretch * s.stretch * 2e-3
                }) as f64;
                let amps = &model.amps[source.amp_at..];
                let kk = source.k as f32;
                for k in 1..=per_source {
                    let slot = o + k - 1;
                    if f0 <= 0.0 {
                        continue;
                    }
                    let factor = if b == 0.0 {
                        k as f64
                    } else {
                        k as f64 * (1.0 + b * (k * k) as f64).sqrt()
                    };
                    let hz = ratio * f0 * factor;
                    if hz >= fade_hi {
                        continue;
                    }
                    let h = k as f32 * scale;
                    if h > kk + 1.0 {
                        continue;
                    }
                    let lo = (h.floor() as usize).clamp(1, source.k);
                    let hi = (lo + 1).min(source.k);
                    let w = (h - lo as f32).clamp(0.0, 1.0);
                    let mut a = taps.value(amps, source.k, last, lo - 1);
                    if hi != lo {
                        a += (taps.value(amps, source.k, last, hi - 1) - a) * w;
                    }
                    if h > kk {
                        a += (FLOOR_DB - a) * (h - kk);
                    }
                    if a <= FLOOR_DB + 1.0 {
                        continue;
                    }
                    let octaves = if b == 0.0 {
                        tables.log2_k[k]
                    } else {
                        log2(factor as f32)
                    };
                    let d = a + attack_db + velocity_db + tilt * octaves + tone_db;
                    self.target[slot] = from_db(d) * fade(hz);
                    self.increments64[slot] = hz / rate64;
                }
                o += per_source;
            }
        }
        let lanes = model.lanes;
        if lanes > 0
            && matches!(
                model.tier,
                Tier::Inharmonic | Tier::Noisy | Tier::Generic | Tier::ChordAsOne
            )
        {
            let row = &model.lane_env[j * NB..(j + 1) * NB];
            let row_next = &model.lane_env[next * NB..(next + 1) * NB];
            let amps = &model.amps[model.lane_at..];
            let follow = self.ratio.powf(s.follow as f64) * 2f64.powf(s.shift as f64);
            if s.stretch != self.stretch_memo_at {
                self.stretch_memo_at = s.stretch;
                self.stretch_memo.fill((f64::NAN, 1.0));
            }
            for l in 0..lanes.min(MAX_HARMONICS - o) {
                let slot = o + l;
                let (fa, fb) = (
                    model.lane_freq[j * lanes + l],
                    model.lane_freq[next * lanes + l],
                );
                let f = fa + (fb - fa) * u64;
                let stretch = if s.stretch != 0.0 {
                    let (memo_f, memo) = &mut self.stretch_memo[slot];
                    if *memo_f != f {
                        *memo_f = f;
                        *memo = (f / 40.0).powf(0.05 * s.stretch as f64);
                    }
                    *memo
                } else {
                    1.0
                };
                let hz = ratio * f * stretch;
                if hz >= fade_hi {
                    continue;
                }
                let mut a = taps.value(amps, lanes, last, l);
                if a <= FLOOR_DB + 1.0 {
                    continue;
                }
                if s.follow < 1.0 || s.shift != 0.0 {
                    // Interpolated between the two breakpoints, so it never steps.
                    let (q, at) = (
                        envelope_point(tables, (hz / follow) as f32),
                        envelope_point(tables, f as f32),
                    );
                    let now = envelope_at(row, q) - envelope_at(row, at);
                    let then = envelope_at(row_next, q) - envelope_at(row_next, at);
                    a += now + (then - now) * u;
                }
                let d = a
                    + attack_db
                    + velocity_db
                    + tilt * log2(hz.max(20.0) as f32 / 500.0)
                    + tone_db;
                self.target[slot] = from_db(d) * fade(hz);
                self.increments64[slot] = hz / rate64;
            }
            o += lanes;
        }
        self.groups = o.min(MAX_HARMONICS).div_ceil(4);
        let inv = 1.0 / n as f32;
        for g in 0..GROUPS {
            let t: [f32; 4] = core::array::from_fn(|i| self.target[g * 4 + i]);
            let inc: [f32; 4] = core::array::from_fn(|i| self.increments64[g * 4 + i] as f32);
            let phase: [f32; 4] = core::array::from_fn(|i| self.phase64[g * 4 + i] as f32);
            self.step[g] = (F4::from(t) - self.amp[g]) * F4::splat(inv);
            let [a, b, c, d] = self.amp[g].to_array();
            self.live[g] =
                t.iter().any(|&v| v != 0.0) || a != 0.0 || b != 0.0 || c != 0.0 || d != 0.0;
            self.incr[g] = inc.into();
            self.phase[g] = phase.into();
        }

        let pivot = if sources > 0 && model.f0[j] > 0.0 {
            (model.f0[j] * self.ratio) as f32
        } else {
            500.0
        };
        for b in 0..NB {
            let d = taps.value(&model.noise, NB, last, b);
            let centre = tables.centres[b] * self.noise_ratio;
            self.band_targets[b] = if d <= FLOOR_DB + 1.0 || centre as f64 >= fade_hi {
                0.0
            } else {
                from_db(
                    d + attack_db
                        + velocity_db
                        + (tilt * log2((centre / pivot).max(1e-3))).max(-60.0)
                        + air_db,
                )
            };
        }
        for (gi, group) in self.bands.iter_mut().enumerate() {
            let t: [f32; 4] = core::array::from_fn(|i| self.band_targets[gi * 4 + i]);
            group.step = (F4::from(t) * group.norm - group.gain) * F4::splat(inv);
        }
        self.left = n;
    }

    /// Clears the voice, as new. Clearing only the envelope is not enough: the first
    /// control update of the next note starts its ramps from `target` and
    /// `band_targets`, which would still hold the last note's levels.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_polynomial_sine_is_within_minus_100_db() {
        let mut worst = 0.0_f32;
        for i in 0..=100_000 {
            let q = -0.5 + i as f32 / 100_000.0;
            worst = worst.max((sine(q) - (core::f32::consts::TAU * q).sin()).abs());
        }
        assert!(worst < 1e-5, "max error {worst}");
    }
}
