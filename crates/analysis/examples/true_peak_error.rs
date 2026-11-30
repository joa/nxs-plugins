//! How far the 4× true-peak detector (nxs_dsp::true_peak) reads below the real peak
//! of the band-limited wave, on signals that stress it: white noise up to Nyquist,
//! noise band-limited to 20 kHz, and sines near the top of the band. The reference is
//! exact: 64× interpolation by FFT zero-padding of each 4096-sample window (periodic,
//! so only the middle half of each window is compared).
//!
//!   cargo run --release -p nxs-analysis --example true_peak_error

use nxs_dsp::fft::fft;
use nxs_dsp::true_peak::{DELAY, PRECISE_DELAY, TruePeak};

const N: usize = 4096;
const UP: usize = 64;

/// Exact peak of the periodic band-limited interpolation, over the middle half.
fn exact_peak(x: &[f32]) -> f64 {
    let mut re: Vec<f64> = x.iter().map(|&v| v as f64).collect();
    let mut im = vec![0.0; N];
    fft(&mut re, &mut im);
    let m = N * UP;
    let (mut yr, mut yi) = (vec![0.0; m], vec![0.0; m]);
    for k in 0..N / 2 {
        yr[k] = re[k];
        yi[k] = im[k];
        if k > 0 {
            yr[m - k] = re[N - k];
            yi[m - k] = im[N - k];
        }
    }
    // Nyquist bin split between ±N/2.
    yr[N / 2] = 0.5 * re[N / 2];
    yr[m - N / 2] = 0.5 * re[N / 2];
    for v in yi.iter_mut() {
        *v = -*v;
    }
    fft(&mut yr, &mut yi);
    (m / 4..3 * m / 4)
        .map(|i| (yr[i] / N as f64).abs())
        .fold(0.0, f64::max)
}

/// A detector's peak over the same middle half (its readings lag by `delay`).
fn detector_peak(x: &[f32], precise: bool) -> f64 {
    let (mut tp, delay) = if precise {
        (TruePeak::precise(), PRECISE_DELAY)
    } else {
        (TruePeak::new(), DELAY)
    };
    let mut best = 0.0_f32;
    for (i, &v) in x.iter().chain(x.iter()).enumerate() {
        let r = tp.tick(v);
        // Reading i covers the stretch after sample i − DELAY of the doubled signal.
        let at = i as isize - delay as isize - N as isize;
        if at >= (N / 4) as isize && at < (3 * N / 4) as isize {
            best = best.max(r);
        }
    }
    best as f64
}

/// Makes a test signal from a source of uniform noise.
type Generator = Box<dyn Fn(&mut dyn FnMut() -> f32) -> Vec<f32>>;

fn main() {
    let mut state = 1u32;
    let mut uniform = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    let signals: Vec<(&str, Generator)> = vec![
        (
            "white noise to Nyquist",
            Box::new(|u| (0..N).map(|_| u()).collect()),
        ),
        (
            "noise band-limited to 20 kHz",
            Box::new(|u| {
                let x: Vec<f32> = (0..N).map(|_| u()).collect();
                let mut re: Vec<f64> = x.iter().map(|&v| v as f64).collect();
                let mut im = vec![0.0; N];
                fft(&mut re, &mut im);
                for k in 0..N {
                    let hz = k.min(N - k) as f64 * 48000.0 / N as f64;
                    if hz > 20000.0 {
                        re[k] = 0.0;
                        im[k] = 0.0;
                    }
                }
                for v in im.iter_mut() {
                    *v = -*v;
                }
                fft(&mut re, &mut im);
                re.iter().map(|v| (v / N as f64) as f32).collect()
            }),
        ),
    ];
    for (name, make) in &signals {
        let trials = 200;
        let mut worst = [0.0_f64; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for _ in 0..trials {
            let x = make(&mut uniform);
            let exact = exact_peak(&x);
            for (k, precise) in [false, true].into_iter().enumerate() {
                let e = 20.0 * (detector_peak(&x, precise) / exact).log10();
                worst[k] = worst[k].min(e);
                high[k] = high[k].max(e);
            }
        }
        println!(
            "{name}: meter {:+.3} .. {:+.3} dB, precise {:+.3} .. {:+.3} dB ({trials} windows)",
            worst[0], high[0], worst[1], high[1]
        );
    }
    for hz in [12000.0, 18000.0, 20000.0, 22000.0] {
        let mut worst = [0.0_f64; 2];
        for p in 0..64 {
            let phase = p as f64 / 64.0 * std::f64::consts::TAU;
            let x: Vec<f32> = (0..N)
                .map(|i| {
                    (std::f64::consts::TAU * hz * i as f64 / 48000.0 + phase).sin() as f32 * 0.5
                })
                .collect();
            let exact = exact_peak(&x);
            for (k, precise) in [false, true].into_iter().enumerate() {
                worst[k] = worst[k].min(20.0 * (detector_peak(&x, precise) / exact).log10());
            }
        }
        println!(
            "sine {hz} Hz: worst over 64 phases: meter {:+.3} dB, precise {:+.3} dB",
            worst[0], worst[1]
        );
    }
}
