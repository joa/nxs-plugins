//! Pluck contrast: does a resonance move with the beat, or drone?
//!
//! Feed a resonator a dense loop and it can do two things. It can be **plucked**:
//! each hit makes a note jump up, and the note falls before it is hit again. Or it can
//! **drone**: the hits keep it topped up, and its level hardly moves. The ear hears the
//! first as notes that move with the beat and the second as a held chord.
//!
//! We measure it per note. Each note's level is tracked in a narrow band around its
//! frequency. At every hit we compare the loudest moment just after the hit with the
//! level just before it:
//!
//! ```text
//!  level │      ╱╲              ╱╲          pluck: a big rise at the note's own hits
//!   (dB) │     ╱  ╲            ╱  ╲
//!        │    ╱    ╲__        ╱    ╲__
//!        │▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔   drone: flat, about 0 dB at every hit
//!        └──────┬──────────────┬───────── time
//!              hit            hit
//! ```
//!
//! The contrast of a hit is the rise, in dB, of the note that grew most. A loop's
//! contrast is the median over its hits. The note that rose most at each hit is also
//! reported, so an arpeggio's order can be checked.
//!
//! Validated in the tests below: a steady tone gives 0 dB, and a tone struck afresh
//! every Δ seconds with decay T60 rises by 60·Δ/T60 dB. The band filters take about
//! 30 ms to reach a struck note's level, while it is already decaying, so the metric
//! reads **low** by about 60·0.05/T60 dB (6 dB at T60 0.5 s, 1.5 dB at 2 s). It never
//! reads high, so a contrast it reports is at least there.

use std::f64::consts::TAU;

/// Poles in each note's band filter and their time constant: four one-poles of
/// 5 ms leave a note's neighbour a minor third away at 260 Hz (68 Hz off) about
/// 30 dB down, at about 20 ms of delay.
const POLES: usize = 4;
pub const TAU_SECONDS: f64 = 0.005;
/// Before a hit: the mean level from 15 to 2 ms before it.
const BEFORE: (f64, f64) = (-0.015, -0.002);
/// After a hit: the loudest moment within 60 ms (the band filters' delay is ~20 ms).
const AFTER: f64 = 0.060;

#[derive(Clone, Debug)]
pub struct Contrast {
    /// Median over hits of the largest rise, dB.
    pub median_db: f64,
    /// Per hit: the largest rise (dB) and which note it was.
    pub hits: Vec<(f64, usize)>,
}

/// Each note's power envelope, one value per millisecond.
pub fn note_envelope(samples: &[f32], rate: f64, hz: f64) -> Vec<f64> {
    let k = 1.0 - (-1.0 / (TAU_SECONDS * rate)).exp();
    let w = TAU * hz / rate;
    let mut state = [(0.0f64, 0.0f64); POLES];
    let frame = (rate / 1000.0) as usize;
    let mut out = Vec::with_capacity(samples.len() / frame + 1);
    let mut acc = 0.0;
    for (n, &x) in samples.iter().enumerate() {
        let (c, s) = ((w * n as f64).cos(), -(w * n as f64).sin());
        let mut v = (x as f64 * c, x as f64 * s);
        for st in &mut state {
            st.0 += k * (v.0 - st.0);
            st.1 += k * (v.1 - st.1);
            v = *st;
        }
        acc += v.0 * v.0 + v.1 * v.1;
        if (n + 1) % frame == 0 {
            out.push(acc / frame as f64);
            acc = 0.0;
        }
    }
    out
}

/// The pluck contrast of `samples` at the hits `onsets` (seconds), for notes `hz`.
pub fn pluck_contrast(samples: &[f32], rate: f64, hz: &[f64], onsets: &[f64]) -> Contrast {
    let envelopes: Vec<Vec<f64>> = hz
        .iter()
        .map(|&f| note_envelope(samples, rate, f))
        .collect();
    let ms = |t: f64| (t * 1000.0).round() as isize;
    // A note that hasn't sounded yet has a 'before' of nothing, and any leak of a
    // neighbour would read as a huge rise. Levels below 60 dB under the loudest
    // moment of any note count as that floor.
    let floor = 1e-6
        * envelopes
            .iter()
            .flatten()
            .fold(0.0f64, |m, &v| m.max(v))
            .max(1e-30);
    let mut hits = Vec::new();
    for &t in onsets {
        let (b0, b1, a1) = (ms(t + BEFORE.0), ms(t + BEFORE.1), ms(t + AFTER));
        if b0 < 0 || a1 as usize >= envelopes[0].len() {
            continue;
        }
        // The note struck is the one whose level grew most (in power, not in dB: a
        // note that was silent and catches a neighbour's leak grows by many dB but by
        // little power). Its rise in dB is the hit's contrast.
        let mut best = (f64::NEG_INFINITY, 0.0, 0);
        for (note, env) in envelopes.iter().enumerate() {
            let before = env[b0 as usize..b1 as usize].iter().sum::<f64>() / (b1 - b0) as f64;
            let after = env[ms(t) as usize..a1 as usize]
                .iter()
                .fold(0.0f64, |m, &v| m.max(v));
            let rise = 10.0 * (after.max(floor) / before.max(floor)).log10();
            if after - before > best.0 {
                best = (after - before, rise, note);
            }
        }
        hits.push((best.1, best.2));
    }
    let mut rises: Vec<f64> = hits.iter().map(|h| h.0).collect();
    rises.sort_by(f64::total_cmp);
    let median_db = if rises.is_empty() {
        f64::NAN
    } else {
        rises[rises.len() / 2]
    };
    Contrast { median_db, hits }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::LN_10;

    const RATE: f64 = 48000.0;

    /// Tones struck afresh: note `order[k % len]` at hit k, every `every` seconds.
    fn struck(hz: &[f64], order: &[usize], every: f64, t60: f64, seconds: f64) -> Vec<f32> {
        let n = (RATE * seconds) as usize;
        let per = (every * RATE) as usize;
        let mut x = vec![0.0f32; n];
        let mut last = vec![usize::MAX; hz.len()];
        for i in 0..n {
            if i % per == 0 {
                last[order[(i / per) % order.len()]] = i;
            }
            let mut s = 0.0;
            for (note, &f) in hz.iter().enumerate() {
                if last[note] != usize::MAX {
                    let t = (i - last[note]) as f64 / RATE;
                    s += (-3.0 * LN_10 * t / t60).exp() * (TAU * f * t).sin();
                }
            }
            x[i] = (0.3 * s) as f32;
        }
        x
    }

    #[test]
    fn a_steady_tone_has_no_contrast() {
        let x: Vec<f32> = (0..96000)
            .map(|i| (0.3 * (TAU * 440.0 * i as f64 / RATE).sin()) as f32)
            .collect();
        let onsets: Vec<f64> = (1..15).map(|k| k as f64 * 0.125).collect();
        let c = pluck_contrast(&x, RATE, &[440.0], &onsets);
        assert!(c.median_db.abs() < 0.2, "{}", c.median_db);
    }

    #[test]
    fn a_struck_tone_rises_by_its_decay_between_hits() {
        // Struck every Δ with decay T60, a note has fallen 60·Δ/T60 dB when struck
        // again. The metric reads low by up to 60·0.05/T60 dB, never high.
        for (every, t60) in [(0.25, 0.5), (0.5, 2.0), (0.125, 0.25)] {
            let x = struck(&[440.0], &[0], every, t60, 3.0);
            let onsets: Vec<f64> = (1..(2.8 / every) as usize)
                .map(|k| k as f64 * every)
                .collect();
            let c = pluck_contrast(&x, RATE, &[440.0], &onsets);
            let truth = 60.0 * every / t60;
            let bias = 60.0 * 0.05 / t60;
            assert!(
                c.median_db <= truth + 0.5 && c.median_db >= truth - bias - 0.5,
                "Δ {every}, T60 {t60}: {} dB, truth {truth} dB",
                c.median_db
            );
        }
    }

    #[test]
    fn an_arpeggio_names_the_note_struck() {
        let hz = [261.63, 329.63, 392.0, 523.25];
        let x = struck(&hz, &[0, 1, 2, 3], 0.125, 0.6, 3.0);
        let onsets: Vec<f64> = (1..22).map(|k| k as f64 * 0.125).collect();
        let c = pluck_contrast(&x, RATE, &hz, &onsets);
        for (k, &(rise, note)) in c.hits.iter().enumerate() {
            assert_eq!(note, (k + 1) % 4, "hit {k}");
            assert!(rise > 15.0, "hit {k}: {rise} dB");
        }
    }
}
