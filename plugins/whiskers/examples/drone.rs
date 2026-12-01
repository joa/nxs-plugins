//! The drone problem, measured: plain filtering against Whiskers' plucks, on the same
//! bank, decay and loop, both level-matched by the plugin's own trim (Mix 100 %).
//!
//!   cargo run --release -p nxs-whiskers --example drone [-- <folder of WAVs>]
//!
//! Synthetic hat loops at three densities and three decays, then (with a folder) every
//! `drums-*.wav` in it, high-passed at 3 kHz into a hats-only loop. Prints the pluck
//! contrast (median rise at a hit, dB) and the selectivity (how far the struck note
//! rises above the others: about 0 dB for a chord swelling, large for an arpeggio).
//! Nothing from the folder is written anywhere.

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use nxs_analysis::pluck::{onsets, pluck_contrast};

fn main() {
    let folder = std::env::args().nth(1);
    println!("synthetic hats, 6 whiskers (A minor 7 from A3), String, Mix 100 %");
    println!(
        "{:>8} {:>7} | {:>14} {:>7} | {:>14} {:>7}",
        "spacing", "decay", "plain contrast", "select", "pluck contrast", "select"
    );
    for every in [0.25, 0.125, 0.0625] {
        for decay in [0.3, 1.2, 4.0] {
            let (x, hits) = hats(every, 14.0, 0.5, 3);
            let plain = measure(&x, &hits, decay, true);
            let pluck = measure(&x, &hits, decay, false);
            println!(
                "{:>7.3}s {:>6.1}s | {:>11.1} dB {:>4.1} dB | {:>11.1} dB {:>4.1} dB",
                every, decay, plain.0, plain.1, pluck.0, pluck.1
            );
        }
    }
    let Some(folder) = folder else { return };
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("drums-")
        })
        .collect();
    files.sort();
    println!("\nlocal drum loops, high-passed at 3 kHz (hats only), decay 1.2 s");
    for (k, path) in files.iter().enumerate() {
        let (l, r, rate) = nxs_analysis::read_wav_stereo(path).unwrap();
        assert_eq!(rate, 48000);
        let mono: Vec<f32> = l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect();
        // Loop to at least 14 s.
        let mut x = Vec::new();
        while x.len() < 14 * 48000 {
            x.extend_from_slice(&mono);
        }
        let x = high_pass(&x, 3000.0);
        let peak = nxs_analysis::peak(&x);
        let x: Vec<f32> = x.iter().map(|v| v * 0.5 / peak).collect();
        let hits = onsets(&x, 48000.0);
        let plain = measure(&x, &hits, 1.2, true);
        let pluck = measure(&x, &hits, 1.2, false);
        println!(
            "loop {k}: {} hits | plain {:.1} dB, {:.1} dB select | pluck {:.1} dB, {:.1} dB select",
            hits.len(),
            plain.0,
            plain.1,
            pluck.0,
            pluck.1
        );
    }
}

/// (pluck contrast, selectivity), both dB (nxs_analysis::pluck), over
/// seconds 6..14, once the trim has settled.
fn measure(x: &[f32], hits: &[f64], decay: f32, plain: bool) -> (f64, f64) {
    let mut rig = Rig::with(&[("Mix", Value::N(1.0)), ("Decay", Value::N(decay))]);
    rig.plugin.set_plain_filtering(plain);
    let y = rig.mono(x);
    let notes = [57.0, 60.0, 64.0, 67.0, 69.0, 72.0].map(hz);
    let late: Vec<f64> = hits
        .iter()
        .copied()
        .filter(|&t| (6.0..13.8).contains(&t))
        .collect();
    let c = pluck_contrast(&y, 48000.0, &notes, &late);
    (c.median_db, c.selectivity_db)
}

/// Two first-order high-passes at `hz`.
fn high_pass(x: &[f32], hz: f32) -> Vec<f32> {
    let a = (-2.0 * std::f32::consts::PI * hz / 48000.0).exp();
    let mut y = x.to_vec();
    for _ in 0..2 {
        let (mut prev_x, mut prev_y) = (0.0, 0.0);
        for v in y.iter_mut() {
            let out = a * (prev_y + *v - prev_x);
            prev_x = *v;
            prev_y = out;
            *v = out;
        }
    }
    y
}
