//! Where the beat lines fall, from the host's song position.
//!
//! The host tells us the song position (in quarter notes) at the start of each block
//! and the samples per quarter. A beat line is the first sample at or after a whole
//! quarter. Two runs of the same song must put every line on the same sample, whatever
//! their block sizes, or the cat's state (and its bursts) would drift apart.
//!
//! So the clock keeps its own sample counter and an *anchor* (a sample, and the song
//! position there) and computes every line from that anchor, never by adding block
//! lengths up in floating point:
//!
//! ```text
//!   line(k) = anchor_sample + ceil((k − anchor_position) · samples_per_quarter − ε)
//! ```
//!
//! It re-anchors when the tempo changes (the song goes on; lines move to the new
//! tempo) and when the host's position stops matching ours by half a sample or more:
//! that is a jump (a loop, a seek), and the beat in progress is lost. ε (a thousandth
//! of a sample) keeps a line that falls on a whole sample from slipping to the next
//! one through rounding.

use nxs::Transport;

const EPSILON_SAMPLES: f64 = 1e-3;
/// More than this far from where we expected, in samples: a jump.
const JUMP_SAMPLES: f64 = 0.5;

/// What a block starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// The transport is stopped: no beats.
    Stopped,
    /// The song goes on from the last block.
    Continues,
    /// Play started, or the position jumped (a loop, a seek): the beat in progress
    /// (if any) is cut.
    Jumped,
}

#[derive(Clone, Debug)]
pub struct Clock {
    /// Samples since `new` or `reset`, counted while playing or not.
    now: u64,
    running: bool,
    anchor_sample: u64,
    anchor_position: f64,
    samples_per_quarter: f64,
    next_beat: i64,
    next_line: u64,
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock {
    pub fn new() -> Self {
        Self {
            now: 0,
            running: false,
            anchor_sample: 0,
            anchor_position: 0.0,
            samples_per_quarter: 1.0,
            next_beat: 0,
            next_line: u64::MAX,
        }
    }

    /// The sample counter: the index of the next sample [`tick`](Self::tick) passes.
    pub fn now(&self) -> u64 {
        self.now
    }

    /// A beat line falls on the next sample: if the block that starts here jumps, the
    /// beat in progress was still played whole.
    pub fn line_due(&self) -> bool {
        self.running && self.next_line == self.now
    }

    pub fn samples_per_quarter(&self) -> f64 {
        self.samples_per_quarter
    }

    /// Reads the block's transport. Call once per block, before its samples.
    pub fn begin_block(&mut self, transport: &Transport) -> Start {
        let Some(position) = transport.position_quarters else {
            self.running = false;
            self.next_line = u64::MAX;
            return Start::Stopped;
        };
        let spq = transport.samples_per_quarter;
        if !(spq.is_finite() && spq >= 1.0 && position.is_finite()) {
            // Nonsense from the host: treat it as stopped rather than divide by it.
            self.running = false;
            self.next_line = u64::MAX;
            return Start::Stopped;
        }
        if self.running {
            let expected = self.anchor_position
                + (self.now - self.anchor_sample) as f64 / self.samples_per_quarter;
            if ((position - expected) * spq).abs() < JUMP_SAMPLES {
                // The song goes on. The anchor still holds unless the tempo changed.
                if spq != self.samples_per_quarter {
                    self.anchor(position, spq, true);
                }
                return Start::Continues;
            }
        }
        self.running = true;
        self.anchor(position, spq, false);
        Start::Jumped
    }

    /// The beat whose line is this sample, if any. Call once per sample.
    #[inline]
    pub fn tick(&mut self) -> Option<i64> {
        let line = (self.now == self.next_line).then_some(self.next_beat);
        if line.is_some() {
            self.next_beat += 1;
            self.next_line = self.line(self.next_beat);
        }
        self.now += 1;
        line
    }

    /// The sample of the next beat line (after [`tick`](Self::tick) returned a beat:
    /// where that beat ends, at the current tempo).
    pub fn next_line(&self) -> u64 {
        self.next_line
    }

    /// Advances the counter without looking at beats (the transport is stopped).
    pub fn skip(&mut self, frames: usize) {
        self.now += frames as u64;
    }

    fn line(&self, beat: i64) -> u64 {
        let offset = ((beat as f64 - self.anchor_position) * self.samples_per_quarter
            - EPSILON_SAMPLES)
            .ceil();
        self.anchor_sample + offset.max(0.0) as u64
    }

    fn anchor(&mut self, position: f64, spq: f64, continuing: bool) {
        self.anchor_sample = self.now;
        self.anchor_position = position;
        self.samples_per_quarter = spq;
        if continuing && self.next_line != u64::MAX {
            // A tempo change: the next beat is the same one, at the new tempo.
            self.next_line = self.line(self.next_beat).max(self.now);
            return;
        }
        let mut beat = position.floor() as i64;
        let offset = ((beat as f64 - position) * spq - EPSILON_SAMPLES).ceil();
        if offset < 0.0 {
            beat += 1;
        }
        self.next_beat = beat;
        self.next_line = self.line(beat);
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(position: f64, spq: f64) -> Transport {
        Transport {
            tempo_bpm: 60.0 * 48000.0 / spq,
            samples_per_quarter: spq,
            position_quarters: Some(position),
        }
    }

    /// Runs `total` samples from `start` in blocks from `sizes` (cycled), as a host
    /// adding block lengths in floating point would report positions.
    fn lines(start: f64, spq: f64, total: usize, sizes: &[usize]) -> Vec<(u64, i64)> {
        let mut clock = Clock::new();
        let mut position = start;
        let mut out = vec![];
        let mut done = 0;
        let mut i = 0;
        while done < total {
            let n = sizes[i % sizes.len()].min(total - done);
            i += 1;
            clock.begin_block(&transport(position, spq));
            for _ in 0..n {
                let at = clock.now();
                if let Some(k) = clock.tick() {
                    out.push((at, k));
                }
            }
            position += n as f64 / spq;
            done += n;
        }
        out
    }

    #[test]
    fn lines_fall_on_the_same_samples_whatever_the_block_sizes() {
        for spq in [24000.0, 20571.428571428572, 22050.0, 11025.5] {
            let a = lines(0.0, spq, 2_000_000, &[128]);
            let b = lines(0.0, spq, 2_000_000, &[1, 4096, 77, 333, 2048, 5]);
            assert_eq!(a, b, "spq {spq}");
            assert_eq!(a[0], (0, 0));
            assert!(a.len() > 40);
        }
    }

    #[test]
    fn a_start_mid_beat_waits_for_the_next_line() {
        let a = lines(2.5, 24000.0, 50_000, &[128]);
        assert_eq!(a[0], (12000, 3));
        assert_eq!(a[1], (36000, 4));
    }

    #[test]
    fn a_jump_is_reported_and_continuing_blocks_are_not() {
        let mut clock = Clock::new();
        assert_eq!(clock.begin_block(&transport(0.0, 24000.0)), Start::Jumped);
        clock.skip(0);
        for _ in 0..128 {
            clock.tick();
        }
        assert_eq!(
            clock.begin_block(&transport(128.0 / 24000.0, 24000.0)),
            Start::Continues
        );
        for _ in 0..128 {
            clock.tick();
        }
        assert_eq!(clock.begin_block(&transport(0.0, 24000.0)), Start::Jumped);
        assert_eq!(
            clock.begin_block(&Transport {
                position_quarters: None,
                ..transport(0.0, 24000.0)
            }),
            Start::Stopped
        );
    }

    #[test]
    fn a_tempo_change_moves_the_next_line_without_a_jump() {
        let mut clock = Clock::new();
        clock.begin_block(&transport(0.0, 24000.0));
        let mut seen = vec![];
        for _ in 0..12000 {
            let at = clock.now();
            if let Some(k) = clock.tick() {
                seen.push((at, k));
            }
        }
        // Half a beat played; now twice as fast: the next line is 6000 samples away.
        assert_eq!(
            clock.begin_block(&transport(0.5, 12000.0)),
            Start::Continues
        );
        for _ in 0..12000 {
            let at = clock.now();
            if let Some(k) = clock.tick() {
                seen.push((at, k));
            }
        }
        assert_eq!(seen, vec![(0, 0), (18000, 1)]);
    }
}
