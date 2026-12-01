//! The drone problem, measured: plain filtering against Whiskers' plucks, on the same
//! bank, decay and loop (Mix 100 %).
//!
//!   cargo run --release -p nxs-whiskers --example drone [-- <folder of WAVs>]
//!
//! Synthetic hat loops at three densities and three decays, then (with a folder) every
//! `drums-*.wav` in it, high-passed at 3 kHz into a hats-only loop.
//!
//! - **Contrast** (`nxs_analysis::pluck`): the median rise at a hit of the note that
//!   grew most, dB. A drone is about 0 dB. Plain filtering is measured without the
//!   per-whisker limit; contrast is a ratio, so gain staging doesn't enter it.
//! - **A/B**: the design with its choke and its band gate switched on and off.
//! - **Order**: the share of hits whose struck note is the next one of the arp's
//!   cycle after the previous hit's, on A3 C4 E4 G4 (no note on another's mode, so
//!   the struck note is unambiguous). An arpeggio scores near 100 %, plain filtering
//!   whatever chance gives.
//!
//! Nothing from the folder is written anywhere.

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use nxs_analysis::pluck::{onsets, pluck_contrast};
use nxs_whiskers::Experiment;

const PLAIN: Experiment = Experiment {
    plain: true,
    choke: false,
    band_gate: false,
};
const DESIGNS: [(&str, Experiment); 4] = [
    (
        "neither",
        Experiment {
            plain: false,
            choke: false,
            band_gate: false,
        },
    ),
    (
        "gate",
        Experiment {
            plain: false,
            choke: false,
            band_gate: true,
        },
    ),
    (
        "choke",
        Experiment {
            plain: false,
            choke: true,
            band_gate: false,
        },
    ),
    (
        "both",
        Experiment {
            plain: false,
            choke: true,
            band_gate: true,
        },
    ),
];

fn main() {
    let folder = std::env::args().nth(1);
    println!(
        "contrast (dB), synthetic hats, 6 whiskers (A minor 7 from A3), String, Routing Bands"
    );
    print!("{:>8} {:>6} | {:>6}", "spacing", "decay", "plain");
    for (name, _) in DESIGNS {
        print!(" {name:>8}");
    }
    println!();
    for every in [0.25, 0.125, 0.0625] {
        for decay in [0.3, 1.2, 4.0] {
            let (x, hits) = hats(every, 14.0, 0.5, 3);
            print!(
                "{every:>7.3}s {decay:>5.1}s | {:>6.1}",
                contrast(&x, &hits, decay, "Bands", PLAIN)
            );
            for (_, e) in DESIGNS {
                print!(" {:>8.1}", contrast(&x, &hits, decay, "Bands", e));
            }
            println!();
        }
    }

    println!("\narp order (% of hits), synthetic 16th hats, decay 1.2 s, A3 C4 E4 G4");
    let (x, hits) = hats(0.125, 14.0, 0.5, 3);
    for routing in ["All", "Bands"] {
        let plain = order(&x, &hits, routing, PLAIN);
        let design = order(&x, &hits, routing, Experiment::default());
        println!("{routing:>6}: plain {plain:.0} %, design {design:.0} %");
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
    println!("\nlocal drum loops, high-passed at 3 kHz (hats only), decay 1.2 s, contrast (dB)");
    for (k, path) in files.iter().enumerate() {
        let (l, r, rate) = nxs_analysis::read_wav_stereo(path).unwrap();
        assert_eq!(rate, 48000);
        let mono: Vec<f32> = l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect();
        let mut x = Vec::new();
        while x.len() < 14 * 48000 {
            x.extend_from_slice(&mono);
        }
        let x = high_pass(&x, 3000.0);
        let peak = nxs_analysis::peak(&x);
        let x: Vec<f32> = x.iter().map(|v| v * 0.5 / peak).collect();
        let hits = onsets(&x, 48000.0);
        print!(
            "loop {k} ({} hits): plain {:.1}",
            hits.len(),
            contrast(&x, &hits, 1.2, "Bands", PLAIN)
        );
        for (name, e) in DESIGNS {
            print!(", {name} {:.1}", contrast(&x, &hits, 1.2, "Bands", e));
        }
        // No order here: the plugin's own detector and the reference onsets don't
        // agree hit for hit on real loops (flams, open hats), so a struck-note order
        // measured against the reference onsets would test the onset finder.
        println!();
    }
}

fn render(x: &[f32], decay: f32, routing: &'static str, whiskers: f32, e: Experiment) -> Vec<f32> {
    let mut rig = Rig::with(&[
        ("Mix", Value::N(1.0)),
        ("Decay", Value::N(decay)),
        ("Routing", Value::C(routing)),
        ("Whiskers", Value::N(whiskers)),
    ]);
    rig.plugin.set_experiment(e);
    rig.mono(x)
}

/// Hits from 6 s on, once everything has settled.
fn late(hits: &[f64]) -> Vec<f64> {
    hits.iter()
        .copied()
        .filter(|&t| (6.0..13.8).contains(&t))
        .collect()
}

fn contrast(x: &[f32], hits: &[f64], decay: f32, routing: &'static str, e: Experiment) -> f64 {
    let y = render(x, decay, routing, 6.0, e);
    let notes = [57.0, 60.0, 64.0, 67.0, 69.0, 72.0].map(hz);
    pluck_contrast(&y, 48000.0, &notes, &late(hits)).median_db
}

/// The share of hits (%) whose struck note follows the previous hit's in the arp's
/// cycle: Up over the group the routing gives a hats-only loop.
fn order(x: &[f32], hits: &[f64], routing: &'static str, e: Experiment) -> f64 {
    let y = render(x, 1.2, routing, 4.0, e);
    let notes = [57.0, 60.0, 64.0, 67.0].map(hz);
    let c = pluck_contrast(&y, 48000.0, &notes, &late(hits));
    let cycle: Vec<usize> = match routing {
        "All" => vec![0, 1, 2, 3],
        _ => {
            let (start, len) = nxs_whiskers::group(2, 4);
            (start..start + len).collect()
        }
    };
    let next = |n: usize| {
        cycle
            .iter()
            .position(|&c| c == n)
            .map(|i| cycle[(i + 1) % cycle.len()])
    };
    let pairs = c.hits.windows(2).count().max(1);
    let good = c
        .hits
        .windows(2)
        .filter(|w| next(w[0].1) == Some(w[1].1))
        .count();
    100.0 * good as f64 / pairs as f64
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
