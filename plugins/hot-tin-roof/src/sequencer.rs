//! The sequencer: four lanes, each its own loop, with rolls that lead into their hits.
//!
//! Nothing here counts along. Every block, each lane works out from the song position
//! alone which hits fall into the block, and on which sample. That is what makes a
//! loop, a jump, a tempo change and any block size play exactly the same hits.
//!
//! ```text
//!  lane step k  ── its own Rate (1/16, 1/32T, ...) from the song start
//!     grid time  k·L          (L = the lane's step length in quarters)
//!     pattern    k mod Steps  (Euclid: Hits spread over Steps, turned by Rotate; or drawn,
//!                             as drawn)
//!     bar        floor(k·L / Bar)    and j, the step's index inside that bar
//!     choices    hash(Seed, bar or Lock Bar, lane, j): Mutate, Chance, Roll
//!     time       T_k = k·L + swing (odd steps) + Push/Drag
//! ```
//!
//! **Rolls lead into their hit.** A rolling step plays `n` hits that end exactly on
//! its time T, spread over (n − 1) × the roll's mean gap G. With Curve the gaps grow
//! (slowing down, Curve > 0) or shrink geometrically, last gap / first gap = 2^Curve:
//!
//! ```text
//!   r = (2^Curve)^(1/(n−2)),  g₁ = S·(r − 1)/(r^(n−1) − 1),  S = (n − 1)·G
//!   t_i = T − g₁·(r^(n−1) − r^i)/(r − 1)       (r = 1: t_i = T − (n−1−i)·G)
//!         └ i = n−1 gives T exactly: the roll ends on its step
//! ```
//!
//! Times are in song quarters, so a roll keeps its shape across a tempo change and
//! its end stays on the step. A roll owns its span: a plain hit of the same lane whose
//! time falls inside a later roll's span [t₀, T) gives way. Two rolls never collide:
//! when a roll's span reaches back over an earlier rolling step, it plays only its hits
//! after that step, so every roll still ends on its own step and back-to-back rolls
//! (a held fill) run on as one.
//!
//! **Which block fires a hit.** A hit at song time t fires on sample
//! `n = ceil((t − p₀)·spq)` of the block starting at p₀ (Boots & Cats' rule): the first
//! sample at or after t. While the position runs on, each lane remembers the last hit
//! it fired, so a hit on a block boundary fires once; a hit up to one sample late (host
//! rounding) still fires, at sample 0. After a jump it forgets, and only hits from the
//! new position on fire: a roll already under way when the jump lands is picked up
//! from its next hit.

use nxs_dsp::hash::Draw;

pub const LANES: usize = 4;
pub const MAX_STEPS: usize = 32;
pub const MIN_REPEATS: u32 = 2;
pub const MAX_REPEATS: u32 = 16;

/// Lane step lengths, in quarters as (numerator, denominator): 1/8, 1/16, 1/32 and
/// their triplets. Exact fractions, so bars and steps line up without rounding.
pub const RATES: [(i64, i64); 6] = [(1, 2), (1, 4), (1, 8), (1, 3), (1, 6), (1, 12)];
/// Synced roll gaps, in quarters: 1/32, 1/48, 1/64, 1/96 and 1/128 notes.
pub const ROLL_NOTES: [f64; 5] = [1.0 / 8.0, 1.0 / 12.0, 1.0 / 16.0, 1.0 / 24.0, 1.0 / 32.0];

/// Mutate 100 % flips a step (a hit drops out, a rest gains a ghost) with this chance.
pub const FLIP_AT_FULL_MUTATE: f32 = 0.25;
/// Step levels: a plain hit, an accent (drawn steps only) and a ghost (Mutate).
pub const HIT_GAIN: f32 = 0.8;
pub const ACCENT_GAIN: f32 = 1.0;
pub const GHOST_GAIN: f32 = 0.45;

/// Steps evaluated at most per lane and block. Covers 16 repeats at the slowest free
/// rate (45 ms) on 1/32T steps up to about 500 BPM; beyond, the farthest steps of the
/// look-ahead are skipped (a roll that would start that early starts later).
const WINDOW: usize = 1024;
/// Hits one block can fire in all, over all lanes.
pub const MAX_EVENTS: usize = 256;
/// A tolerance for rounding in `ceil`, in samples.
const EPSILON: f64 = 1e-6;

/// A step's pattern value: off, a hit, or an accented hit.
pub type StepValue = u8;

/// What a lane plays, read from the params once per block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneSettings {
    pub steps: u32,
    pub hits: u32,
    pub rotate: u32,
    /// Index into [`RATES`].
    pub rate: usize,
    pub chance: f32,
    /// Share of a step pair the first step gets: 0.5 straight .. 0.75.
    pub swing: f64,
    /// Push (negative, early) or drag (positive, late), seconds.
    pub push_seconds: f64,
    pub roll_chance: f32,
    pub repeats: u32,
    /// `Some(index into ROLL_NOTES)` when synced, else the free gap in seconds.
    pub roll_sync: Option<usize>,
    pub roll_seconds: f64,
    /// −1..1: last gap / first gap = 2^curve.
    pub curve: f64,
    /// Semitones the roll's first hit is away from its last (the step's own pitch).
    pub roll_pitch: f32,
    /// Decay of a roll's hits before the last, as a share of the voice's.
    pub roll_decay: f32,
    /// Hand-drawn steps instead of Euclid.
    pub drawn: bool,
}

impl Default for LaneSettings {
    fn default() -> Self {
        Self {
            steps: 16,
            hits: 4,
            rotate: 0,
            rate: 1,
            chance: 1.0,
            swing: 0.5,
            push_seconds: 0.0,
            roll_chance: 0.0,
            repeats: 4,
            roll_sync: None,
            roll_seconds: 0.014,
            curve: 0.0,
            roll_pitch: 0.0,
            roll_decay: 0.5,
            drawn: false,
        }
    }
}

/// Settings that every lane shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Globals {
    pub seed: u32,
    pub mutate: f32,
    /// The bar whose choices repeat while Lock is on.
    pub lock: Option<i64>,
    /// Bar length in quarters.
    pub bar: i64,
}

impl Default for Globals {
    fn default() -> Self {
        Self {
            seed: 0,
            mutate: 0.0,
            lock: None,
            bar: 4,
        }
    }
}

/// Whether pattern step `index` of an Euclidean rhythm of `hits` in `steps` is a hit:
/// the hits spread as evenly as whole steps allow, the first on step 0, then the
/// whole pattern turned `rotate` steps later.
pub fn euclid(index: u32, steps: u32, hits: u32, rotate: u32) -> bool {
    let steps = steps.max(1);
    let hits = hits.min(steps);
    let i = (index + steps - rotate % steps) % steps;
    (i * hits) % steps < hits
}

/// Floor and ceiling division for i64 (positive divisors).
fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}
fn ceil_div(a: i64, b: i64) -> i64 {
    -(-a).div_euclid(b)
}

/// A step as the hash decided it, before any timing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decision {
    pub plays: bool,
    pub gain: f32,
    /// What the display shows: 0 off, 1 hit, 2 accent, 3 ghost (Mutate added it).
    pub kind: u8,
    pub rolls: bool,
    /// The step's bar (Lock Bar while locked) and its index in the bar: the place its
    /// hits' own randomness is keyed by.
    pub bar: i64,
    pub j: i64,
}

/// One hit to fire in this block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Event {
    /// Sample in the block.
    pub offset: usize,
    pub lane: usize,
    pub gain: f32,
    /// Semitones from the voice's own pitch (Roll Pitch).
    pub pitch: f32,
    /// The voice's decay is multiplied by this (Roll Decay).
    pub decay: f32,
    /// A key for the hit's own randomness (noise, Vary).
    pub key: u64,
    /// Index in its roll, and the roll's length (1 for a plain hit).
    pub index: u32,
    pub of: u32,
}

/// What one lane remembers between blocks. All of it describes the past, so a jump
/// (or `reset`) clears it.
#[derive(Clone, Copy, Debug, Default)]
struct LaneState {
    /// Song time of the last hit fired, while the position runs on.
    last: Option<f64>,
    /// A held fill key: its level, and the span of song time whose rolls it forces.
    fill: Option<(f32, f64, f64)>,
}

/// A memo of [`Decision`]s by step, cleared whenever what they depend on changes.
/// Built on the heap: wasm's stack is small.
struct Cache {
    keys: Box<[i64]>,
    values: Box<[Decision]>,
}

pub struct Sequencer {
    lanes: [LaneState; LANES],
    /// Where the next block should start if nothing jumps (quarters).
    expected: Option<f64>,
    /// Per lane: the decisions, and the settings they were made with.
    caches: [Cache; LANES],
    cached_with: [Option<(LaneSettings, Globals)>; LANES],
    /// Scratch for one lane's window of steps: (step, decision, time, roll start).
    window: Box<[(i64, Decision, f64, f64)]>,
    /// Per window entry: the earliest roll span start among the entries after it.
    later_start: Box<[f64]>,
    events: Box<[Event]>,
    len: usize,
}

impl Default for Sequencer {
    fn default() -> Self {
        Self::new()
    }
}

/// The span and timing of one lane in one block.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Step length, quarters.
    pub step: f64,
    /// Push/Drag, quarters.
    pub push: f64,
    /// Mean roll gap, quarters.
    pub gap: f64,
}

impl Timing {
    pub fn new(s: &LaneSettings, samples_per_quarter: f64, sample_rate: f64) -> Self {
        let (num, den) = RATES[s.rate.min(RATES.len() - 1)];
        let quarters = |seconds: f64| seconds * sample_rate / samples_per_quarter;
        Self {
            step: num as f64 / den as f64,
            push: quarters(s.push_seconds),
            gap: match s.roll_sync {
                Some(i) => ROLL_NOTES[i.min(ROLL_NOTES.len() - 1)],
                None => quarters(s.roll_seconds),
            },
        }
    }

    /// Step k's time (quarters): grid, swing, push.
    pub fn time(&self, k: i64, swing: f64) -> f64 {
        let grid = k as f64 * self.step;
        let swung = if k.rem_euclid(2) == 1 {
            grid + (swing.clamp(0.5, 0.75) - 0.5) * 2.0 * self.step
        } else {
            grid
        };
        swung + self.push
    }
}

/// The times of an `n`-hit roll ending at `end`, mean gap `gap`, last/first gap ratio
/// `2^curve`: hit `i` of `n`.
pub fn roll_time(end: f64, n: u32, i: u32, gap: f64, curve: f64) -> f64 {
    RollShape::new(n, gap, curve).time(end, i)
}

/// What a roll's hit times share, worked out once per lane and block: the gap ratio
/// and the first gap (see the module doc).
#[derive(Clone, Copy, Debug)]
pub struct RollShape {
    n: u32,
    gap: f64,
    /// Gap ratio per hit, r^(n−1), and the first gap g₁; `None` for equal gaps.
    geometric: Option<(f64, f64, f64)>,
}

impl RollShape {
    pub fn new(n: u32, gap: f64, curve: f64) -> Self {
        let mut geometric = None;
        if n > 2 {
            let r = (curve.clamp(-1.0, 1.0) * core::f64::consts::LN_2 / (n - 2) as f64).exp();
            if (r - 1.0).abs() >= 1e-12 {
                let span = (n - 1) as f64 * gap;
                let total = r.powi(n as i32 - 1);
                geometric = Some((r, total, span * (r - 1.0) / (total - 1.0)));
            }
        }
        Self { n, gap, geometric }
    }

    /// Hit `i`'s time, for a roll ending at `end`.
    pub fn time(&self, end: f64, i: u32) -> f64 {
        let n = self.n;
        if n < 2 || i + 1 >= n {
            return end;
        }
        if n == 2 {
            return end - (n - 1) as f64 * self.gap;
        }
        match self.geometric {
            None => end - (n - 1 - i) as f64 * self.gap,
            Some((r, total, first)) => end - first * (total - r.powi(i as i32)) / (r - 1.0),
        }
    }
}

impl Sequencer {
    /// Allocates; call it from `Plugin::new`.
    pub fn new() -> Self {
        Self {
            lanes: [LaneState::default(); LANES],
            expected: None,
            caches: core::array::from_fn(|_| Cache {
                keys: vec![i64::MIN; WINDOW].into_boxed_slice(),
                values: vec![Decision::default(); WINDOW].into_boxed_slice(),
            }),
            cached_with: [None; LANES],
            window: vec![(0, Decision::default(), 0.0, 0.0); WINDOW].into_boxed_slice(),
            later_start: vec![0.0; WINDOW].into_boxed_slice(),
            events: vec![Event::default(); MAX_EVENTS].into_boxed_slice(),
            len: 0,
        }
    }

    /// The transport stopped, or a render starts: forget the past.
    pub fn stop(&mut self) {
        self.expected = None;
        for lane in &mut self.lanes {
            *lane = LaneState::default();
        }
        self.len = 0;
    }

    /// Holds or releases a fill on `lane` from song time `at`: while held, every step
    /// whose roll starts at or after `at` plays and rolls, at `gain`.
    pub fn fill(&mut self, lane: usize, gain: Option<f32>, at: f64) {
        let state = &mut self.lanes[lane];
        match gain {
            Some(g) => state.fill = Some((g, at, f64::INFINITY)),
            None => {
                if let Some((g, from, _)) = state.fill {
                    state.fill = Some((g, from, at));
                }
            }
        }
    }

    pub fn events(&self) -> &[Event] {
        &self.events[..self.len]
    }

    /// The decision for lane step `k` (memoised).
    pub fn decide(
        &mut self,
        lane: usize,
        k: i64,
        s: &LaneSettings,
        g: &Globals,
        drawn: &[StepValue; MAX_STEPS],
    ) -> Decision {
        if self.cached_with[lane] != Some((*s, *g)) {
            self.caches[lane].keys.fill(i64::MIN);
            self.cached_with[lane] = Some((*s, *g));
        }
        let slot = k.rem_euclid(WINDOW as i64) as usize;
        let cache = &mut self.caches[lane];
        if cache.keys[slot] == k {
            return cache.values[slot];
        }
        let d = decision(lane, k, s, g, drawn);
        cache.keys[slot] = k;
        cache.values[slot] = d;
        d
    }

    /// Finds every hit of every lane that starts in this block.
    ///
    /// `position` is the song position at the block's first sample (`None` while
    /// stopped).
    #[allow(clippy::too_many_arguments)]
    pub fn advance(
        &mut self,
        position: Option<f64>,
        samples_per_quarter: f64,
        sample_rate: f64,
        frames: usize,
        lanes: &[LaneSettings; LANES],
        globals: &Globals,
        drawn: &[[StepValue; MAX_STEPS]; LANES],
    ) {
        self.len = 0;
        let (Some(p0), true) = (position, samples_per_quarter > 0.0 && frames > 0) else {
            self.expected = None;
            for lane in &mut self.lanes {
                lane.last = None;
            }
            return;
        };
        let spq = samples_per_quarter;
        let continuous = self
            .expected
            .is_some_and(|expected| ((p0 - expected) * spq).abs() <= 1.0);
        let end = p0 + frames as f64 / spq;
        self.expected = Some(end);

        for lane in 0..LANES {
            if !continuous {
                self.lanes[lane].last = None;
            }
            self.advance_lane(
                lane,
                p0,
                end,
                spq,
                sample_rate,
                frames,
                &lanes[lane],
                globals,
                &drawn[lane],
            );
        }
        // Lanes were added one after another: order the block's hits by sample (a
        // stable insertion sort keeps lane order within a sample).
        for i in 1..self.len {
            let mut j = i;
            while j > 0 && self.events[j - 1].offset > self.events[j].offset {
                self.events.swap(j - 1, j);
                j -= 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_lane(
        &mut self,
        lane: usize,
        p0: f64,
        end: f64,
        spq: f64,
        sample_rate: f64,
        frames: usize,
        s: &LaneSettings,
        g: &Globals,
        drawn: &[StepValue; MAX_STEPS],
    ) {
        let timing = Timing::new(s, spq, sample_rate);
        let repeats = s.repeats.clamp(MIN_REPEATS, MAX_REPEATS);
        let longest = (repeats - 1) as f64 * timing.gap;
        let shape = RollShape::new(repeats, timing.gap, s.curve);
        let fill = self.lanes[lane].fill;
        // Targets whose hits can fall in [p0, end), the earlier rolling steps that may
        // clip their rolls, and the later steps that might own them with a roll.
        let first = ((p0 - longest - timing.push) / timing.step).floor() as i64 - 2;
        let last_target = ((end + longest - timing.push) / timing.step).floor() as i64 + 2;
        let last = (last_target + (longest / timing.step).ceil() as i64 + 2)
            .min(first + WINDOW as i64 - 1);
        let count = (last - first + 1) as usize;

        for (i, k) in (first..=last).enumerate() {
            let mut d = self.decide(lane, k, s, g, drawn);
            let t = timing.time(k, s.swing);
            // A held fill: every step plays and rolls, if its roll starts in the span.
            if let Some((gain, from, until)) = fill {
                let start = t - longest;
                if start >= from && start < until {
                    d.plays = true;
                    d.rolls = true;
                    d.gain = gain;
                }
            }
            let start = if d.plays && d.rolls { t - longest } else { t };
            self.window[i] = (k, d, t, start);
        }

        // A later roll whose span holds a plain hit's time takes it: the earliest span
        // start among the rolls after each step, filled from the back in one pass.
        let mut earliest = f64::INFINITY;
        for i in (0..count).rev() {
            self.later_start[i] = earliest;
            let (_, d, _, start) = self.window[i];
            if d.plays && d.rolls {
                earliest = earliest.min(start);
            }
        }

        let mut last_fired = self.lanes[lane].last;
        let continuous = last_fired.is_some();
        let mut clip = f64::NEG_INFINITY;
        for i in 0..count {
            let (k, d, t, start) = self.window[i];
            if k > last_target {
                break;
            }
            if !d.plays || (!d.rolls && self.later_start[i] <= t) {
                continue;
            }
            // A roll plays only after the last rolling step before it.
            let after = clip;
            if d.rolls {
                clip = t;
            }
            // Shortcuts that change nothing, only skip the arithmetic: a step whose
            // hits all lie well before the block (more than the one sample a hit may
            // be owed), and from the first step that starts after the block on, all
            // of them: later steps start later still (a later roll reaching back
            // before a plain step would have absorbed it above).
            if (start - p0) * spq > frames as f64 + 1.0 {
                break;
            }
            if (t - p0) * spq < -2.0 {
                continue;
            }
            let n = if d.rolls { repeats } else { 1 };
            for index in 0..n {
                let time = if d.rolls { shape.time(t, index) } else { t };
                if time <= after {
                    continue;
                }
                let x = (time - p0) * spq;
                let mut offset = (x - EPSILON).ceil();
                if offset >= frames as f64 {
                    break;
                }
                if offset < 0.0 {
                    // Owed only while running on, at most a sample late, and not fired.
                    let owed =
                        continuous && x > -1.0 - EPSILON && last_fired.is_none_or(|l| time > l);
                    if !owed {
                        continue;
                    }
                    offset = 0.0;
                } else if last_fired.is_some_and(|l| time <= l) {
                    continue;
                }
                last_fired = Some(time);
                let progress = if n > 1 {
                    index as f32 / (n - 1) as f32
                } else {
                    1.0
                };
                if self.len < MAX_EVENTS {
                    self.events[self.len] = Event {
                        offset: offset as usize,
                        lane,
                        gain: d.gain,
                        pitch: s.roll_pitch * (1.0 - progress),
                        decay: if index + 1 < n { s.roll_decay } else { 1.0 },
                        key: nxs_dsp::hash::key(&[
                            g.seed as u64,
                            d.bar as u64,
                            lane as u64,
                            d.j as u64,
                            1 + index as u64,
                        ]),
                        index,
                        of: n,
                    };
                    self.len += 1;
                }
            }
        }
        self.lanes[lane].last = last_fired;
    }
}

/// What the hash decides for lane step `k`: does it play, how loud, does it roll.
pub fn decision(
    lane: usize,
    k: i64,
    s: &LaneSettings,
    g: &Globals,
    drawn: &[StepValue; MAX_STEPS],
) -> Decision {
    let (num, den) = RATES[s.rate.min(RATES.len() - 1)];
    let steps = s.steps.clamp(1, MAX_STEPS as u32);
    // The step's bar and its index in that bar, in exact integer arithmetic: step k
    // sits at k·num/den quarters, a bar is `bar` quarters long.
    let bar_quarters = g.bar.max(1);
    let bar = floor_div(k * num, den * bar_quarters);
    let j = k - ceil_div(bar * bar_quarters * den, num);
    let keyed_bar = g.lock.unwrap_or(bar);

    let index = k.rem_euclid(steps as i64) as u32;
    // Drawn steps play as drawn: Rotate and Hits only shape Euclid, so the editor's
    // step, the ring's step and the playhead are always the same index.
    let value = if s.drawn {
        drawn[index as usize]
    } else {
        euclid(index, steps, s.hits, s.rotate) as u8
    };

    let mut draw = Draw::keyed(&[g.seed as u64, keyed_bar as u64, lane as u64, j as u64, 0]);
    let flip = draw.chance(g.mutate.clamp(0.0, 1.0) * FLIP_AT_FULL_MUTATE);
    let kept = draw.chance(s.chance.clamp(0.0, 1.0));
    let rolls = draw.chance(s.roll_chance.clamp(0.0, 1.0));

    let (mut plays, mut gain, mut kind) = match value {
        0 => (false, 0.0, 0),
        2 => (true, ACCENT_GAIN, 2),
        _ => (true, HIT_GAIN, 1),
    };
    if flip {
        if plays {
            (plays, gain, kind) = (false, 0.0, 0);
        } else {
            (plays, gain, kind) = (true, GHOST_GAIN, 3);
        }
    }
    if !kept {
        (plays, gain, kind) = (false, 0.0, 0);
    }
    Decision {
        plays,
        gain,
        kind,
        rolls: plays && rolls,
        bar: keyed_bar,
        j,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48000.0;

    fn lanes(s: LaneSettings) -> [LaneSettings; LANES] {
        let silent = LaneSettings {
            hits: 0,
            chance: 0.0,
            ..LaneSettings::default()
        };
        [s, silent, silent, silent]
    }

    /// Renders `total` samples from `start` in the given block sizes: every hit as
    /// (absolute sample, event).
    fn run(
        spq: f64,
        start: f64,
        blocks: impl Iterator<Item = usize>,
        lanes: &[LaneSettings; LANES],
        g: &Globals,
    ) -> Vec<(u64, Event)> {
        let mut seq = Sequencer::new();
        let drawn = [[0; MAX_STEPS]; LANES];
        let mut out = Vec::new();
        let mut sample = 0_u64;
        for frames in blocks {
            let p0 = start + sample as f64 / spq;
            seq.advance(Some(p0), spq, RATE, frames, lanes, g, &drawn);
            for e in seq.events() {
                out.push((sample + e.offset as u64, Event { offset: 0, ..*e }));
            }
            sample += frames as u64;
        }
        out
    }

    fn random_blocks(seed: u32, total: usize) -> impl Iterator<Item = usize> {
        let mut state = seed;
        let mut left = total;
        std::iter::from_fn(move || {
            if left == 0 {
                return None;
            }
            state = state.wrapping_mul(1103515245).wrapping_add(12345);
            let n = (1 + (state >> 8) as usize % 4096).min(left);
            left -= n;
            Some(n)
        })
    }

    #[test]
    fn euclid_spreads_hits_and_rotates() {
        let row = |steps, hits, rotate| -> String {
            (0..steps)
                .map(|i| {
                    if euclid(i, steps, hits, rotate) {
                        'x'
                    } else {
                        '.'
                    }
                })
                .collect()
        };
        assert_eq!(row(16, 4, 0), "x...x...x...x...");
        assert_eq!(row(8, 3, 0), "x..x..x.");
        assert_eq!(row(8, 3, 1), ".x..x..x");
        assert_eq!(row(7, 3, 0), "x..x.x.");
        assert_eq!(row(5, 0, 0), ".....");
        assert_eq!(row(5, 9, 0), "xxxxx");
    }

    #[test]
    fn a_roll_ends_exactly_on_its_step_and_keeps_its_mean_gap() {
        for n in 2..=16 {
            for curve in [-1.0, -0.3, 0.0, 0.5, 1.0] {
                let t: Vec<f64> = (0..n).map(|i| roll_time(10.0, n, i, 0.03, curve)).collect();
                assert_eq!(t[n as usize - 1], 10.0);
                assert!(
                    (t[0] - (10.0 - (n - 1) as f64 * 0.03)).abs() < 1e-12,
                    "n {n} curve {curve}"
                );
                for w in t.windows(2) {
                    assert!(w[1] > w[0]);
                }
                if n >= 3 {
                    let ratio = (t[n as usize - 1] - t[n as usize - 2]) / (t[1] - t[0]);
                    assert!((ratio - 2f64.powf(curve)).abs() < 1e-9, "n {n}: {ratio}");
                }
            }
        }
    }

    #[test]
    fn hits_land_on_their_sample_in_any_block_size() {
        let s = LaneSettings {
            steps: 7,
            hits: 3,
            rate: 4,
            swing: 0.6,
            push_seconds: -0.007,
            roll_chance: 0.5,
            repeats: 5,
            curve: 0.7,
            ..LaneSettings::default()
        };
        let g = Globals {
            seed: 3,
            mutate: 0.4,
            ..Globals::default()
        };
        for spq in [24000.0, 48000.0 * 60.0 / 174.0] {
            let total = (spq * 16.0) as usize;
            let one = run(spq, 0.0, std::iter::repeat_n(1, total), &lanes(s), &g);
            let random = run(spq, 0.0, random_blocks(9, total), &lanes(s), &g);
            let big = run(
                spq,
                0.0,
                std::iter::repeat_n(4096, total.div_ceil(4096)),
                &lanes(s),
                &g,
            );
            assert!(one.len() > 20);
            assert_eq!(one, random);
            assert_eq!(one, big[..one.len()]);
            // Each hit sits on ceil(t·spq): recompute the step times on their own.
            let timing = Timing::new(&s, spq, RATE);
            let mut want = Vec::new();
            for k in -4..200 {
                let d = decision(0, k, &s, &g, &[0; MAX_STEPS]);
                if !d.plays {
                    continue;
                }
                let t = timing.time(k, s.swing);
                let n = if d.rolls { s.repeats } else { 1 };
                for i in 0..n {
                    let time = roll_time(t, n, i, timing.gap, s.curve);
                    if time >= 0.0 && (time * spq - EPSILON).ceil() < total as f64 {
                        want.push(((time * spq - EPSILON).ceil() as u64, time));
                    }
                }
            }
            // Every fired hit is one of the computed times (rolls that give way to a
            // later roll are the only ones missing).
            for (sample, _) in &one {
                assert!(
                    want.iter().any(|(w, _)| w == sample),
                    "{sample} not computed"
                );
            }
        }
    }

    #[test]
    fn back_to_back_rolls_run_on_as_one() {
        // Every 1/32 step plays and rolls over 16 hits of 1/64: each roll spans 7.5
        // steps, so each reaches back over the one before. Each plays only its hits
        // after that step: one steady 1/64 roll, a hit on every step.
        let s = LaneSettings {
            steps: 1,
            hits: 1,
            rate: 2,
            roll_chance: 1.0,
            repeats: 16,
            roll_sync: Some(2),
            ..LaneSettings::default()
        };
        let spq = 24000.0;
        let g = Globals::default();
        let hits = run(spq, 0.0, std::iter::repeat_n(512, 400), &lanes(s), &g);
        // 1/64 is 1500 samples; 400 blocks of 512 hold 136 of them.
        assert!(hits.len() >= 135, "{} hits", hits.len());
        for w in hits.windows(2) {
            assert_eq!(w[1].0 - w[0].0, 1500, "{:?}", (w[0].0, w[1].0));
        }
        // Every step (3000 samples) has its roll's last hit on it.
        let ends: Vec<u64> = hits
            .iter()
            .filter(|h| h.1.index + 1 == h.1.of)
            .map(|h| h.0)
            .collect();
        assert!(
            ends.iter().all(|&n| n % 3000 == 0) && ends.len() >= 67,
            "{ends:?}"
        );
    }

    #[test]
    fn a_roll_absorbs_the_plain_hits_in_its_span() {
        // Every 1/16 step plays and may roll 8× at 1/32 notes (a span of 7/8 of a
        // beat, three and a half steps).
        let s = LaneSettings {
            steps: 4,
            hits: 4,
            rate: 1,
            roll_chance: 1.0,
            repeats: 8,
            roll_sync: Some(0),
            ..LaneSettings::default()
        };
        // All rolling: one steady roll at the roll gap (3000 samples).
        let spq = 24000.0;
        let g = Globals::default();
        let all = run(spq, 0.0, std::iter::repeat_n(256, 400), &lanes(s), &g);
        for w in all.windows(2) {
            assert_eq!(w[1].0 - w[0].0, 3000);
        }
        // Some rolling: no plain hit sounds inside a roll's span.
        let some = LaneSettings {
            roll_chance: 0.3,
            ..s
        };
        let hits = run(spq, 0.0, std::iter::repeat_n(256, 2000), &lanes(some), &g);
        let rolls: Vec<u64> = hits
            .iter()
            .filter(|h| h.1.of > 1 && h.1.index == 0)
            .map(|h| h.0)
            .collect();
        assert!(rolls.len() > 5);
        for start in rolls {
            // A plain hit (of = 1) inside any roll's span [start, end) would show here.
            let end = start + 7 * 3000;
            assert!(
                !hits
                    .iter()
                    .any(|h| h.1.of == 1 && h.0 >= start && h.0 < end),
                "{start}"
            );
        }
    }

    #[test]
    fn jumping_plays_what_running_through_plays() {
        let s = LaneSettings {
            steps: 11,
            hits: 4,
            rate: 5,
            roll_chance: 0.4,
            repeats: 7,
            curve: -0.5,
            ..LaneSettings::default()
        };
        let g = Globals {
            seed: 77,
            mutate: 0.5,
            ..Globals::default()
        };
        let spq = 48000.0 * 60.0 / 160.0;
        let through = run(spq, 0.0, std::iter::repeat_n(300, 4000), &lanes(s), &g);
        let jump_to = 37.3;
        let jumped = run(spq, jump_to, std::iter::repeat_n(777, 500), &lanes(s), &g);
        let offset = (jump_to * spq).round() as u64;
        let from = offset;
        let to = offset + 300 * 1000;
        let expected: Vec<_> = through
            .iter()
            .filter(|h| h.0 >= from && h.0 < to)
            .copied()
            .collect();
        let got: Vec<_> = jumped
            .iter()
            .map(|h| (h.0 + offset, h.1))
            .filter(|h| h.0 >= from && h.0 < to)
            .collect();
        assert_eq!(got.len(), expected.len());
        for (a, b) in got.iter().zip(&expected) {
            assert!(a.0.abs_diff(b.0) <= 1, "{a:?} {b:?}");
            assert_eq!(a.1, b.1);
        }
    }

    #[test]
    fn lock_repeats_one_bar() {
        let s = LaneSettings {
            steps: 16,
            hits: 6,
            chance: 0.7,
            roll_chance: 0.3,
            ..LaneSettings::default()
        };
        let free = Globals {
            seed: 5,
            mutate: 1.0,
            ..Globals::default()
        };
        let locked = Globals {
            lock: Some(3),
            ..free
        };
        let bar = |g: &Globals, b: i64| -> Vec<(bool, bool)> {
            (0..16)
                .map(|j| {
                    let d = decision(0, b * 16 + j, &s, g, &[0; MAX_STEPS]);
                    (d.plays, d.rolls)
                })
                .collect()
        };
        assert_ne!(bar(&free, 1), bar(&free, 2));
        assert_eq!(bar(&locked, 1), bar(&locked, 2));
        assert_eq!(bar(&locked, 7), bar(&free, 3));
    }

    #[test]
    fn a_tempo_change_keeps_rolls_ending_on_their_steps() {
        let s = LaneSettings {
            steps: 4,
            hits: 4,
            rate: 1,
            roll_chance: 1.0,
            repeats: 3,
            roll_sync: Some(2),
            ..LaneSettings::default()
        };
        let mut seq = Sequencer::new();
        let drawn = [[0; MAX_STEPS]; LANES];
        let g = Globals::default();
        let mut position = 0.0;
        let mut ends = Vec::new();
        let mut sample = 0u64;
        for (spq, blocks) in [(24000.0, 20), (16000.0, 40)] {
            for _ in 0..blocks {
                seq.advance(Some(position), spq, RATE, 1000, &lanes(s), &g, &drawn);
                for e in seq.events() {
                    if e.index + 1 == e.of {
                        ends.push(sample + e.offset as u64);
                    }
                }
                position += 1000.0 / spq;
                sample += 1000;
            }
        }
        // Steps every 6000 samples until 20000 (0.8333 quarters), then every 4000
        // from the same song time on: the step at 1.0 quarter lands at
        // 20000 + (1.0 − 0.8333)·16000.
        assert_eq!(&ends[..4], &[0, 6000, 12000, 18000]);
        assert_eq!(ends[4], 22667);
    }
}
