//! The bursts: what plays when the cat lands (docs/schroedinger.md §6, an assumed
//! vocabulary).
//!
//! A burst lasts 1 bar (weight 3) or 2 bars (weight 1), never past the next 8-bar
//! boundary, and changes on beat lines. Each segment is one kind:
//!
//! | Kind | Weight | What it plays |
//! |---|---|---|
//! | Stutter | 4 | the segment's first slice (1/4 … 1/32), repeated |
//! | Stop | 2 | a tape stop over 1/2–2 beats, then silence |
//! | Spin-up | 1 | silence, then a spin-up that reaches speed on the burst's end (last segment only) |
//! | Sprint | 2 | the input running left and right in steps (1/4 … 1/32) |
//! | Crush | 2 | the input held for a few samples and cut to a few bits |
//! | Flanger | 2 | the input plus itself 0.3–4 ms later, swept over 1 beat to 1 bar |
//! | Chorus | 1 | the input with two slowly moving copies 8–19 ms later |
//! | Gate | 3 | the input on and off in turn, in steps (1/8 … 1/32); off lets Density through |
//! | Crushed flanger | 1 | the flanger, then the crusher (only with both on) |
//!
//! **Uncertainty** (u, 0–1) is how far a burst strays from its controls:
//!
//! - u = 0: every beat is a new segment, the kinds that are on take turns in a fixed
//!   order (from a turn drawn per burst), and every value is the one set. A spin-up,
//!   when tape may spin up, ends the burst.
//! - Between: with probability u a segment's kind is drawn by weight instead of taking
//!   its turn; a segment lasts 2 beats with probability u/2 (a bar with u/2 of that);
//!   each knob strays from its setting by up to u times its spread; a choice that is
//!   set moves to a neighbour with probability u/3. Auto always lets the cat pick.
//!
//! Every kind reads the capture only, so even the flanger and chorus have no state:
//! they are a few reads behind the write head, swept by the time since the segment
//! began. (No feedback: a feedback path would be state.)
//!
//! Every choice comes from a hash of (Seed, landing beat) and the controls, which are
//! read when the burst lands and held for it: no generator state, so the same landing
//! plays the same burst in every run, and a knob turned mid-burst can't click.
//!
//! Every segment is a pure function of time and the capture, so a seam is just a
//! crossfade (2 ms) between two of them. Stutter repeats fade with equal gain when the
//! slice's tail resembles what came before its head (correlation > 0.7, both already
//! captured when the first seam starts), else with equal power. Entering and leaving a
//! burst fades with equal power.
//!
//! **Tape.** The read head moves at speed v(τ) and plays at a level ∝ v (a playback
//! head's output follows the tape's speed), so a stopped tape is silent. The speed
//! curves are **assumed** (`STOP_POWER`): no recorded stops have been fitted yet
//! (docs §7, proof 2 open).
//!
//! **Sprint.** Equal-power panning of each channel, limited to a width where the mono
//! sum stays within 1 dB (§7): with gains √2·cos a, √2·sin a around a = π/4, the mono
//! sum of a centred sound falls by cos(width · π/4); 0.55 keeps it at −0.84 dB.

use nxs_dsp::capture::{Capture, HALF, Sinc};

/// Seconds of input kept. Reads never lag more than a beat (a stutter slice, a tape's
/// slip), so 4 s covers tempos down to 15 BPM.
pub const CAPTURE_SECONDS: f32 = 4.0;
const SEAM_SECONDS: f32 = 0.002;
const CORRELATED: f32 = 0.7;
/// Tape speed: stop v = (1 − τ)^P, spin-up v = τ^P. P = 1 (a constant brake) is
/// assumed until recorded stops are fitted.
pub const STOP_POWER: f64 = 1.0;
pub const SPRINT_WIDTH: f32 = 0.55;
/// Flanger: the shortest delay and the sweep's full depth, seconds.
const FLANGE_MIN: f32 = 0.0003;
const FLANGE_DEPTH: f32 = 0.0037;
/// Chorus: each copy's centre delay, the sweep at full depth (seconds), and the second
/// copy's rate against the first (so the two never line up).
const CHORUS_DELAYS: [f32; 2] = [0.012, 0.015];
const CHORUS_SWING: f32 = 0.004;
const CHORUS_SPREAD: f32 = 1.3;
/// The most segments a burst can hold: 2 bars of 8 beats, one per beat.
pub const MAX_SEGMENTS: usize = 16;

/// What the tape may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeMode {
    Both,
    Stop,
    SpinUp,
}

/// A burst's controls, read from the params when it lands and held for the burst.
/// `None` is Auto: the cat picks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    pub palette: Palette,
    /// 0–1: how far the burst strays from the rest (module docs).
    pub uncertainty: f32,
    /// Quarters.
    pub stutter_slice: Option<f64>,
    pub tape: TapeMode,
    /// Beats.
    pub tape_length: Option<f64>,
    /// Quarters.
    pub sprint_step: Option<f64>,
    /// Quarters.
    pub gate_step: Option<f64>,
    /// How much of the input an off step lets through, 0–1.
    pub gate_density: f32,
    /// Seconds.
    pub gate_edge: f32,
    pub crush_bits: f32,
    /// Hold, in samples.
    pub crush_downsample: f32,
    /// Beats; 4 means a bar.
    pub flanger_period: Option<f64>,
    /// 0–1.
    pub flanger_depth: f32,
    /// Hz.
    pub chorus_rate: f32,
    /// 0–1.
    pub chorus_depth: f32,
    /// How long a burst lasts.
    pub length: Length,
}

/// A burst's length: the cat's pick, a note length, or whole bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    /// 1 bar (weight 3) or 2 bars (weight 1).
    Auto,
    /// Quarters; under a beat, the burst ends inside its first beat.
    Notes(f64),
    Bars(i64),
}

/// The Burst Length choices after Auto: 1/16, 1/8, 1/4, 1/2, 1 bar, 2 bars.
pub const LENGTHS: [Length; 6] = [
    Length::Notes(0.25),
    Length::Notes(0.5),
    Length::Notes(1.0),
    Length::Notes(2.0),
    Length::Bars(1),
    Length::Bars(2),
];

impl Controls {
    /// The plugin's defaults.
    pub const DEFAULT: Controls = Controls {
        palette: Palette {
            tape: false,
            ..Palette::ALL
        },
        uncertainty: 0.5,
        stutter_slice: Some(0.25),
        tape: TapeMode::Both,
        tape_length: None,
        sprint_step: None,
        gate_step: Some(0.25),
        gate_density: 0.75,
        gate_edge: 0.002,
        crush_bits: 6.0,
        crush_downsample: 6.0,
        flanger_period: None,
        flanger_depth: 1.0,
        chorus_rate: 0.8,
        chorus_depth: 0.75,
        length: Length::Auto,
    };

    pub fn with(palette: Palette) -> Controls {
        Controls {
            palette,
            ..Controls::DEFAULT
        }
    }
}

/// The values each choice can take, and what Auto picks from (weights).
pub const SLICES: [f64; 4] = [1.0, 0.5, 0.25, 0.125];
const SLICES_AUTO: [u32; 4] = [1, 1, 1, 0];
pub const SPRINT_STEPS: [f64; 4] = [1.0, 0.5, 0.25, 0.125];
const SPRINT_AUTO: [u32; 4] = [0, 1, 1, 0];
pub const GATE_STEPS: [f64; 3] = [0.5, 0.25, 0.125];
const GATE_AUTO: [u32; 3] = [1, 2, 1];
pub const TAPE_LENGTHS: [f64; 3] = [0.5, 1.0, 2.0];
const TAPE_AUTO: [u32; 3] = [0, 1, 1];
/// Flanger sweeps, in beats; the last stands for a bar.
pub const FLANGER_PERIODS: [f64; 3] = [1.0, 2.0, 4.0];
const FLANGER_AUTO: [u32; 3] = [1, 1, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Stutter = 0,
    Stop = 1,
    SpinUp = 2,
    Sprint = 3,
    Crush = 4,
    Flanger = 5,
    Chorus = 6,
    Gate = 7,
    CrushedFlanger = 8,
}

/// Which kinds may play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub stutter: bool,
    pub tape: bool,
    pub sprint: bool,
    pub crush: bool,
    pub flanger: bool,
    pub chorus: bool,
    pub gate: bool,
}

impl Palette {
    pub const ALL: Palette = Palette {
        stutter: true,
        tape: true,
        sprint: true,
        crush: true,
        flanger: true,
        chorus: true,
        gate: true,
    };
    pub const NONE: Palette = Palette {
        stutter: false,
        tape: false,
        sprint: false,
        crush: false,
        flanger: false,
        chorus: false,
        gate: false,
    };
}

/// A crusher's settings: hold (samples) and bits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Crush {
    hold: u64,
    bits: u32,
    /// Where the holds are counted from: the burst's landing, so the segments of one
    /// burst share one grid and a seam between two crushes adds no short hold.
    grid: u64,
}

/// What plays: the input, or one segment's sound.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Voice {
    Live,
    /// Repeats `slice` samples from `start`; `equal_gain` is settled at the first seam.
    Stutter {
        start: u64,
        slice: u64,
        equal_gain: Option<bool>,
    },
    /// Slows to a stop over `length` samples from `start`.
    Stop {
        start: u64,
        length: u64,
    },
    /// Silent until `from`, then speeds up over `length` samples, reading from `from`.
    SpinUp {
        from: u64,
        length: u64,
    },
    /// Pans in steps of `step` samples from `start`.
    Sprint {
        start: u64,
        step: u64,
    },
    Crush {
        start: u64,
        crush: Crush,
    },
    /// Sweeps once every `period` samples from `start`, `depth` 0–1; crushed
    /// afterwards if `crush`.
    Flanger {
        start: u64,
        period: u64,
        depth: f32,
        crush: Option<Crush>,
    },
    Chorus {
        start: u64,
        /// The first copy's sweep rate (Hz) and the depth (0–1).
        rate: f32,
        depth: f32,
    },
    /// Steps of `step` samples, on and off in turn from the segment's start (a beat):
    /// an on step passes the input, an off step passes `floor` of it. Edges glide
    /// over `edge` samples.
    Gate {
        start: u64,
        step: u64,
        floor: f32,
        edge: u32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    kind: Kind,
    /// Its first beat, and the beat after its last.
    from: i64,
    to: i64,
    /// Stutter slice, sprint or gate step, in quarters; tape length or flanger sweep,
    /// in beats.
    size: f64,
    crush: Crush,
    /// Gate: the gain of its off steps, 0–1.
    density: f32,
    /// Flanger or chorus depth, 0–1.
    depth: f32,
    /// Chorus rate (Hz).
    rate: f32,
    /// Gate edge (seconds).
    edge: f32,
}

impl Segment {
    const EMPTY: Segment = Segment {
        kind: Kind::Stutter,
        from: 0,
        to: 0,
        size: 0.0,
        crush: Crush {
            hold: 1,
            bits: 8,
            grid: 0,
        },
        density: 1.0,
        depth: 0.0,
        rate: 0.0,
        edge: 0.0,
    };
}

/// splitmix64: a stateless hash, then a counter-based stream from it.
struct Draw(u64);

impl Draw {
    fn new(seed: u32, beat: i64) -> Self {
        Draw(mix(
            ((seed as u64) << 32) ^ (beat as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ))
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.0)
    }
    /// Uniform in [0, 1).
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
    /// −1 … 1.
    fn swing(&mut self) -> f32 {
        2.0 * self.unit() - 1.0
    }
    /// A choice: Auto picks by the `auto` weights; a set value moves to a neighbour
    /// with probability u/3.
    fn choice(&mut self, set: Option<f64>, values: &[f64], auto: &[u32], u: f32) -> f64 {
        let nudge = self.chance(u / 3.0);
        let up = self.chance(0.5);
        let auto_pick = self.pick(auto);
        match set {
            None => values[auto_pick],
            Some(v) => {
                let i = values.iter().position(|&x| x == v).unwrap_or(0);
                let j = match (nudge, up) {
                    (false, _) => i,
                    (true, true) => (i + 1).min(values.len() - 1),
                    (true, false) => i.saturating_sub(1),
                };
                values[j]
            }
        }
    }
    /// An index drawn with the given weights (at least one non-zero).
    fn pick(&mut self, weights: &[u32]) -> usize {
        let total: u32 = weights.iter().sum();
        let mut r = (self.next() % total as u64) as u32;
        for (i, &w) in weights.iter().enumerate() {
            if r < w {
                return i;
            }
            r -= w;
        }
        weights.len() - 1
    }
}

/// Every fade's shape: 0 → 1 with no corner at either end (smoothstep), so a seam
/// spreads less energy into the top of the spectrum than a straight or quarter-sine
/// ramp, whose slope jumps where it starts and stops.
#[inline]
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// `voice` plays (a processed copy of) the input at `t`, rather than other moments of it.
fn follows(voice: Voice, t: i64) -> bool {
    match voice {
        Voice::Live
        | Voice::Sprint { .. }
        | Voice::Crush { .. }
        | Voice::Flanger { .. }
        | Voice::Chorus { .. }
        | Voice::Gate { .. } => true,
        // A stutter's first slice plays as it arrives.
        Voice::Stutter { start, slice, .. } => t < (start + slice) as i64,
        // A stop starts at speed, at the input (a few samples behind it).
        Voice::Stop { start, .. } => t <= start as i64,
        Voice::SpinUp { .. } => false,
    }
}

/// The crusher's sample and hold: the sample at the start of `t`'s hold.
#[inline]
fn held(t: i64, start: u64, hold: u64) -> i64 {
    let since = (t - start as i64).max(0) as u64;
    (start + since / hold * hold) as i64
}

/// Rounds to `bits` bits (sign included).
#[inline]
fn quantise(x: f32, bits: u32) -> f32 {
    let levels = (1u32 << (bits - 1)) as f32;
    (x * levels).round() / levels
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const KINDS: [Kind; 9] = [
    Kind::Stutter,
    Kind::Stop,
    Kind::SpinUp,
    Kind::Sprint,
    Kind::Crush,
    Kind::Flanger,
    Kind::Chorus,
    Kind::Gate,
    Kind::CrushedFlanger,
];

/// Plans a burst landing on `beat` into `segments`; returns how many it uses (0 when
/// no kind is on). The module docs say what Uncertainty does.
fn plan(
    segments: &mut [Segment; MAX_SEGMENTS],
    beat: i64,
    beats_per_bar: usize,
    seed: u32,
    c: &Controls,
) -> usize {
    let p = c.palette;
    let u = c.uncertainty.clamp(0.0, 1.0);
    let stop_ok = p.tape && c.tape != TapeMode::SpinUp;
    let spin_ok = p.tape && c.tape != TapeMode::Stop;
    // The turn order at u = 0. Tape stands for a stop, or a spin-up ending the burst.
    let turns = [
        (Kind::Stutter, p.stutter),
        (Kind::Stop, p.tape),
        (Kind::Sprint, p.sprint),
        (Kind::Gate, p.gate),
        (Kind::Crush, p.crush),
        (Kind::Flanger, p.flanger),
        (Kind::CrushedFlanger, p.crush && p.flanger),
        (Kind::Chorus, p.chorus),
    ];
    if !turns.iter().any(|t| t.1) {
        return 0;
    }
    let mut draw = Draw::new(seed, beat);
    let bpb = beats_per_bar as i64;
    let bar = beat.div_euclid(bpb);
    let phrase_left = 8 - bar.rem_euclid(8);
    // Drawn whatever the setting, so Auto's plans don't depend on it.
    let auto_bars = if draw.pick(&[3, 1]) == 0 { 1 } else { 2 };
    let end = match c.length {
        Length::Auto => beat + auto_bars.min(phrase_left) * bpb,
        Length::Bars(n) => beat + n.min(phrase_left) * bpb,
        // A note length takes whole beats here; the engine ends one under a beat.
        Length::Notes(q) => beat + (q.ceil() as i64).max(1),
    };
    let mut turn = (draw.next() % turns.len() as u64) as usize;
    let mut from = beat;
    let mut count = 0;
    let mut last_kind: Option<Kind> = None;
    while from < end && count < MAX_SEGMENTS {
        let left = end - from;
        let longer = draw.chance(u * 0.5);
        let bar_long = draw.chance(u * 0.5);
        let mut len = match (longer, bar_long) {
            (false, _) => 1,
            (true, false) => 2,
            (true, true) => bpb,
        }
        .min(left);
        // The tape's length is drawn first: a stop needs room for itself.
        let tape_length = draw.choice(c.tape_length, &TAPE_LENGTHS, &TAPE_AUTO, u);
        let free = draw.chance(u);
        let mut kind = None;
        for _ in 0..2 {
            let ends = len == left;
            kind = if free {
                let mut w = [
                    if p.stutter { 4 } else { 0 },
                    if stop_ok { 2 } else { 0 },
                    if spin_ok && ends { 1 } else { 0 },
                    if p.sprint { 2 } else { 0 },
                    if p.crush { 2 } else { 0 },
                    if p.flanger { 2 } else { 0 },
                    if p.chorus { 1 } else { 0 },
                    if p.gate { 3 } else { 0 },
                    if p.crush && p.flanger { 1 } else { 0 },
                ];
                // No kind twice in a row while another may play.
                if let Some(k) = last_kind {
                    let mut without = w;
                    without[k as usize] = 0;
                    if without.iter().any(|&x| x > 0) {
                        w = without;
                    }
                }
                w.iter().any(|&x| x > 0).then(|| KINDS[draw.pick(&w)])
            } else {
                // The next kind that is on, in turn.
                let mut found = None;
                for _ in 0..turns.len() {
                    let (k, on) = turns[turn % turns.len()];
                    turn += 1;
                    let k = match k {
                        Kind::Stop if ends && spin_ok => Kind::SpinUp,
                        Kind::Stop if !stop_ok => continue,
                        k => k,
                    };
                    if on {
                        found = Some(k);
                        break;
                    }
                }
                found
            };
            if kind.is_some() {
                break;
            }
            // Only a spin-up could play, and it ends the burst: run to the end.
            len = left;
        }
        let Some(kind) = kind else { break };
        if kind == Kind::Stop {
            len = len.max(tape_length.ceil() as i64).min(left);
        }
        segments[count] = fill(&mut draw, kind, from, from + len, bpb, tape_length, c, u);
        count += 1;
        last_kind = Some(kind);
        from += len;
    }
    count
}

/// One segment of `kind` from beat `from` to `to`: its values, strayed by `u`.
#[allow(clippy::too_many_arguments)]
fn fill(
    draw: &mut Draw,
    kind: Kind,
    from: i64,
    to: i64,
    bpb: i64,
    tape_length: f64,
    c: &Controls,
    u: f32,
) -> Segment {
    let mut s = Segment {
        kind,
        from,
        to,
        ..Segment::EMPTY
    };
    s.size = match kind {
        Kind::Stutter => draw.choice(c.stutter_slice, &SLICES, &SLICES_AUTO, u),
        Kind::Sprint => draw.choice(c.sprint_step, &SPRINT_STEPS, &SPRINT_AUTO, u),
        Kind::Gate => draw.choice(c.gate_step, &GATE_STEPS, &GATE_AUTO, u),
        Kind::Stop | Kind::SpinUp => tape_length.min((to - from) as f64),
        Kind::Flanger | Kind::CrushedFlanger => {
            let v = draw.choice(c.flanger_period, &FLANGER_PERIODS, &FLANGER_AUTO, u);
            if v == FLANGER_PERIODS[2] {
                bpb as f64
            } else {
                v
            }
        }
        Kind::Crush | Kind::Chorus => 0.0,
    };
    let bits = (c.crush_bits + 3.0 * u * draw.swing())
        .round()
        .clamp(2.0, 12.0);
    let hold = (c.crush_downsample * (u * draw.swing()).exp2())
        .round()
        .clamp(1.0, 16.0);
    s.crush = Crush {
        hold: hold as u64,
        bits: bits as u32,
        grid: 0,
    };
    s.density = (c.gate_density + 0.25 * u * draw.swing()).clamp(0.0, 1.0);
    s.edge = c.gate_edge;
    let depth = if kind == Kind::Chorus {
        c.chorus_depth
    } else {
        c.flanger_depth
    };
    s.depth = (depth + 0.3 * u * draw.swing()).clamp(0.0, 1.0);
    s.rate = (c.chorus_rate * (u * draw.swing()).exp2()).clamp(0.05, 8.0);
    s
}

pub struct Engine {
    rate: f32,
    capture: Capture,
    sinc: Sinc,
    segments: [Segment; MAX_SEGMENTS],
    count: usize,
    /// The segment playing (index), if a burst runs.
    current: Option<usize>,
    spq: f64,
    voice: Voice,
    /// The voice fading out, and how far the fade has gone (samples).
    leaving: Voice,
    fade: u32,
    /// This seam fades with equal gain: both sides follow the input (decided as the
    /// seam starts).
    equal_gain: bool,
    seam: u32,
    changed: bool,
    /// The sample the running burst landed on.
    landed_at: u64,
    /// Where a burst shorter than a beat ends (`u64::MAX`: at a beat line).
    stop_at: u64,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        let seam = (SEAM_SECONDS * sample_rate).round().max(2.0) as u32;
        Self {
            rate: sample_rate,
            capture: Capture::new((CAPTURE_SECONDS * sample_rate) as usize),
            sinc: Sinc::new(),
            segments: [Segment::EMPTY; MAX_SEGMENTS],
            count: 0,
            current: None,
            spq: 1.0,
            voice: Voice::Live,
            leaving: Voice::Live,
            equal_gain: false,
            fade: seam,
            seam,
            changed: false,
            landed_at: 0,
            stop_at: u64::MAX,
        }
    }

    /// The kind playing now, if a burst runs.
    pub fn kind(&self) -> Option<Kind> {
        self.current.map(|i| self.segments[i].kind)
    }

    /// A burst runs past `beat`: a landing there would cut it.
    pub fn busy_at(&self, beat: i64) -> bool {
        self.current.is_some() && self.segments[self.count - 1].to > beat
    }

    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    /// Plans and starts a burst on downbeat `beat`, at sample `now`.
    pub fn land(
        &mut self,
        beat: i64,
        now: u64,
        spq: f64,
        beats_per_bar: usize,
        seed: u32,
        controls: &Controls,
    ) {
        let count = plan(&mut self.segments, beat, beats_per_bar, seed, controls);
        if count == 0 {
            return;
        }
        self.count = count;
        self.spq = spq;
        self.landed_at = now;
        self.stop_at = match controls.length {
            Length::Notes(q) if q < 1.0 => now + (q * spq).round().max(1.0) as u64,
            _ => u64::MAX,
        };
        self.start_segment(0, now);
    }

    /// Tests and tools: plays one segment of `kind` alone for `beats` beats from
    /// sample `now`, at the set values (no uncertainty), with no seam after its start.
    #[doc(hidden)]
    pub fn solo(&mut self, kind: Kind, controls: &Controls, now: u64, spq: f64, beats: i64) {
        let mut draw = Draw::new(0, 0);
        let tape = controls.tape_length.unwrap_or(1.0);
        self.segments[0] = fill(&mut draw, kind, 0, beats, 4, tape, controls, 0.0);
        self.count = 1;
        self.spq = spq;
        self.landed_at = now;
        self.start_segment(0, now);
    }

    /// A beat line at sample `now`: moves to the next segment, or ends the burst.
    pub fn beat(&mut self, beat: i64, now: u64) {
        let Some(i) = self.current else { return };
        if beat < self.segments[i].to {
            return;
        }
        if i + 1 < self.count {
            self.start_segment(i + 1, now);
        } else {
            self.current = None;
            self.switch(Voice::Live);
        }
    }

    /// The song jumped: back to the input.
    pub fn cut(&mut self) {
        self.stop_at = u64::MAX;
        if self.current.take().is_some() {
            self.switch(Voice::Live);
        }
    }

    fn start_segment(&mut self, i: usize, now: u64) {
        let s = self.segments[i];
        let samples = |quarters: f64| (quarters * self.spq).round().max(1.0) as u64;
        let voice = match s.kind {
            Kind::Stutter => Voice::Stutter {
                start: now,
                slice: samples(s.size),
                equal_gain: None,
            },
            Kind::Stop => Voice::Stop {
                start: now,
                length: samples(s.size),
            },
            Kind::SpinUp => {
                let length = samples(s.size);
                let total = samples((s.to - s.from) as f64);
                Voice::SpinUp {
                    from: now + total.saturating_sub(length),
                    length,
                }
            }
            Kind::Sprint => Voice::Sprint {
                start: now,
                step: samples(s.size),
            },
            Kind::Crush => Voice::Crush {
                start: now,
                crush: Crush {
                    grid: self.landed_at,
                    ..s.crush
                },
            },
            Kind::Flanger | Kind::CrushedFlanger => Voice::Flanger {
                start: now,
                period: samples(s.size),
                depth: s.depth,
                crush: (s.kind == Kind::CrushedFlanger).then_some(Crush {
                    grid: self.landed_at,
                    ..s.crush
                }),
            },
            Kind::Chorus => Voice::Chorus {
                start: now,
                rate: s.rate,
                depth: s.depth,
            },
            Kind::Gate => {
                let step = samples(s.size);
                // An edge never takes more than half a step, nor less than a seam.
                let edge = ((s.edge * self.rate) as u64)
                    .max(self.seam as u64)
                    .min(step / 2)
                    .max(1);
                Voice::Gate {
                    start: now,
                    step,
                    floor: s.density,
                    edge: edge as u32,
                }
            }
        };
        self.current = Some(i);
        self.switch(voice);
    }

    fn switch(&mut self, voice: Voice) {
        // A fade in progress keeps its outgoing voice: one fade at a time.
        if self.fade >= self.seam {
            self.leaving = self.voice;
        }
        self.voice = voice;
        self.fade = 0;
        self.changed = true;
    }

    /// One sample: records the input (`dry`, at sample `now`) and returns the output.
    #[inline]
    pub fn tick(&mut self, dry: [f32; 2], now: u64) -> [f32; 2] {
        self.capture.push(now, dry);
        if now >= self.stop_at {
            self.cut();
        }
        if self.voice == Voice::Live && self.fade >= self.seam {
            return dry;
        }
        let t = now as i64;
        let current = self.render(self.voice, t, true);
        if self.fade >= self.seam {
            return current;
        }
        if self.fade == 0 {
            self.equal_gain = follows(self.leaving, t) && follows(self.voice, t);
        }
        let old = self.render(self.leaving, t, false);
        let x = smooth((self.fade as f32 + 0.5) / self.seam as f32);
        // Two processed copies of the same input are correlated: an equal-power fade
        // between them would swell by up to 3 dB.
        let (o, n) = if self.equal_gain {
            (1.0 - x, x)
        } else {
            let a = x * core::f32::consts::FRAC_PI_2;
            (a.cos(), a.sin())
        };
        self.fade += 1;
        [old[0] * o + current[0] * n, old[1] * o + current[1] * n]
    }

    fn render(&mut self, voice: Voice, t: i64, settle: bool) -> [f32; 2] {
        match voice {
            Voice::Live => self.capture.at(t),
            Voice::Stutter {
                start,
                slice,
                equal_gain,
            } => {
                let (start, slice) = (start as i64, slice as i64);
                let since = t - start;
                if since < slice {
                    return self.capture.at(t); // the first slice plays as it arrives
                }
                let into = since % slice;
                let head = self.capture.at(start + into);
                let seam = self.seam as i64;
                if into >= seam {
                    return head;
                }
                let equal_gain = match equal_gain {
                    Some(e) => e,
                    None => {
                        let e =
                            self.correlation(start + slice - seam, start - seam, seam) > CORRELATED;
                        if settle && let Voice::Stutter { equal_gain, .. } = &mut self.voice {
                            *equal_gain = Some(e);
                        }
                        e
                    }
                };
                // The repeat before goes on past its end while the head fades in.
                let tail = self.capture.at(start + slice + into);
                let x = smooth((into as f32 + 0.5) / seam as f32);
                let (o, n) = if equal_gain {
                    (1.0 - x, x)
                } else {
                    let a = x * core::f32::consts::FRAC_PI_2;
                    (a.cos(), a.sin())
                };
                [tail[0] * o + head[0] * n, tail[1] * o + head[1] * n]
            }
            Voice::Stop { start, length } => {
                let tau = (t - start as i64) as f64 / length as f64;
                if tau >= 1.0 {
                    return [0.0; 2];
                }
                let left = 1.0 - tau;
                let v = left.powf(STOP_POWER);
                // Position: ∫v, read HALF samples late so the sinc never needs the future.
                let p = start as f64
                    + length as f64 * (1.0 - left.powf(STOP_POWER + 1.0)) / (STOP_POWER + 1.0)
                    - HALF as f64;
                let y = self.sinc.read(&self.capture, p);
                [y[0] * v as f32, y[1] * v as f32]
            }
            Voice::SpinUp { from, length } => {
                if t < from as i64 {
                    return [0.0; 2];
                }
                let since = (t - from as i64) as f64;
                let tau = (since / length as f64).min(1.0);
                let v = tau.powf(STOP_POWER);
                // Up to speed, the head runs on at 1× (a seam may still be playing it).
                let p = from as f64
                    + length as f64 * tau.powf(STOP_POWER + 1.0) / (STOP_POWER + 1.0)
                    + (since - length as f64).max(0.0)
                    - HALF as f64;
                let y = self.sinc.read(&self.capture, p);
                [y[0] * v as f32, y[1] * v as f32]
            }
            Voice::Sprint { start, step } => {
                let x = self.capture.at(t);
                let since = (t - start as i64) as u64;
                let j = since / step;
                let into = since % step;
                let side = |j: u64| if j.is_multiple_of(2) { -1.0f32 } else { 1.0 };
                // Each step glides from the last over a seam, so a step never clicks.
                let pan = if into < self.seam as u64 {
                    let from = if j == 0 { 0.0 } else { side(j - 1) };
                    let k = smooth((into as f32 + 0.5) / self.seam as f32);
                    from + k * (side(j) - from)
                } else {
                    side(j)
                };
                let a = core::f32::consts::FRAC_PI_4 * (1.0 + SPRINT_WIDTH * pan);
                let g = core::f32::consts::SQRT_2;
                [x[0] * g * a.cos(), x[1] * g * a.sin()]
            }
            Voice::Crush { crush, .. } => {
                let x = self.capture.at(held(t, crush.grid, crush.hold));
                [quantise(x[0], crush.bits), quantise(x[1], crush.bits)]
            }
            Voice::Flanger {
                start,
                period,
                depth,
                crush,
            } => match crush {
                None => self.flange(t, start, period, depth),
                Some(c) => {
                    let x = self.flange(held(t, c.grid, c.hold), start, period, depth);
                    [quantise(x[0], c.bits), quantise(x[1], c.bits)]
                }
            },
            Voice::Chorus { start, rate, depth } => {
                let x = self.capture.at(t);
                let s = (t - start as i64) as f32 / self.rate;
                let mut y = [0.0; 2];
                for (c, out) in y.iter_mut().enumerate() {
                    let mut wet = 0.0;
                    for (k, centre) in CHORUS_DELAYS.iter().enumerate() {
                        // The right channel's sweeps run a quarter turn ahead: width.
                        let r = if k == 0 { rate } else { rate * CHORUS_SPREAD };
                        let phase = r * s + 0.25 * c as f32 + 0.5 * k as f32;
                        let d =
                            centre + CHORUS_SWING * depth * (core::f32::consts::TAU * phase).sin();
                        wet += self
                            .sinc
                            .read(&self.capture, t as f64 - (d * self.rate) as f64)[c];
                    }
                    *out = 0.7 * x[c] + 0.4 * wet;
                }
                y
            }
            Voice::Gate {
                start,
                step,
                floor,
                edge,
            } => {
                let x = self.capture.at(t);
                let since = (t - start as i64) as u64;
                let j = since / step;
                let into = since % step;
                let open = |j: u64| if j.is_multiple_of(2) { 1.0 } else { floor };
                // Each step glides from the last over its edge (from the input at j = 0).
                let from = if j == 0 { 1.0 } else { open(j - 1) };
                let g = if into < edge as u64 {
                    from + smooth((into as f32 + 0.5) / edge as f32) * (open(j) - from)
                } else {
                    open(j)
                };
                [x[0] * g, x[1] * g]
            }
        }
    }

    /// The flanger at `t`: the input plus itself a swept few milliseconds later, the
    /// right channel's sweep a quarter turn ahead.
    fn flange(&self, t: i64, start: u64, period: u64, depth: f32) -> [f32; 2] {
        let x = self.capture.at(t);
        let phase = (t - start as i64) as f32 / period as f32;
        // Never closer than the sinc's half-length, so it never reads the future.
        let shortest = (FLANGE_MIN * self.rate).max(HALF as f32 + 1.0);
        let mut y = [0.0; 2];
        for (c, out) in y.iter_mut().enumerate() {
            let sweep = 0.5 - 0.5 * (core::f32::consts::TAU * (phase + 0.25 * c as f32)).cos();
            let d = shortest + FLANGE_DEPTH * depth * self.rate * sweep;
            let late = self.sinc.read(&self.capture, t as f64 - d as f64)[c];
            *out = 0.6 * (x[c] + late);
        }
        y
    }

    /// Normalised correlation of the mid of two captured stretches of `n` samples.
    fn correlation(&self, a: i64, b: i64, n: i64) -> f32 {
        let (mut ab, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..n {
            let x = self.capture.at(a + i);
            let y = self.capture.at(b + i);
            let (x, y) = (x[0] + x[1], y[0] + y[1]);
            ab += x * y;
            aa += x * x;
            bb += y * y;
        }
        if aa <= 1e-12 || bb <= 1e-12 {
            return 0.0;
        }
        ab / (aa * bb).sqrt()
    }

    pub fn reset(&mut self) {
        self.capture.clear();
        self.count = 0;
        self.current = None;
        self.voice = Voice::Live;
        self.leaving = Voice::Live;
        self.equal_gain = false;
        self.fade = self.seam;
        self.changed = false;
        self.stop_at = u64::MAX;
        let _ = self.rate;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;
    const SPQ: f64 = 24000.0;
    const ALL: Palette = Palette::ALL;

    fn plan_with(seed: u32, beat: i64, c: &Controls) -> Vec<Segment> {
        let mut segments = [Segment::EMPTY; MAX_SEGMENTS];
        let n = super::plan(&mut segments, beat, 4, seed, c);
        segments[..n].to_vec()
    }

    fn plan(seed: u32, beat: i64, palette: Palette) -> Vec<(Kind, i64, i64, f64)> {
        plan_with(seed, beat, &Controls::with(palette))
            .iter()
            .map(|s| (s.kind, s.from, s.to, s.size))
            .collect()
    }

    #[test]
    fn a_gate_is_on_and_off_in_turn_and_its_off_steps_pass_the_density() {
        let spq = 24_000.0;
        let mut e = Engine::new(48_000.0);
        let gate = Palette {
            gate: true,
            ..Palette::NONE
        };
        let c = Controls {
            uncertainty: 0.0,
            gate_step: Some(0.25),
            gate_density: 0.75,
            ..Controls::with(gate)
        };
        e.land(0, 0, spq, 4, 0, &c);
        // A steady input: the output is the gate's gain.
        let y: Vec<f32> = (0..spq as u64).map(|t| e.tick([1.0, 1.0], t)[0]).collect();
        let step = (0.25 * spq) as usize;
        // Read each step past its edge: on, off, on, off.
        for (k, want) in [1.0, 0.75, 1.0, 0.75].into_iter().enumerate() {
            let at = k * step + step / 2;
            assert!((y[at] - want).abs() < 1e-6, "step {k}: {}", y[at]);
        }
    }

    #[test]
    fn burst_length_sets_how_long_a_burst_plays() {
        let with = |length| Controls {
            length,
            ..Controls::DEFAULT
        };
        for seed in 0..20 {
            // Whole bars (4/4), and note lengths in whole beats, at least one.
            for (length, beats) in [
                (Length::Bars(1), 4),
                (Length::Bars(2), 8),
                (Length::Notes(2.0), 2),
                (Length::Notes(1.0), 1),
                (Length::Notes(0.25), 1),
            ] {
                let p = plan_with(seed, 0, &with(length));
                assert_eq!(p.last().unwrap().to, beats, "{length:?}");
            }
            // Auto plans are the same as before the setting existed.
            let kinds = |c: &Controls| {
                plan_with(seed, 64, c)
                    .iter()
                    .map(|s| (s.kind, s.from, s.to, s.size))
                    .collect::<Vec<_>>()
            };
            assert_eq!(kinds(&with(Length::Auto)), kinds(&Controls::DEFAULT));
        }
        // A 1/16 burst returns to the input a sixteenth (and one seam) after landing.
        let spq = 24_000.0;
        let mut e = Engine::new(48_000.0);
        let palette = Palette {
            stutter: true,
            ..Palette::NONE
        };
        let c = Controls {
            length: Length::Notes(0.25),
            uncertainty: 0.0,
            ..Controls::with(palette)
        };
        e.land(0, 0, spq, 4, 0, &c);
        let input = |t: u64| [((t as f32) * 0.01).sin(), 0.0];
        let mut last_wet = 0;
        for t in 0..spq as u64 {
            let y = e.tick(input(t), t);
            if y != input(t) {
                last_wet = t;
            }
        }
        let sixteenth = (0.25 * spq) as u64;
        assert!(e.kind().is_none());
        assert!(
            last_wet >= sixteenth - 1 && last_wet < sixteenth + 200,
            "{last_wet}"
        );
    }

    #[test]
    fn a_plan_depends_only_on_seed_and_beat() {
        assert_eq!(plan(3, 64, ALL), plan(3, 64, ALL));
        let differ = (0..20)
            .filter(|&s| plan(s, 64, ALL) != plan(0, 64, ALL))
            .count();
        assert!(differ > 10);
    }

    #[test]
    fn plans_fill_whole_bars_within_the_phrase_and_respect_the_palette() {
        let tape = Palette {
            tape: true,
            ..Palette::NONE
        };
        for seed in 0..50 {
            for beat in (0..64).step_by(4) {
                let p = plan(seed, beat, ALL);
                assert_eq!(p[0].1, beat);
                let end = p.last().unwrap().2;
                assert!(end - beat == 4 || end - beat == 8);
                // Never past the next 8-bar boundary.
                assert!(end <= (beat / 32 + 1) * 32);
                for w in p.windows(2) {
                    assert_eq!(w[0].2, w[1].1);
                    assert_ne!(w[0].0, Kind::SpinUp, "a spin-up only ends a burst");
                }
                assert!(
                    plan(seed, beat, tape)
                        .iter()
                        .all(|s| matches!(s.0, Kind::Stop | Kind::SpinUp))
                );
            }
        }
        assert!(plan(0, 0, Palette::NONE).is_empty());
    }

    #[test]
    fn with_no_uncertainty_kinds_take_turns_every_beat_at_the_set_values() {
        let c = Controls {
            uncertainty: 0.0,
            stutter_slice: Some(0.125),
            gate_step: Some(0.5),
            crush_bits: 4.0,
            crush_downsample: 3.0,
            tape: TapeMode::Stop,
            tape_length: Some(1.0),
            ..Controls::DEFAULT
        };
        for seed in 0..20 {
            for beat in (0..64).step_by(4) {
                let p = plan_with(seed, beat, &c);
                for (a, b) in p.iter().zip(p.iter().skip(1)) {
                    assert_eq!(a.to - a.from, 1, "a new segment every beat");
                    assert_ne!(a.kind, b.kind, "turns, never twice running");
                }
                for s in &p {
                    match s.kind {
                        Kind::Stutter => assert_eq!(s.size, 0.125),
                        Kind::Gate => assert_eq!(s.size, 0.5),
                        Kind::Crush => assert_eq!((s.crush.bits, s.crush.hold), (4, 3)),
                        Kind::SpinUp => panic!("the tape only stops"),
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn uncertainty_varies_lengths_and_values_within_their_ranges() {
        let c = Controls {
            uncertainty: 1.0,
            ..Controls::DEFAULT
        };
        let (mut longer, mut bits) = (0, std::collections::BTreeSet::new());
        for seed in 0..40 {
            for beat in (0..64).step_by(4) {
                let p = plan_with(seed, beat, &c);
                for w in p.windows(2) {
                    assert_ne!(w[0].kind, w[1].kind);
                    assert_ne!(w[0].kind, Kind::SpinUp, "a spin-up only ends a burst");
                }
                for s in &p {
                    longer += usize::from(s.to - s.from > 1);
                    bits.insert(s.crush.bits);
                    assert!((2..=12).contains(&s.crush.bits));
                    assert!((1..=16).contains(&s.crush.hold));
                    assert!((0.0..=1.0).contains(&s.depth));
                }
            }
        }
        assert!(longer > 50, "{longer} segments longer than a beat");
        assert!(bits.len() >= 5, "{bits:?}");
    }

    #[test]
    fn a_spin_up_only_tape_runs_to_the_end_of_the_burst() {
        let c = Controls {
            palette: Palette {
                tape: true,
                ..Palette::NONE
            },
            tape: TapeMode::SpinUp,
            uncertainty: 0.0,
            ..Controls::DEFAULT
        };
        for beat in (0..64).step_by(4) {
            let p = plan_with(3, beat, &c);
            assert_eq!(p.len(), 1);
            assert_eq!(p[0].kind, Kind::SpinUp);
        }
    }

    /// Runs a burst of one kind on a 440 Hz tone.
    fn render(kind: Kind, size: f64, beats: i64) -> Vec<[f32; 2]> {
        let mut e = Engine::new(RATE);
        let tone = |t: u64| {
            let x = (2.0 * core::f32::consts::PI * 440.0 * t as f32 / RATE).sin() * 0.5;
            [x, x]
        };
        let lead = 48000u64;
        let mut out = vec![];
        for t in 0..lead {
            e.tick(tone(t), t);
        }
        e.segments[0] = Segment {
            kind,
            from: 0,
            to: beats,
            size,
            ..Segment::EMPTY
        };
        e.count = 1;
        e.spq = SPQ;
        e.start_segment(0, lead);
        for t in lead..lead + beats as u64 * SPQ as u64 + 4800 {
            if (t - lead).is_multiple_of(SPQ as u64) && t > lead {
                e.beat(((t - lead) / SPQ as u64) as i64, t);
            }
            out.push(e.tick(tone(t), t));
        }
        out
    }

    #[test]
    fn a_tape_stop_ends_in_silence_and_the_burst_returns_to_the_input() {
        let out = render(Kind::Stop, 1.0, 2);
        let n = SPQ as usize;
        let peak = |a: usize, b: usize| out[a..b].iter().map(|s| s[0].abs()).fold(0.0, f32::max);
        assert!(peak(n + 100, 2 * n) == 0.0, "silent after the stop");
        assert!(peak(0, 1000) > 0.4);
        assert!(peak(2 * n + 200, 2 * n + 4800) > 0.4, "back to the input");
        assert!(out.iter().all(|s| s[0].is_finite()));
    }

    #[test]
    fn a_sprint_keeps_the_mono_sum_within_1_db() {
        let out = render(Kind::Sprint, 0.25, 4);
        let worst = out
            .iter()
            .map(|s| (s[0] + s[1]) / 2.0)
            .collect::<Vec<_>>()
            .chunks(1200)
            .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt())
            .fold(f32::MAX, f32::min);
        // The tone's mono sum is 0.5 / √2 RMS.
        let loss = 20.0 * (worst / (0.5 / core::f32::consts::SQRT_2)).log10();
        assert!(loss > -1.0, "{loss:.2} dB");
    }
}
