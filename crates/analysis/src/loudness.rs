//! Loudness, loudness range and true peak of a rendered stereo signal.
//!
//! These wrap the plugin-side meters in `nxs_dsp::loudness` and `nxs_dsp::true_peak`
//! (one implementation, so validating these validates the plugins' meters), and add
//! what only makes sense offline: the maximum momentary and short-term values and the
//! loudness range (EBU Tech 3342).
//!
//! The tests run these cases of EBU Tech 3341 V4 (Nov 2023) and Tech 3342 V4, all at
//! 48 kHz and with the tolerances from the documents: 3341 cases 1–5, 9–13 and
//! 15–23, and 3342 cases 1–4. Not run: 3341 case 6 (5.0-channel); case 14, a live
//! meter's 20 successive maximum-momentary readings, which needs readings finer
//! than this meter's 100 ms step (case 13, its file-based twin, is run); and 3341
//! cases 7–8 and 3342 cases 5–6, recorded programme the EBU distributes as files.

use nxs_dsp::loudness::{ABSOLUTE_GATE, LoudnessMeter, power_to_lufs};
use nxs_dsp::true_peak::TruePeak;

/// What a file-based loudness meter reports.
#[derive(Clone, Debug)]
pub struct LoudnessReport {
    /// Gated programme loudness, LUFS.
    pub integrated: f64,
    pub max_momentary: f64,
    pub max_short_term: f64,
    /// Loudness range, LU (Tech 3342).
    pub range: f64,
    /// Maximum true peak over both channels, dBTP (4× upsampled).
    pub true_peak: f64,
    /// Maximum sample peak over both channels, dBFS.
    pub sample_peak: f64,
    /// Short-term loudness every 100 ms, LUFS.
    pub short_term: Vec<f64>,
}

/// Measures a stereo signal from the start, like a meter reset before playback.
pub fn loudness(left: &[f32], right: &[f32], sample_rate: f32) -> LoudnessReport {
    let mut meter = LoudnessMeter::new(sample_rate);
    let mut steps_seen = 0;
    let (mut max_m, mut max_s) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut short_term = Vec::new();
    // Tech 3342 asks for 1.5 s of silence after the programme so the 3 s window
    // fully covers its end; the integrated value is unaffected (silence is gated).
    let tail = (1.5 * sample_rate) as usize;
    let len = left.len().min(right.len());
    for i in 0..len + tail {
        let (l, r) = if i < len {
            (left[i], right[i])
        } else {
            (0.0, 0.0)
        };
        if meter.tick(l, r) {
            steps_seen += 1;
            if i < len {
                max_m = max_m.max(meter.momentary());
                // Short-term windows only exist once 3 s have passed; before that the
                // meter would average over silence that isn't part of the programme.
                if steps_seen >= 30 {
                    max_s = max_s.max(meter.short_term());
                }
            }
            if steps_seen >= 30 || i >= len {
                short_term.push(meter.short_term());
            }
        }
    }
    let mut peak_meters = [TruePeak::new(), TruePeak::new()];
    let mut true_peak = 0.0_f32;
    for (channel, samples) in [left, right].iter().enumerate() {
        let meter = &mut peak_meters[channel];
        for &x in samples
            .iter()
            .chain(std::iter::repeat_n(&0.0, nxs_dsp::true_peak::TAPS))
        {
            true_peak = true_peak.max(meter.tick(x));
        }
    }
    let sample_peak = crate::peak(left).max(crate::peak(right));
    LoudnessReport {
        integrated: meter.integrated(),
        max_momentary: max_m,
        max_short_term: max_s,
        range: loudness_range(&short_term),
        true_peak: 20.0 * (true_peak as f64).max(1e-12).log10(),
        sample_peak: 20.0 * (sample_peak as f64).max(1e-12).log10(),
        short_term,
    }
}

/// Loudness range from short-term levels, following the reference implementation
/// in Tech 3342 §5: gate at −70 LUFS and 20 LU below the gated mean, then the 95th
/// minus the 10th percentile.
pub fn loudness_range(short_term: &[f64]) -> f64 {
    let gated: Vec<f64> = short_term
        .iter()
        .copied()
        .filter(|&l| l >= ABSOLUTE_GATE)
        .collect();
    if gated.is_empty() {
        return 0.0;
    }
    let mean_power = gated.iter().map(|l| 10f64.powf(l / 10.0)).sum::<f64>() / gated.len() as f64;
    let relative = 10.0 * mean_power.log10() - 20.0;
    let mut kept: Vec<f64> = gated.into_iter().filter(|&l| l >= relative).collect();
    kept.sort_by(f64::total_cmp);
    let n = kept.len() as f64;
    let at = |percent: f64| kept[((n - 1.0) * percent / 100.0).round() as usize];
    at(95.0) - at(10.0)
}

/// Integrated loudness only, LUFS.
pub fn integrated(left: &[f32], right: &[f32], sample_rate: f32) -> f64 {
    let mut meter = LoudnessMeter::new(sample_rate);
    meter.process(left, right);
    power_to_lufs(meter.integrated_power())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const RATE: f32 = 48000.0;

    /// A 1 kHz stereo tone built from (seconds, dBFS) segments; `None` is silence.
    /// The phase runs on across segments, as in the EBU files.
    fn tones(segments: &[(f64, Option<f64>)]) -> Vec<f32> {
        let mut out = Vec::new();
        let mut n = 0usize;
        for &(seconds, level) in segments {
            let len = (seconds * RATE as f64).round() as usize;
            for _ in 0..len {
                let x = match level {
                    Some(db) => {
                        10f64.powf(db / 20.0) * (2.0 * PI * 1000.0 * n as f64 / RATE as f64).sin()
                    }
                    None => 0.0,
                };
                out.push(x as f32);
                n += 1;
            }
        }
        out
    }

    /// (seconds, dBFS or silence) segments of a test signal.
    type Segments = Vec<(f64, Option<f64>)>;

    fn report(x: &[f32]) -> LoudnessReport {
        loudness(x, x, RATE)
    }

    fn within(value: f64, expected: f64, below: f64, above: f64) -> bool {
        value >= expected - below && value <= expected + above
    }

    #[test]
    fn tech_3341_cases_1_and_2_steady_tones() {
        for (case, db) in [(1, -23.0), (2, -33.0)] {
            let r = report(&tones(&[(20.0, Some(db))]));
            for (name, value) in [
                ("M", r.max_momentary),
                ("S", r.max_short_term),
                ("I", r.integrated),
            ] {
                assert!(within(value, db, 0.1, 0.1), "case {case} {name}: {value}");
            }
        }
    }

    #[test]
    fn tech_3341_cases_3_to_5_gating() {
        let cases: [(u32, Segments); 3] = [
            (
                3,
                vec![
                    (10.0, Some(-36.0)),
                    (60.0, Some(-23.0)),
                    (10.0, Some(-36.0)),
                ],
            ),
            (
                4,
                vec![
                    (10.0, Some(-72.0)),
                    (10.0, Some(-36.0)),
                    (60.0, Some(-23.0)),
                    (10.0, Some(-36.0)),
                    (10.0, Some(-72.0)),
                ],
            ),
            (
                5,
                vec![
                    (20.0, Some(-26.0)),
                    (20.1, Some(-20.0)),
                    (20.0, Some(-26.0)),
                ],
            ),
        ];
        for (case, segments) in cases {
            let i = report(&tones(&segments)).integrated;
            assert!(within(i, -23.0, 0.1, 0.1), "case {case}: I = {i}");
        }
    }

    #[test]
    fn tech_3341_case_9_short_term_is_constant_after_3_s() {
        let mut segments = Vec::new();
        for _ in 0..5 {
            segments.push((1.34, Some(-20.0)));
            segments.push((1.66, Some(-30.0)));
        }
        let x = tones(&segments);
        let r = report(&x);
        // Every 3 s window inside the signal (the series starts at 3 s).
        let inside = (x.len() as f64 / RATE as f64 * 10.0) as usize - 30;
        for (i, &s) in r.short_term.iter().take(inside + 1).enumerate() {
            assert!(within(s, -23.0, 0.1, 0.1), "step {i}: S = {s}");
        }
    }

    #[test]
    fn tech_3341_case_10_max_short_term_per_segment() {
        for i in 0..20 {
            let x = tones(&[(i as f64 * 0.15, None), (3.0, Some(-23.0)), (1.0, None)]);
            // A file-based meter: the short-term window may start anywhere, so take
            // the maximum over every 100 ms position, the first one included.
            let mut meter = LoudnessMeter::new(RATE);
            let mut max_s = f64::NEG_INFINITY;
            for &v in &x {
                if meter.tick(v, v) {
                    max_s = max_s.max(meter.short_term());
                }
            }
            assert!(
                within(max_s, -23.0, 0.1, 0.1),
                "segment {i}: max S = {max_s}"
            );
        }
    }

    #[test]
    fn tech_3341_case_11_live_short_term_maxima() {
        let mut segments = Vec::new();
        for i in 0..20 {
            segments.push((i as f64 * 0.15, None));
            segments.push((3.0, Some(-38.0 + i as f64)));
            segments.push((3.0 - i as f64 * 0.15, None));
        }
        let x = tones(&segments);
        let mut meter = LoudnessMeter::new(RATE);
        let mut maxima = [f64::NEG_INFINITY; 20];
        for (n, &v) in x.iter().enumerate() {
            if meter.tick(v, v) {
                // Attribute each reading to the tone segment it falls in (6 s each).
                let segment = (n / (6 * RATE as usize)).min(19);
                maxima[segment] = maxima[segment].max(meter.short_term());
            }
        }
        for (i, &m) in maxima.iter().enumerate() {
            let expected = -38.0 + i as f64;
            // Readings come every 100 ms, so an odd tone (0.05 s off the grid) is
            // seen at best over 2.95 of its 3 s: −0.07 dB, inside the tolerance.
            assert!(within(m, expected, 0.1, 0.1), "tone {i}: max S = {m}");
        }
    }

    #[test]
    fn tech_3341_case_12_momentary_is_constant_after_1_s() {
        let mut segments = Vec::new();
        for _ in 0..25 {
            segments.push((0.18, Some(-20.0)));
            segments.push((0.22, Some(-30.0)));
        }
        let x = tones(&segments);
        let mut meter = LoudnessMeter::new(RATE);
        for (n, &v) in x.iter().enumerate() {
            if meter.tick(v, v) && n as f32 > RATE {
                let m = meter.momentary();
                assert!(within(m, -23.0, 0.1, 0.1), "{} s: M = {m}", n as f32 / RATE);
            }
        }
    }

    #[test]
    fn tech_3341_case_13_max_momentary_per_segment() {
        for i in 0..20 {
            let x = tones(&[(i as f64 * 0.02, None), (0.4, Some(-23.0)), (1.0, None)]);
            // File-based: the 400 ms window may start on any sample, so slide it
            // sample by sample over K-weighted power.
            let mut k = [nxs_dsp::KWeighting::new(RATE as f64); 2];
            let power: Vec<f64> = x
                .iter()
                .map(|&v| {
                    let (l, r) = (k[0].tick(v as f64), k[1].tick(v as f64));
                    l * l + r * r
                })
                .collect();
            let window = (0.4 * RATE) as usize;
            let mut sum: f64 = power[..window].iter().sum();
            let mut best = sum;
            for n in window..power.len() {
                sum += power[n] - power[n - window];
                best = best.max(sum);
            }
            let m = power_to_lufs(best / window as f64);
            assert!(within(m, -23.0, 0.1, 0.1), "segment {i}: max M = {m}");
        }
    }

    #[test]
    fn tech_3341_cases_15_to_19_true_peak_of_sines() {
        let cases = [
            (15, 4.0_f64, 0.5_f64, 0.0_f64, -6.0),
            (16, 4.0, 0.5, 45.0, -6.0),
            (17, 6.0, 0.5, 60.0, -6.0),
            (18, 8.0, 0.5, 67.5, -6.0),
            (19, 4.0, 1.41, 45.0, 3.0),
        ];
        for (case, divisor, amplitude, phase_deg, expected) in cases {
            let len = RATE as usize;
            let fade = (0.01 * RATE) as usize;
            let x: Vec<f32> = (0..len)
                .map(|n| {
                    let taper = (n.min(len - 1 - n) as f64 / fade as f64).min(1.0);
                    let phase = 2.0 * PI * n as f64 / divisor + phase_deg.to_radians();
                    (taper * amplitude * phase.sin()) as f32
                })
                .collect();
            let tp = report(&x).true_peak;
            assert!(within(tp, expected, 0.4, 0.2), "case {case}: {tp} dBTP");
        }
    }

    #[test]
    fn tech_3341_cases_20_to_23_true_peak_of_a_burst() {
        // Synthesised at 4·fs: fs/6 at 0.5 FFS with one period of fs/4 at 1.0 FFS
        // in the middle, phase-continuous; then low-passed and decimated with an
        // offset of 0..3 samples at the high rate.
        let high = 4.0 * RATE as f64;
        let len = 4 * RATE as usize;
        let mut phase = 0.0_f64;
        let burst_start = len / 2;
        let burst_len = 16; // one period of fs/4 at 4·fs
        let fade = (0.01 * high) as usize;
        let x: Vec<f64> = (0..len)
            .map(|n| {
                let in_burst = n >= burst_start && n < burst_start + burst_len;
                let (freq, amp) = if in_burst {
                    (RATE as f64 / 4.0, 1.0)
                } else {
                    (RATE as f64 / 6.0, 0.5)
                };
                let taper = (n.min(len - 1 - n) as f64 / fade as f64).min(1.0);
                let v = taper * amp * phase.sin();
                phase += 2.0 * PI * freq / high;
                v
            })
            .collect();
        // Anti-aliasing low-pass at the target rate's Nyquist: a long windowed sinc.
        let half = 512_i64;
        let cutoff = 0.95 * (RATE as f64 / 2.0) / high; // cycles per high-rate sample
        let h: Vec<f64> = (-half..=half)
            .map(|k| {
                let t = k as f64;
                let sinc = if k == 0 {
                    2.0 * cutoff
                } else {
                    (2.0 * PI * cutoff * t).sin() / (PI * t)
                };
                let w = 0.5 + 0.5 * (PI * t / (half as f64 + 1.0)).cos();
                sinc * w
            })
            .collect();
        for offset in 0..4 {
            let out_len = len / 4 - 1;
            let y: Vec<f32> = (0..out_len)
                .map(|m| {
                    let centre = (4 * m + offset) as i64;
                    let mut sum = 0.0;
                    for (j, &tap) in h.iter().enumerate() {
                        let idx = centre + j as i64 - half;
                        if idx >= 0 && (idx as usize) < len {
                            sum += tap * x[idx as usize];
                        }
                    }
                    sum as f32
                })
                .collect();
            let tp = report(&y).true_peak;
            assert!(within(tp, 0.0, 0.4, 0.2), "case {}: {tp} dBTP", 20 + offset);
        }
    }

    #[test]
    fn tech_3342_cases_1_to_4_loudness_range() {
        let cases: [(u32, Vec<f64>, f64); 4] = [
            (1, vec![-20.0, -30.0], 10.0),
            (2, vec![-20.0, -15.0], 5.0),
            (3, vec![-40.0, -20.0], 20.0),
            (4, vec![-50.0, -35.0, -20.0, -35.0, -50.0], 15.0),
        ];
        for (case, levels, expected) in cases {
            let segments: Vec<(f64, Option<f64>)> =
                levels.iter().map(|&l| (20.0, Some(l))).collect();
            let lra = report(&tones(&segments)).range;
            assert!(within(lra, expected, 1.0, 1.0), "case {case}: LRA = {lra}");
        }
    }
}
