//! The zoomies: what a burst plays (docs/schroedinger.md §6, an assumed vocabulary).
//!
//! A burst lasts 1 bar (weight 3) or 2 bars (weight 1), never past the next 8-bar
//! boundary, and chains 1–3 segments on beat lines. Each segment is one kind:
//!
//! | Kind | Weight | What it plays |
//! |---|---|---|
//! | Stutter | 4 | the segment's first 1/4, 1/8 or 1/16 note, repeated |
//! | Stop | 2 | a tape stop over 1–2 beats, then silence |
//! | Spin-up | 1 | silence, then a spin-up that reaches speed on the segment's end (last segment only) |
//! | Sprint | 2 | the input running left and right in 1/8 or 1/16 steps |
//! | Crush | 2 | the input held for 4, 6 or 8 samples and cut to 5, 6 or 8 bits |
//! | Flanger | 2 | the input plus itself 0.3–4 ms later, swept once a beat or every 2 |
//! | Chorus | 1 | the input with two slowly moving copies 9–18 ms later |
//! | Gate | 3 | the input switched on and off in 1/16 steps (a pattern from the hash) |
//! | Crushed flanger | 1 | the flanger, then the crusher (only with both on) |
//!
//! Every kind reads the capture only, so even the flanger and chorus have no state:
//! they are a few reads behind the write head, swept by the time since the segment
//! began. (No feedback: a feedback path would be state.)
//!
//! Every choice comes from a hash of (Seed, landing beat): no generator state, so the
//! same landing plays the same burst in every run.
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
/// Flanger: the shortest delay and the sweep's depth, seconds.
const FLANGE_MIN: f32 = 0.0003;
const FLANGE_DEPTH: f32 = 0.0037;
/// Chorus: each copy's centre delay and sweep, seconds, and the sweep rates, Hz.
const CHORUS_DELAYS: [f32; 2] = [0.012, 0.015];
const CHORUS_SWING: f32 = 0.003;
const CHORUS_RATES: [f32; 2] = [0.7, 0.9];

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

    fn weights(&self) -> [u32; KINDS.len()] {
        let w = |on: bool, weight: u32| if on { weight } else { 0 };
        [
            w(self.stutter, 4),
            w(self.tape, 2),
            w(self.tape, 1),
            w(self.sprint, 2),
            w(self.crush, 2),
            w(self.flanger, 2),
            w(self.chorus, 1),
            w(self.gate, 3),
            w(self.crush && self.flanger, 1),
        ]
    }
}

/// A crusher's settings: hold (samples) and bits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Crush {
    hold: u64,
    bits: u32,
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
    /// Sweeps once every `period` samples from `start`; crushed afterwards if `crush`.
    Flanger {
        start: u64,
        period: u64,
        crush: Option<Crush>,
    },
    Chorus {
        start: u64,
    },
    /// 1/16 steps of `step` samples; step j is open when bit j % 16 of `pattern` is set.
    Gate {
        start: u64,
        step: u64,
        pattern: u16,
    },
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    kind: Kind,
    /// Its first beat, and the beat after its last.
    from: i64,
    to: i64,
    /// Stutter slice or sprint step, in quarters; tape length, in beats; flanger
    /// sweep, in beats.
    size: f64,
    /// Crusher hold and bits, or the gate's pattern.
    detail: (u64, u32),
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

pub struct Engine {
    rate: f32,
    capture: Capture,
    sinc: Sinc,
    segments: [Segment; 3],
    count: usize,
    /// The segment playing (index), if a burst runs.
    current: Option<usize>,
    spq: f64,
    voice: Voice,
    /// The voice fading out, and how far the fade has gone (samples).
    leaving: Voice,
    fade: u32,
    seam: u32,
    changed: bool,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        let empty = Segment {
            kind: Kind::Stutter,
            from: 0,
            to: 0,
            size: 0.0,
            detail: (0, 0),
        };
        let seam = (SEAM_SECONDS * sample_rate).round().max(2.0) as u32;
        Self {
            rate: sample_rate,
            capture: Capture::new((CAPTURE_SECONDS * sample_rate) as usize),
            sinc: Sinc::new(),
            segments: [empty; 3],
            count: 0,
            current: None,
            spq: 1.0,
            voice: Voice::Live,
            leaving: Voice::Live,
            fade: seam,
            seam,
            changed: false,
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
        palette: Palette,
    ) {
        let weights = palette.weights();
        if weights.iter().all(|&w| w == 0) {
            return;
        }
        let mut draw = Draw::new(seed, beat);
        let bpb = beats_per_bar as i64;
        let bar = beat.div_euclid(bpb);
        let phrase_left = 8 - bar.rem_euclid(8);
        let bars = (if draw.pick(&[3, 1]) == 0 { 1 } else { 2 }).min(phrase_left);
        let beats = bars * bpb;
        let parts = (draw.pick(&[3, 2, 1]) as i64 + 1).min(beats);
        let mut from = beat;
        for p in 0..parts {
            let len = beats / parts + i64::from(p < beats % parts);
            let last = p == parts - 1;
            let mut w = weights;
            if !last {
                w[Kind::SpinUp as usize] = 0; // a spin-up leads into the next downbeat
            }
            if w.iter().all(|&x| x == 0) {
                w[Kind::Stop as usize] = 1;
            }
            let kind = KINDS[draw.pick(&w)];
            let size = match kind {
                Kind::Stutter => [1.0, 0.5, 0.25][draw.pick(&[1, 1, 1])],
                Kind::Sprint => [0.5, 0.25][draw.pick(&[1, 1])],
                Kind::Stop | Kind::SpinUp => ((draw.pick(&[1, 1]) + 1) as f64).min(len as f64),
                Kind::Flanger | Kind::CrushedFlanger => [1.0, 2.0][draw.pick(&[1, 1])],
                Kind::Crush | Kind::Chorus | Kind::Gate => 0.0,
            };
            let detail = match kind {
                Kind::Crush | Kind::CrushedFlanger => (
                    [4, 6, 8][draw.pick(&[1, 1, 1])],
                    [5, 6, 8][draw.pick(&[1, 1, 1])],
                ),
                // Every beat's first 1/16 stays open, so the gate keeps the groove.
                Kind::Gate => ((draw.next() & 0xFFFF) | 0x1111, 0),
                _ => (0, 0),
            };
            self.segments[p as usize] = Segment {
                kind,
                from,
                to: from + len,
                size,
                detail,
            };
            from += len;
        }
        self.count = parts as usize;
        self.spq = spq;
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
                    hold: s.detail.0,
                    bits: s.detail.1,
                },
            },
            Kind::Flanger | Kind::CrushedFlanger => Voice::Flanger {
                start: now,
                period: samples(s.size),
                crush: (s.kind == Kind::CrushedFlanger).then_some(Crush {
                    hold: s.detail.0,
                    bits: s.detail.1,
                }),
            },
            Kind::Chorus => Voice::Chorus { start: now },
            Kind::Gate => Voice::Gate {
                start: now,
                step: samples(0.25),
                pattern: s.detail.0 as u16,
            },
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
        if self.voice == Voice::Live && self.fade >= self.seam {
            return dry;
        }
        let t = now as i64;
        let current = self.render(self.voice, t, true);
        if self.fade >= self.seam {
            return current;
        }
        let old = self.render(self.leaving, t, false);
        let a = smooth((self.fade as f32 + 0.5) / self.seam as f32) * core::f32::consts::FRAC_PI_2;
        let (o, n) = (a.cos(), a.sin());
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
            Voice::Crush { start, crush } => {
                let x = self.capture.at(held(t, start, crush.hold));
                [quantise(x[0], crush.bits), quantise(x[1], crush.bits)]
            }
            Voice::Flanger {
                start,
                period,
                crush,
            } => match crush {
                None => self.flange(t, start, period),
                Some(c) => {
                    let x = self.flange(held(t, start, c.hold), start, period);
                    [quantise(x[0], c.bits), quantise(x[1], c.bits)]
                }
            },
            Voice::Chorus { start } => {
                let x = self.capture.at(t);
                let s = (t - start as i64) as f32 / self.rate;
                let mut y = [0.0; 2];
                for (c, out) in y.iter_mut().enumerate() {
                    let mut wet = 0.0;
                    for k in 0..2 {
                        // The right channel's sweeps run a quarter turn ahead: width.
                        let phase = CHORUS_RATES[k] * s + 0.25 * c as f32 + 0.5 * k as f32;
                        let d = CHORUS_DELAYS[k]
                            + CHORUS_SWING * (core::f32::consts::TAU * phase).sin();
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
                pattern,
            } => {
                let x = self.capture.at(t);
                let since = (t - start as i64) as u64;
                let j = since / step;
                let into = since % step;
                let open = |j: u64| f32::from(pattern >> (j % 16) & 1 == 1);
                // Each step glides from the last over a seam (from the input at j = 0).
                let from = if j == 0 { 1.0 } else { open(j - 1) };
                let g = if into < self.seam as u64 {
                    from + smooth((into as f32 + 0.5) / self.seam as f32) * (open(j) - from)
                } else {
                    open(j)
                };
                [x[0] * g, x[1] * g]
            }
        }
    }

    /// The flanger at `t`: the input plus itself a swept few milliseconds later, the
    /// right channel's sweep a quarter turn ahead.
    fn flange(&self, t: i64, start: u64, period: u64) -> [f32; 2] {
        let x = self.capture.at(t);
        let phase = (t - start as i64) as f32 / period as f32;
        // Never closer than the sinc's half-length, so it never reads the future.
        let shortest = (FLANGE_MIN * self.rate).max(HALF as f32 + 1.0);
        let mut y = [0.0; 2];
        for (c, out) in y.iter_mut().enumerate() {
            let sweep = 0.5 - 0.5 * (core::f32::consts::TAU * (phase + 0.25 * c as f32)).cos();
            let d = shortest + FLANGE_DEPTH * self.rate * sweep;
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
        self.fade = self.seam;
        self.changed = false;
        let _ = self.rate;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;
    const SPQ: f64 = 24000.0;
    const ALL: Palette = Palette::ALL;

    fn plan(seed: u32, beat: i64, palette: Palette) -> Vec<(Kind, i64, i64, f64)> {
        let mut e = Engine::new(RATE);
        e.land(beat, 0, SPQ, 4, seed, palette);
        e.segments[..e.count]
            .iter()
            .map(|s| (s.kind, s.from, s.to, s.size))
            .collect()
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
            detail: (0, 0),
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
