//! A bucket-brigade stereo chorus in the manner of the Roland Juno-60.
//!
//! The Juno's chorus is two bucket-brigade delay lines (BBDs), one per channel, both
//! swept by one triangle LFO, with the right line's sweep inverted. Each output is the
//! dry signal plus its own line's delayed copy. While the left delay grows the right one
//! shrinks, so the two pitch shifts move in opposite directions, and that reads as width:
//!
//! ```text
//!         ┌─► lowpass ─► BBD (delay = centre + depth·LFO) ─► lowpass ─┐
//!  left ──┤                                                           (+)─► left
//!         └───────────────────────────────────────────────────────────┘
//!         ┌─► lowpass ─► BBD (delay = centre − depth·LFO) ─► lowpass ─┐
//!  right ─┤                                                           (+)─► right
//!         └───────────────────────────────────────────────────────────┘
//! ```
//!
//! The rates and delay ranges are measurements of a Juno-60 by Andy Harman
//! (github.com/pendragon-andyh/Juno60, Chorus/README.md), taken from recordings: they
//! are not Roland's figures. Roland's service notes reportedly give 0.5, 0.83 and
//! (a likely misprint of) 10 Hz. Mode I+II sweeps both lines together, so it is mono.
//!
//! | Mode | LFO     | Delay range    | Stereo            |
//! |------|---------|----------------|-------------------|
//! | I    | 0.513 Hz | 1.66–5.35 ms  | right inverted    |
//! | II   | 0.863 Hz | 1.66–5.35 ms  | right inverted    |
//! | I+II | 9.75 Hz  | 3.3–3.7 ms    | mono (same sweep) |
//!
//! The lowpasses stand in for the BBD's anti-alias and reconstruction filters. Their
//! corner (9 kHz) is our choice: below the Nyquist frequency of a 256-stage BBD at the
//! longest delay, whose clock is 256/(2·5.35 ms) = 23.9 kHz. Wet sits 4.4 dB under
//! dry (also our choice; see [`WET_RATIO`]).

use nxs_dsp::Smoothed;
use nxs_dsp::delay::DelayLine;
use nxs_dsp::svf::{Svf, SvfCoefficients};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    One,
    Two,
    Both,
}

impl Mode {
    pub fn from_param(value: f32) -> Self {
        match value.round() as i32 {
            1 => Mode::One,
            2 => Mode::Two,
            3 => Mode::Both,
            _ => Mode::Off,
        }
    }

    /// (LFO Hz, shortest delay ms, longest delay ms, right sweep inverted).
    fn settings(self) -> (f32, f32, f32, bool) {
        match self {
            Mode::One | Mode::Off => (0.513, 1.66, 5.35, true),
            Mode::Two => (0.863, 1.66, 5.35, true),
            Mode::Both => (9.75, 3.3, 3.7, false),
        }
    }
}

/// Wet level re dry: 0.6 (−4.4 dB). No measured Juno figure was found, so this is
/// ours: at an equal mix, the two mirrored delays cancel each other in a mono sum often
/// enough to cost 3.6 dB (measured, tests/budgets.rs); at 0.6 the worst case is
/// about 2 dB.
pub const WET_RATIO: f32 = 0.6;
/// Dry and wet gains for that ratio, at equal power: 1/√(1 + r²) and r/√(1 + r²).
const DRY_GAIN: f32 = 0.857_492_9;
const WET_GAIN: f32 = 0.514_495_8;

/// Longest delay any mode uses, plus room for the interpolation.
const MAX_DELAY_MS: f32 = 6.0;
const FILTER_HZ: f32 = 9000.0;
/// Switching modes glides the delay range over this time rather than jumping (a jump
/// would click); the LFO keeps its phase.
const GLIDE_SECONDS: f32 = 0.05;

pub struct Chorus {
    sample_rate: f32,
    lines: [DelayLine; 2],
    pre: [Svf; 2],
    post: [Svf; 2],
    filter: SvfCoefficients,
    phase: f32,
    rate: f32,
    centre: Smoothed,
    depth: Smoothed,
    /// 1 for an inverted right sweep, 0 for the same sweep (I+II); glides between.
    spread: Smoothed,
    wet: Smoothed,
}

impl Chorus {
    pub fn new(sample_rate: f32, mode: Mode) -> Self {
        let samples = (MAX_DELAY_MS * 1e-3 * sample_rate).ceil() as usize + 4;
        let (rate, short, long, inverted) = mode.settings();
        let ms = sample_rate * 1e-3;
        Self {
            sample_rate,
            lines: [DelayLine::new(samples), DelayLine::new(samples)],
            pre: [Svf::default(); 2],
            post: [Svf::default(); 2],
            filter: SvfCoefficients::resonance(
                FILTER_HZ,
                FILTER_HZ * core::f32::consts::SQRT_2,
                sample_rate,
            ),
            phase: 0.0,
            rate,
            centre: Smoothed::new(0.5 * (short + long) * ms, GLIDE_SECONDS, sample_rate),
            depth: Smoothed::new(0.5 * (long - short) * ms, GLIDE_SECONDS, sample_rate),
            spread: Smoothed::new(if inverted { 1.0 } else { 0.0 }, GLIDE_SECONDS, sample_rate),
            wet: Smoothed::new(if mode == Mode::Off { 0.0 } else { 1.0 }, 0.02, sample_rate),
        }
    }

    pub fn set_mode(&mut self, mode: Mode) {
        let (rate, short, long, inverted) = mode.settings();
        let ms = self.sample_rate * 1e-3;
        self.rate = rate;
        self.centre.set_target(0.5 * (short + long) * ms);
        self.depth.set_target(0.5 * (long - short) * ms);
        self.spread.set_target(if inverted { 1.0 } else { 0.0 });
        self.wet
            .set_target(if mode == Mode::Off { 0.0 } else { 1.0 });
    }

    /// True while the chorus contributes nothing (Off and fully faded out).
    pub fn is_bypassed(&self) -> bool {
        self.wet.value() == 0.0
    }

    /// One stereo sample.
    #[inline]
    pub fn tick(&mut self, left: f32, right: f32) -> (f32, f32) {
        // A triangle LFO, −1..1.
        self.phase += self.rate / self.sample_rate;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let triangle = 1.0 - 4.0 * (self.phase - 0.5).abs();

        let (centre, depth, spread, wet) = (
            self.centre.tick(),
            self.depth.tick(),
            self.spread.tick(),
            self.wet.tick(),
        );
        let delays = [
            centre + depth * triangle,
            centre + depth * triangle * (1.0 - 2.0 * spread),
        ];
        let mut out = [left, right];
        for (ch, x) in out.iter_mut().enumerate() {
            let filtered = self.pre[ch].resonate(*x, self.filter);
            self.lines[ch].push(filtered);
            let delayed = self.post[ch].resonate(self.lines[ch].read(delays[ch]), self.filter);
            // Off: dry only. On: dry and wet in the ratio 1 : WET_RATIO, at equal power.
            *x = *x * (1.0 - (1.0 - DRY_GAIN) * wet) + delayed * WET_GAIN * wet;
        }
        (out[0], out[1])
    }

    pub fn reset(&mut self) {
        for ch in 0..2 {
            self.lines[ch].reset();
            self.pre[ch].reset();
            self.post[ch].reset();
        }
        // As a fresh chorus starts: the sweep at its start, the mode's delays reached.
        self.phase = 0.0;
        self.centre.settle();
        self.depth.settle();
        self.spread.settle();
        self.wet.settle();
    }

    /// Flushes tiny filter states to zero (no denormals in silence).
    pub fn flush(&mut self) {
        for ch in 0..2 {
            self.pre[ch].flush();
            self.post[ch].flush();
        }
    }
}
