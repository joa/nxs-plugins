//! A single steady tone, measured: its frequency over time (cents), its amplitude
//! modulation (dB peak to peak) and its sidebands (dBc).
//!
//! All three come from the analytic signal x + j·H{x}, built with one FFT: its
//! magnitude is the tone's envelope and its unwrapped phase the tone's phase, sample
//! by sample. Both are exact for one sinusoid at any frequency, and the FFT's circular
//! edges are cut off before measuring. Made for Floof's freeze measurements
//! (`docs/floof/design.md` §14 F1–F3); validated below on tones with known answers.

use crate::fft::{blackman_harris, fft};
use std::f64::consts::PI;

/// The analytic signal of `x`: (re, im) per sample. The first and last `taper`
/// samples are faded in and out (raised cosine) first: an abrupt end would ring
/// through the Hilbert transform far into the signal, a smooth one hardly at all.
/// Measure only beyond the tapers.
pub fn analytic(x: &[f32], taper: usize) -> (Vec<f64>, Vec<f64>) {
    let n = (2 * x.len()).next_power_of_two();
    let mut re = vec![0.0; n];
    let mut im = vec![0.0; n];
    let len = x.len();
    let taper = taper.min(len / 2);
    for (i, (r, &v)) in re.iter_mut().zip(x).enumerate() {
        let d = i.min(len - 1 - i);
        let w = if d < taper {
            0.5 - 0.5 * (PI * d as f64 / taper as f64).cos()
        } else {
            1.0
        };
        *r = v as f64 * w;
    }
    fft(&mut re, &mut im);
    // Keep DC, double the positive frequencies, zero the negative ones; then invert
    // (as conj(FFT(conj(·)))/n).
    for k in 1..n / 2 {
        re[k] *= 2.0;
        im[k] *= 2.0;
    }
    for k in n / 2 + 1..n {
        re[k] = 0.0;
        im[k] = 0.0;
    }
    for v in im.iter_mut() {
        *v = -*v;
    }
    fft(&mut re, &mut im);
    let scale = 1.0 / n as f64;
    (
        re[..x.len()].iter().map(|v| v * scale).collect(),
        im[..x.len()].iter().map(|v| -v * scale).collect(),
    )
}

/// The tone's frequency (Hz) in consecutive windows of `window` seconds: a straight
/// line fitted to the unwrapped phase in each. `edge` seconds are skipped at both
/// ends (and the first half of each is tapered, see [`analytic`]).
pub fn frequency_track(x: &[f32], rate: f64, window: f64, edge: f64) -> Vec<f64> {
    let (re, im) = analytic(x, (0.5 * edge * rate) as usize);
    let mut phase = Vec::with_capacity(x.len());
    let mut last = 0.0;
    let mut turns = 0.0;
    for (i, (r, j)) in re.iter().zip(&im).enumerate() {
        let p = j.atan2(*r);
        if i > 0 {
            let d = p - last;
            if d > PI {
                turns -= 2.0 * PI;
            } else if d < -PI {
                turns += 2.0 * PI;
            }
        }
        last = p;
        phase.push(p + turns);
    }
    let skip = (edge * rate) as usize;
    let len = (window * rate) as usize;
    let mut out = Vec::new();
    let mut start = skip;
    while start + len + skip <= x.len() {
        // Least-squares slope of phase against time.
        let n = len as f64;
        let (mut st, mut sp, mut stt, mut stp) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..len {
            let t = i as f64;
            let p = phase[start + i];
            st += t;
            sp += p;
            stt += t * t;
            stp += t * p;
        }
        let slope = (n * stp - st * sp) / (n * stt - st * st);
        out.push(slope * rate / (2.0 * PI));
        start += len;
    }
    out
}

/// Cents from `reference` to `hz`.
pub fn cents(hz: f64, reference: f64) -> f64 {
    1200.0 * (hz / reference).log2()
}

/// The envelope's range, dB peak to peak, with `edge` seconds skipped at both ends
/// (and the first half of each tapered).
pub fn am_peak_to_peak_db(x: &[f32], rate: f64, edge: f64) -> f64 {
    let (re, im) = analytic(x, (0.5 * edge * rate) as usize);
    let skip = (edge * rate) as usize;
    let (mut lo, mut hi) = (f64::MAX, 0.0f64);
    for i in skip..x.len().saturating_sub(skip) {
        let m = (re[i] * re[i] + im[i] * im[i]).sqrt();
        lo = lo.min(m);
        hi = hi.max(m);
    }
    20.0 * (hi / lo.max(1e-30)).log10()
}

/// The loudest sideband at f0 ± k·spacing (k = 1 … count), dB re the tone at f0.
/// One Blackman-Harris spectrum over all of `x` (a power-of-two length is used, the
/// rest dropped); each line's power is summed over its main lobe (±4 bins).
pub fn sideband_dbc(x: &[f32], rate: f64, f0: f64, spacing: f64, count: usize) -> f64 {
    let n = 1usize << (usize::BITS - 1 - x.len().leading_zeros());
    let window = blackman_harris(n);
    let power = crate::fft::power_spectrum(&x[..n], &window, n);
    let line = |hz: f64| {
        let k = (hz * n as f64 / rate).round() as i64;
        (k - 4..=k + 4)
            .filter(|&b| b >= 0 && (b as usize) < power.len())
            .map(|b| power[b as usize])
            .sum::<f64>()
    };
    let carrier = line(f0);
    let mut worst = f64::MIN;
    for k in 1..=count {
        for side in [-1.0, 1.0] {
            let hz = f0 + side * k as f64 * spacing;
            if hz > 0.0 && hz < rate / 2.0 {
                worst = worst.max(10.0 * (line(hz) / carrier).max(1e-30).log10());
            }
        }
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn tone(hz: f64, seconds: f64, am_db: f64, am_hz: f64) -> Vec<f32> {
        // Envelope 1 + m·sin, with m chosen for `am_db` peak to peak.
        let r = 10f64.powf(am_db / 20.0);
        let m = (r - 1.0) / (r + 1.0);
        (0..(seconds * RATE) as usize)
            .map(|i| {
                let t = i as f64 / RATE;
                (0.5 * (1.0 + m * (2.0 * PI * am_hz * t).sin()) * (2.0 * PI * hz * t).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn frequency_track_reads_known_offsets_in_cents() {
        for offset in [0.5, -0.5, 2.0, -2.0] {
            for f0 in [110.0, 440.0, 1760.0] {
                let hz = f0 * 2f64.powf(offset / 1200.0);
                let track = frequency_track(&tone(hz, 4.0, 0.0, 1.0), RATE, 1.0, 0.4);
                for f in track {
                    let c = cents(f, f0);
                    assert!((c - offset).abs() < 0.01, "{f0} {offset}: {c}");
                }
            }
        }
    }

    #[test]
    fn am_reads_known_depths() {
        for depth in [0.1, 1.0] {
            for rate in [3.0, 93.75] {
                let got = am_peak_to_peak_db(&tone(440.0, 3.0, depth, rate), RATE, 0.4);
                assert!(
                    (got - depth).abs() < 0.01 * depth.max(1.0),
                    "{depth} at {rate}: {got}"
                );
            }
        }
        let flat = am_peak_to_peak_db(&tone(440.0, 3.0, 0.0, 1.0), RATE, 0.4);
        assert!(flat < 0.001, "{flat}");
    }

    #[test]
    fn sidebands_read_known_levels() {
        for dbc in [-50.0, -70.0] {
            let a = 10f64.powf(dbc / 20.0);
            let x: Vec<f32> = (0..(3.0 * RATE) as usize)
                .map(|i| {
                    let t = i as f64 / RATE;
                    let w = |f: f64| (2.0 * PI * f * t).sin();
                    (0.5 * (w(440.0) + a * w(440.0 + 93.75) + a * w(440.0 - 93.75))) as f32
                })
                .collect();
            let got = sideband_dbc(&x, RATE, 440.0, 93.75, 3);
            assert!((got - dbc).abs() < 0.5, "{dbc}: {got}");
        }
        let clean = sideband_dbc(&tone(440.0, 3.0, 0.0, 1.0), RATE, 440.0, 93.75, 3);
        assert!(clean < -120.0, "{clean}");
    }
}
