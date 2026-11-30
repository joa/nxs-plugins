//! Stereo: what survives when the two channels are summed to mono.
//!
//! Width made from time or phase differences (detuned voices panned apart, a chorus)
//! can cancel in a mono sum: a club PA, a phone speaker, a radio. We measure the mono
//! downmix M = (L + R)/2 against the average channel:
//!
//! ```text
//!  loss = 10·log10( ((P_L + P_R)/2) / P_M )   dB
//!
//!   L = R (mono)            →  0 dB
//!   L, R uncorrelated       →  3.01 dB
//!   one channel silent      →  3.01 dB  (−6 dB amplitude, −3 dB re the average)
//!   L = −R (anti-phase)     →  ∞        (the null)
//! ```
//!
//! "Under 3 dB" therefore means the channels are, on balance, positively correlated.
//! A broadband figure can hide a hole in one band or one moment, so there are also a
//! per-band loss (third octaves) and a worst short window.

use crate::fft::{blackman_harris, power_spectrum};

/// Broadband mono-sum loss in dB (see the module docs). Silence reads 0.
pub fn mono_loss_db(left: &[f32], right: &[f32]) -> f64 {
    let (mut pl, mut pr, mut pm) = (0.0, 0.0, 0.0);
    for (&l, &r) in left.iter().zip(right) {
        let (l, r) = (l as f64, r as f64);
        pl += l * l;
        pr += r * r;
        let m = 0.5 * (l + r);
        pm += m * m;
    }
    loss(pl, pr, pm)
}

fn loss(pl: f64, pr: f64, pm: f64) -> f64 {
    let average = 0.5 * (pl + pr);
    if average < 1e-30 {
        return 0.0;
    }
    10.0 * (average / pm.max(average * 1e-12)).log10()
}

/// Pearson correlation of the channels, −1..1 (0 for silence).
pub fn correlation(left: &[f32], right: &[f32]) -> f64 {
    let (mut lr, mut ll, mut rr) = (0.0, 0.0, 0.0);
    for (&l, &r) in left.iter().zip(right) {
        let (l, r) = (l as f64, r as f64);
        lr += l * r;
        ll += l * l;
        rr += r * r;
    }
    if ll * rr < 1e-60 {
        return 0.0;
    }
    lr / (ll * rr).sqrt()
}

/// Mono-sum loss per third-octave band between `low` and `high` Hz, as
/// (centre Hz, loss dB, band level dB re the loudest band). Bands with no energy in either channel (more than 60 dB below
/// the loudest band) are left out: there is nothing there to lose.
pub fn band_mono_loss(
    left: &[f32],
    right: &[f32],
    sample_rate: f64,
    low: f64,
    high: f64,
) -> Vec<(f64, f64, f64)> {
    let mut n = 1024;
    while n * 2 <= left.len() && n < 1 << 16 {
        n *= 2;
    }
    let window = blackman_harris(n.min(left.len()));
    let mono: Vec<f32> = left.iter().zip(right).map(|(l, r)| 0.5 * (l + r)).collect();
    let pl = power_spectrum(left, &window, n);
    let pr = power_spectrum(right, &window, n);
    let pm = power_spectrum(&mono, &window, n);
    let hz_per_bin = sample_rate / n as f64;

    let mut bands = Vec::new();
    // Third-octave centres on the base-ten series: 1000·10^(i/10).
    let mut i = (10.0 * (low / 1000.0).log10()).ceil() as i32;
    loop {
        let centre = 1000.0 * 10f64.powf(i as f64 / 10.0);
        if centre > high {
            break;
        }
        let (a, b) = (centre / 2f64.powf(1.0 / 6.0), centre * 2f64.powf(1.0 / 6.0));
        let bins = (a / hz_per_bin).ceil() as usize
            ..=((b / hz_per_bin).floor() as usize).min(pl.len() - 1);
        let sum = |p: &[f64]| bins.clone().map(|k| p[k]).sum::<f64>();
        bands.push((centre, sum(&pl), sum(&pr), sum(&pm)));
        i += 1;
    }
    let loudest = bands.iter().map(|b| 0.5 * (b.1 + b.2)).fold(0.0, f64::max);
    bands
        .into_iter()
        .filter(|b| 0.5 * (b.1 + b.2) > loudest * 1e-6)
        .map(|(centre, l, r, m)| {
            (
                centre,
                loss(l, r, m),
                10.0 * (0.5 * (l + r) / loudest).log10(),
            )
        })
        .collect()
}

/// The worst mono-sum loss over windows of `seconds`, hopping by half a window, as
/// (loss dB, start time s). Windows quieter than −60 dB re the loudest are skipped.
pub fn worst_window_loss(
    left: &[f32],
    right: &[f32],
    sample_rate: f64,
    seconds: f64,
) -> (f64, f64) {
    let len = ((seconds * sample_rate) as usize).max(1);
    let windows: Vec<(usize, f64, f64)> = (0..left.len().saturating_sub(len - 1))
        .step_by((len / 2).max(1))
        .map(|start| {
            let (l, r) = (&left[start..start + len], &right[start..start + len]);
            let level = l
                .iter()
                .chain(r)
                .map(|&s| (s as f64) * (s as f64))
                .sum::<f64>();
            (start, level, mono_loss_db(l, r))
        })
        .collect();
    let loudest = windows.iter().map(|w| w.1).fold(0.0, f64::max);
    windows
        .iter()
        .filter(|w| w.1 > loudest * 1e-6)
        .map(|&(start, _, loss)| (loss, start as f64 / sample_rate))
        .fold(
            (f64::NEG_INFINITY, 0.0),
            |a, b| if b.0 > a.0 { b } else { a },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noise_signal;
    use std::f64::consts::PI;

    const RATE: f64 = 48000.0;

    #[test]
    fn known_cases_read_their_textbook_values() {
        let a = noise_signal(1, 48000);
        let b = noise_signal(2, 48000);
        let silent = vec![0.0; a.len()];
        let inverted: Vec<f32> = a.iter().map(|s| -s).collect();
        assert!(mono_loss_db(&a, &a).abs() < 1e-9);
        assert!(
            (mono_loss_db(&a, &b) - 3.01).abs() < 0.1,
            "{}",
            mono_loss_db(&a, &b)
        );
        assert!((mono_loss_db(&a, &silent) - 3.01).abs() < 0.01);
        assert!(mono_loss_db(&a, &inverted) > 100.0);
        assert!((correlation(&a, &a) - 1.0).abs() < 1e-9);
        assert!(correlation(&a, &b).abs() < 0.02);
        assert!((correlation(&a, &inverted) + 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_comb_shows_up_in_its_band_and_not_broadband() {
        // R is L delayed by 1 ms: mono nulls at 500 Hz, 1.5 kHz, 2.5 kHz, ... The
        // broadband loss of noise reads like two unrelated channels (about 3 dB), so it
        // can neither show nor rule out a hole; the 500 Hz band shows it.
        let l = noise_signal(7, 96000);
        let delay = 48;
        let r: Vec<f32> = (0..l.len())
            .map(|i| if i >= delay { l[i - delay] } else { 0.0 })
            .collect();
        let broadband = mono_loss_db(&l, &r);
        assert!(broadband < 3.2, "broadband {broadband}");
        let bands = band_mono_loss(&l, &r, RATE, 100.0, 10000.0);
        let at_500 = bands.iter().find(|b| (b.0 - 501.2).abs() < 1.0).unwrap().1;
        let at_1000 = bands.iter().find(|b| (b.0 - 1000.0).abs() < 1.0).unwrap().1;
        assert!(at_500 > 6.0, "500 Hz band {at_500}");
        assert!(at_1000 < 3.0, "1 kHz band (a comb peak) {at_1000}");
    }

    #[test]
    fn a_moment_of_cancellation_shows_up_in_the_window_measure() {
        // A sine whose right channel turns to anti-phase for 100 ms in the middle.
        let n = 48000;
        let l: Vec<f32> = (0..n)
            .map(|i| (2.0 * PI * 440.0 * i as f64 / RATE).sin() as f32)
            .collect();
        let r: Vec<f32> = l
            .iter()
            .enumerate()
            .map(|(i, &s)| if (24000..28800).contains(&i) { -s } else { s })
            .collect();
        let (loss, at) = worst_window_loss(&l, &r, RATE, 0.05);
        assert!(
            loss > 40.0 && (0.49..0.56).contains(&at),
            "{loss} dB at {at}"
        );
        assert!(mono_loss_db(&l, &r) < 1.0, "broadband hides it");
    }
}
