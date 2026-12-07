//! Clicks: short broadband bursts when something switches.
//!
//! A click is a fast step in the waveform, and a fast step has energy at every
//! frequency. Voice has little energy at the top of the spectrum, so a click stands out
//! most there. We high-pass the signal, cut it into 1 ms frames, and compare the loudest
//! frame inside each switch with the steady sound around it:
//!
//! ```text
//!  HF energy │      ▲ click excess (dB)
//!            │      █
//!            │▂▂▂▂▂▂█▂▂▂▃▃▃▃▃▃▃▃     baseline = loudest steady stretch (99th percentile)
//!            └────────────────── time
//!                 switch
//! ```
//!
//! A legitimate change of vowel can raise the high band too (/i/ is brighter than /u/),
//! which is why the baseline is the *loudest* of the steady stretches.

use crate::power_db;
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug)]
pub struct Clicks {
    /// Loudest 1 ms frame inside any switch window over the baseline, dB.
    pub excess_db: f64,
    /// Where it happened, seconds.
    pub at: f64,
}

/// High-pass corner of the click detector, Hz.
pub const CORNER_HZ: f64 = 8000.0;

/// `switches` and `steady` are (start, end) windows in seconds.
pub fn clicks(
    samples: &[f32],
    sample_rate: f64,
    switches: &[(f64, f64)],
    steady: &[(f64, f64)],
) -> Clicks {
    let frames = high_band_frames(samples, sample_rate);
    let baseline = steady
        .iter()
        .map(|&w| steady_level(&frames, w))
        .fold(0.0, f64::max);
    click_excess(&frames, switches, baseline)
}

/// High-band energy in 1 ms frames: frame `i` covers `i` ms to `i + 1` ms.
pub fn high_band_frames(samples: &[f32], sample_rate: f64) -> Vec<f64> {
    let high = high_pass(samples, sample_rate, CORNER_HZ);
    let frame = (sample_rate / 1000.0) as usize;
    high.chunks(frame)
        .map(|c| c.iter().map(|s| s * s).sum::<f64>() / c.len() as f64)
        .collect()
}

/// The high-band level a steady sound reaches: the 99th percentile of its 1 ms
/// frames. Not the median: every glottal closure is a brief bright burst, so even a
/// perfectly steady voice swings by several dB from frame to frame, and only a click
/// should rise above what the steady sound itself already reaches.
pub fn steady_level(frames: &[f64], window: (f64, f64)) -> f64 {
    let mut e = frames[frame_range(frames, window)].to_vec();
    e.sort_by(f64::total_cmp);
    e.get(e.len() * 99 / 100).copied().unwrap_or(0.0)
}

/// The loudest frame inside any of the `switches` windows, relative to `baseline`.
pub fn click_excess(frames: &[f64], switches: &[(f64, f64)], baseline: f64) -> Clicks {
    let (mut worst, mut at) = (0.0, 0.0);
    for &w in switches {
        for i in frame_range(frames, w) {
            if frames[i] > worst {
                worst = frames[i];
                at = i as f64 / 1000.0;
            }
        }
    }
    Clicks {
        excess_db: power_db(worst / baseline.max(1e-20)),
        at,
    }
}

/// Clicks as transients: the largest ratio, inside the `switches` windows, of a frame
/// to the loudest frame 3 to 15 ms either side of it, in dB.
///
/// Glottal pulses repeat every period (under 8 ms for any sung pitch), so a steady
/// voice always has a neighbour as loud as itself (≈ 0 dB), and a formant sweep
/// changes over tens of milliseconds, so its neighbours keep up with it. Only a
/// one-off burst stands above its own surroundings.
pub fn transient_excess(frames: &[f64], switches: &[(f64, f64)]) -> Clicks {
    transient_excess_above(frames, switches, f64::NEG_INFINITY)
}

/// [`transient_excess`] with an audibility floor: a frame is compared with its
/// neighbours or with `floor_dbfs`, whichever is louder.
///
/// Behind a closed filter the steady high band of a synth can sit at −110 dBFS, so
/// against its neighbours alone even an inaudible onset reads as a huge excess. The
/// floor is in dBFS of high-band power (a full-scale sine's power, 0.5, is 0 dBFS).
pub fn transient_excess_above(frames: &[f64], switches: &[(f64, f64)], floor_dbfs: f64) -> Clicks {
    let floor = 0.5 * 10f64.powf(floor_dbfs / 10.0);
    let (mut worst, mut at) = (0.0_f64, 0.0);
    for &w in switches {
        for i in frame_range(frames, w) {
            let near = |r: core::ops::Range<usize>| {
                r.filter_map(|j| frames.get(j).copied()).fold(0.0, f64::max)
            };
            let reference =
                near(i.saturating_sub(15)..i.saturating_sub(2)).max(near(i + 3..i + 16));
            let ratio = frames[i] / reference.max(floor).max(1e-20);
            if ratio > worst {
                worst = ratio;
                at = i as f64 / 1000.0;
            }
        }
    }
    Clicks {
        excess_db: power_db(worst),
        at,
    }
}

fn frame_range(frames: &[f64], (a, b): (f64, f64)) -> std::ops::Range<usize> {
    let last = ((b * 1000.0) as usize).min(frames.len());
    ((a * 1000.0) as usize).min(last)..last
}

/// Fourth-order Butterworth high-pass (two biquads, Q 0.541 and 1.307).
/// Causal, so nothing reaches the output before it reaches the input (a brick-wall
/// FFT filter would ring ahead of an impulse).
pub fn high_pass(x: &[f32], sample_rate: f64, corner: f64) -> Vec<f64> {
    let mut y: Vec<f64> = x.iter().map(|&s| s as f64).collect();
    for q in [0.541_196_1, 1.306_563] {
        let w = 2.0 * PI * corner / sample_rate;
        let alpha = w.sin() / (2.0 * q);
        let cos = w.cos();
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = (
            (1.0 + cos) / 2.0 / a0,
            -(1.0 + cos) / a0,
            (1.0 + cos) / 2.0 / a0,
        );
        let (a1, a2) = (-2.0 * cos / a0, (1.0 - alpha) / a0);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for s in y.iter_mut() {
            let out = b0 * *s + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = *s;
            y2 = y1;
            y1 = out;
            *s = out;
        }
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(hz: f64, seconds: f64) -> Vec<f32> {
        (0..(seconds * 48000.0) as usize)
            .map(|i| (0.5 * (2.0 * PI * hz * i as f64 / 48000.0).sin()) as f32)
            .collect()
    }

    /// Synth cases. Through a dark filter (a saw low-passed at 800 Hz, like a pad with
    /// the cutoff down) a 0.05 jump reads about 17 dB (far over a 3 dB click budget) and the untouched saw reads near 0 dB.
    ///
    /// The blind spot: an open saw is itself a train of steps, one per period, so a
    /// step smaller than its own reset hides in it. A 0.2 jump in this bright saw
    /// (peak-to-peak about 0.6) reads under 3 dB. Click tests on a synth must
    /// therefore run with the filter closed, where a click has nothing to hide behind.
    #[test]
    fn a_planted_discontinuity_is_caught_in_a_dark_saw_but_hides_in_a_bright_one() {
        let bright = crate::synth::sawtooth(220.0, 48000.0, 1.0, true);
        let dark = low_pass(&low_pass(&bright, 800.0), 800.0);
        let window = [(0.49, 0.53)];
        let excess = |x: &[f32], step: f32| {
            let jumped: Vec<f32> = x
                .iter()
                .enumerate()
                .map(|(i, &s)| if i >= 24000 { s + step } else { s })
                .collect();
            transient_excess(&high_band_frames(&jumped, 48000.0), &window).excess_db
        };
        assert!(
            excess(&dark, 0.05) > 10.0,
            "dark, jump: {}",
            excess(&dark, 0.05)
        );
        assert!(
            excess(&dark, 0.0) < 1.0,
            "dark, clean: {}",
            excess(&dark, 0.0)
        );
        assert!(
            excess(&bright, 0.2) < 3.0,
            "bright, jump: {}",
            excess(&bright, 0.2)
        );
    }

    /// The floor: a jump of 1e-5 in silence-quiet audio is far below −90 dBFS in the
    /// high band, so above the floor it reads 0 dB; a jump of 0.05 still clicks.
    #[test]
    fn the_floor_hides_inaudible_bursts_only() {
        let quiet = vec![0.0_f32; 48000];
        let jump = |step: f32| -> Vec<f32> {
            quiet
                .iter()
                .enumerate()
                .map(|(i, _)| if i >= 24000 { step } else { 0.0 })
                .collect()
        };
        let window = [(0.49, 0.53)];
        let at = |step: f32| {
            transient_excess_above(&high_band_frames(&jump(step), 48000.0), &window, -90.0)
                .excess_db
        };
        assert!(at(1e-5) <= 0.0, "tiny: {}", at(1e-5));
        assert!(at(0.05) > 20.0, "audible: {}", at(0.05));
    }

    /// One-pole low-pass, for the test above.
    fn low_pass(x: &[f32], hz: f64) -> Vec<f32> {
        let a = (-2.0 * PI * hz / 48000.0).exp() as f32;
        let mut y = 0.0;
        x.iter()
            .map(|&s| {
                y = s + a * (y - s);
                y
            })
            .collect()
    }

    #[test]
    fn a_step_clicks_and_a_smooth_change_does_not() {
        // A sine whose amplitude jumps at 0.5 s, and one that ramps over 20 ms.
        let mut stepped = sine(220.0, 1.0);
        let mut ramped = stepped.clone();
        for i in 24000..48000 {
            stepped[i] *= 0.3;
            let t = ((i - 24000) as f32 / 960.0).min(1.0);
            ramped[i] *= 1.0 - 0.7 * t;
        }
        // A little broadband floor, as any real signal has.
        let mut seed = 3_u32;
        for s in stepped.iter_mut().chain(ramped.iter_mut()) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *s += ((seed >> 8) as f32 / (1 << 24) as f32 - 0.5) * 1e-4;
        }
        let windows = ([(0.49, 0.53)], [(0.1, 0.4), (0.6, 0.9)]);
        let hard = clicks(&stepped, 48000.0, &windows.0, &windows.1);
        let soft = clicks(&ramped, 48000.0, &windows.0, &windows.1);
        assert!(hard.excess_db > 20.0, "{hard:?}");
        assert!(soft.excess_db < 6.0, "{soft:?}");
        let hard = transient_excess(&high_band_frames(&stepped, 48000.0), &windows.0);
        let soft = transient_excess(&high_band_frames(&ramped, 48000.0), &windows.0);
        assert!(hard.excess_db > 20.0, "{hard:?}");
        assert!(soft.excess_db < 3.0, "{soft:?}");
    }
}
