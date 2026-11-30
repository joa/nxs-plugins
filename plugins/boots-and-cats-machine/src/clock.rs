//! The sequencer's clock: which steps start in this block, and on which sample.
//!
//! The host tells us one thing per block: the song position (in quarter notes) at the
//! block's first sample, and how many samples a quarter note lasts. Everything else is
//! computed from those two numbers, never counted along on our own, so the steps can't
//! drift from the song, and a loop or a jump is followed at the next block.
//!
//! ```text
//!  position  p0                         p0 + frames/spq
//!  block     |s0 s1 s2 s3 s4 s5 s6 s7 s8 s9|
//!  steps            ▲ t                      a step at song time t fires on the
//!                   n = ceil((t − p0)·spq)    first sample at or after t
//! ```
//!
//! **The rounding rule.** A step at song time `t` (quarters) fires on sample
//! `n = ceil((t − p0)·spq)` of the block whose range of `n` is `0..frames`. With a
//! steady transport that is the first sample of the song at or after `t`:
//! `ceil(t·spq)` counted from the song's start. Tests compute that number on their own
//! and compare.
//!
//! **Continuity.** Two blocks that follow each other may disagree by a hair about which
//! of them owns a step that falls right on their boundary. While the position runs on
//! without a jump, the clock remembers the last step it fired and fires every later
//! one that has come due, so a step is never fired twice or skipped. When the position
//! jumps (a loop, a seek, play pressed again), it forgets, and the steps in the new
//! block fire as computed. The host only reports the position at block start, so a
//! jump is seen at the start of a block, never inside one.
//!
//! **Swing** delays every second sixteenth. Swing is the share of an eighth note that
//! the first sixteenth of a pair gets: 50 % is straight, 66.7 % a triplet feel, 75 %
//! a dotted sixteenth plus a thirty-second.

/// Song time of one sixteenth note, in quarter notes.
pub const SIXTEENTH: f64 = 0.25;
/// Most steps one block can start. A 4096-sample block holds 64 sixteenths only above
/// 2800 BPM at 48 kHz; anything beyond is dropped rather than overflow.
pub const MAX_HITS: usize = 64;
/// Steps further than this many sixteenths behind the block are never fired late.
const CATCH_UP: i64 = 4;
/// A tolerance for rounding in `ceil`, in samples.
const EPSILON: f64 = 1e-6;

/// A step that starts in this block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    /// Sample in the block, 0..frames.
    pub offset: usize,
    /// Step in the pattern, 0..length.
    pub step: usize,
}

/// The hits of one block, in order.
pub struct Hits {
    hits: [Hit; MAX_HITS],
    len: usize,
}

impl Default for Hits {
    fn default() -> Self {
        Self {
            hits: [Hit::default(); MAX_HITS],
            len: 0,
        }
    }
}

impl Hits {
    pub fn as_slice(&self) -> &[Hit] {
        &self.hits[..self.len]
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    fn push(&mut self, hit: Hit) -> bool {
        if self.len == MAX_HITS {
            return false;
        }
        self.hits[self.len] = hit;
        self.len += 1;
        true
    }
}

/// Song time of the `index`-th sixteenth from the song's start, with swing.
pub fn step_time(index: i64, swing: f64) -> f64 {
    let straight = index as f64 * SIXTEENTH;
    if index.rem_euclid(2) == 1 {
        // The pair starts at (index − 1)/4; its first sixteenth lasts swing·(1/2).
        straight + (swing - 0.5) * 2.0 * SIXTEENTH
    } else {
        straight
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// Where the next block should start if nothing jumps (quarters).
    expected: Option<f64>,
    /// The last sixteenth fired (counted from the song's start), while continuous.
    last: Option<i64>,
    /// The pattern step that last started, for the UI's playhead.
    playhead: Option<usize>,
}

impl Clock {
    /// The transport stopped: forget everything.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// The pattern step that started last, or `None` while stopped.
    pub fn playhead(&self) -> Option<usize> {
        self.playhead
    }

    /// Finds the steps that start in this block.
    ///
    /// `position` is the song position at the block's first sample (`None` while
    /// stopped), `samples_per_quarter` the host's, `length` the pattern length in
    /// steps (1..=16) and `swing` the swing share (0.5..=0.75).
    pub fn advance(
        &mut self,
        position: Option<f64>,
        samples_per_quarter: f64,
        frames: usize,
        length: usize,
        swing: f64,
        hits: &mut Hits,
    ) {
        hits.clear();
        let (Some(p0), true) = (position, samples_per_quarter > 0.0 && frames > 0) else {
            self.stop();
            return;
        };
        let spq = samples_per_quarter;
        let length = length.clamp(1, 16) as i64;
        let swing = swing.clamp(0.5, 0.75);

        let continuous = self
            .expected
            .is_some_and(|expected| ((p0 - expected) * spq).abs() <= 1.0);
        if !continuous {
            self.last = None;
        }
        let end = p0 + frames as f64 / spq;
        self.expected = Some(end);

        // The earliest sixteenth that could fire: one sample before the block (its
        // ceil lands on sample 0), or the one after the last fired.
        let earliest = ((p0 - 1.0 / spq) / SIXTEENTH).floor() as i64 - 1;
        let first = match self.last {
            Some(last) => (last + 1).max(earliest - CATCH_UP),
            None => earliest,
        };
        let latest = (end / SIXTEENTH).ceil() as i64 + 1;

        for index in first..=latest {
            let t = step_time(index, swing);
            let mut n = ((t - p0) * spq - EPSILON).ceil();
            if n >= frames as f64 {
                // Step times only grow with the index (swing ≤ 75 %), so none later fires.
                break;
            }
            if n < 0.0 {
                // Already past: fire it now only if it is one we owe (continuous).
                if self.last.is_none() {
                    continue;
                }
                n = 0.0;
            }
            let step = index.rem_euclid(length) as usize;
            if !hits.push(Hit {
                offset: n as usize,
                step,
            }) {
                break;
            }
            self.last = Some(index);
            self.playhead = Some(step);
        }
        // Playing but no step fired yet in this run: the playhead shows where we are.
        if self.last.is_none() {
            let index = (p0 / SIXTEENTH).floor() as i64;
            self.playhead = Some(index.rem_euclid(length) as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A steady transport rendered in random block sizes; returns every hit as an
    /// absolute sample.
    fn run(
        spq: f64,
        start: f64,
        blocks: impl Iterator<Item = usize>,
        swing: f64,
    ) -> Vec<(u64, usize)> {
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        let mut out = Vec::new();
        let mut sample = 0_u64;
        for frames in blocks {
            let p0 = start + sample as f64 / spq;
            clock.advance(Some(p0), spq, frames, 16, swing, &mut hits);
            for h in hits.as_slice() {
                out.push((sample + h.offset as u64, h.step));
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

    /// The expected sample of sixteenth `k` from the song's start: ceil(t·spq).
    fn expected(k: i64, spq: f64, swing: f64) -> u64 {
        (step_time(k, swing) * spq - EPSILON).ceil() as u64
    }

    #[test]
    fn every_step_lands_on_its_sample_in_any_block_size() {
        // 120, 133.7 and 174 BPM at 48 kHz: whole, fractional and awkward quarters.
        for (seed, spq) in [
            (1, 24000.0),
            (2, 48000.0 * 60.0 / 133.7),
            (3, 48000.0 * 60.0 / 174.0),
        ] {
            for swing in [0.5, 0.58, 2.0 / 3.0, 0.75] {
                let total = (spq * 16.0) as usize; // four bars
                let hits = run(spq, 0.0, random_blocks(seed, total), swing);
                let want: Vec<(u64, usize)> = (0..64)
                    .map(|k| (expected(k, spq, swing), (k % 16) as usize))
                    .filter(|&(s, _)| s < total as u64)
                    .collect();
                assert_eq!(hits, want, "spq {spq}, swing {swing}");
            }
        }
    }

    #[test]
    fn single_sample_blocks_match_big_blocks() {
        let spq = 48000.0 * 60.0 / 127.0;
        let total = (spq * 4.0) as usize;
        let one = run(spq, 0.0, std::iter::repeat_n(1, total), 0.6);
        let big = run(spq, 0.0, std::iter::repeat_n(4096, total / 4096 + 1), 0.6);
        assert_eq!(one.len(), 16);
        assert_eq!(one, big[..16]);
    }

    #[test]
    fn a_loop_jump_refires_the_loop_start() {
        // Loop the first beat: the step at 0 must fire again after each jump.
        let spq = 24000.0;
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        let mut fired = Vec::new();
        let mut position = 0.0;
        for _ in 0..24 {
            clock.advance(Some(position), spq, 3000, 16, 0.5, &mut hits);
            fired.extend(hits.as_slice().iter().map(|h| h.step));
            position += 3000.0 / spq;
            if position >= 1.0 - 1e-9 {
                position -= 1.0;
            }
        }
        // 24 blocks of 1/8 quarter = 3 loops of one beat (4 steps each).
        assert_eq!(fired, [0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3]);
    }

    #[test]
    fn a_step_on_a_block_boundary_fires_once() {
        // spq = 24000: sixteenths every 6000 samples; blocks of 6000 put every step
        // exactly on a block's first sample, where both neighbours might claim it.
        let hits = run(24000.0, 0.0, std::iter::repeat_n(6000, 32), 0.5);
        let samples: Vec<u64> = hits.iter().map(|h| h.0).collect();
        assert_eq!(samples, (0..32).map(|k| k * 6000).collect::<Vec<_>>());
    }

    #[test]
    fn starting_between_steps_waits_for_the_next() {
        let hits = run(24000.0, 0.1, std::iter::repeat_n(512, 40), 0.5);
        // First step at 0.25 quarters: (0.25 − 0.1)·24000 = 3600 samples in.
        assert_eq!(hits[0], (3600, 1));
    }

    #[test]
    fn stopped_fires_nothing() {
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        clock.advance(None, 24000.0, 4096, 16, 0.5, &mut hits);
        assert!(hits.as_slice().is_empty());
        assert_eq!(clock.playhead(), None);
    }

    #[test]
    fn pattern_length_wraps_the_steps() {
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        clock.advance(Some(0.0), 24000.0, 24000 * 4, 6, 0.5, &mut hits);
        let steps: Vec<usize> = hits.as_slice().iter().map(|h| h.step).collect();
        assert_eq!(steps, [0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5, 0, 1, 2, 3]);
    }

    #[test]
    fn a_tempo_change_keeps_counting_from_the_song_position() {
        // One beat at 120 BPM, then the rest at 90 BPM: the position keeps running on.
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        let mut fired = Vec::new();
        let mut position = 0.0;
        let mut sample = 0_u64;
        for (spq, blocks) in [(24000.0, 6), (32000.0, 12)] {
            for _ in 0..blocks {
                clock.advance(Some(position), spq, 4000, 16, 0.5, &mut hits);
                fired.extend(hits.as_slice().iter().map(|h| sample + h.offset as u64));
                position += 4000.0 / spq;
                sample += 4000;
            }
        }
        // Steps 0..3 at 6000-sample spacing, then 8000-sample spacing from 24000.
        assert_eq!(
            fired,
            [
                0, 6000, 12000, 18000, 24000, 32000, 40000, 48000, 56000, 64000
            ]
        );
    }

    #[test]
    fn reducing_swing_fires_a_step_that_moved_into_the_past() {
        // Between step 0 and a swung step 1 (due at 0.375), swing is turned straight
        // (step 1 now due at 0.25, already past): it fires at once rather than never.
        let spq = 24000.0;
        let mut clock = Clock::default();
        let mut hits = Hits::default();
        clock.advance(Some(0.0), spq, 7200, 16, 0.75, &mut hits); // to 0.3 quarters
        assert_eq!(hits.as_slice().len(), 1);
        clock.advance(Some(0.3), spq, 100, 16, 0.5, &mut hits);
        assert_eq!(hits.as_slice(), [Hit { offset: 0, step: 1 }]);
    }
}
