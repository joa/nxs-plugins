//! Runs the plugin over a decoded track and prints where it lands, for
//! `tools/schroedinger/parity.py` (docs/schroedinger.md §4).
//!
//!     cargo run --release -p nxs-schroedinger --example landings -- \
//!         <raw f32le stereo> <rate> <bpm> <first downbeat, s> [appetite] [memory choice]
//!
//! The transport is a constant grid through the track's first downbeat (song position
//! 0 there), as a producer who set the project tempo to the track would have. Prints
//! one line: the landing beats (song index), space-separated.

use nxs::{Audio, Host, Plugin, Transport};
use nxs_schroedinger::{Schroedinger, params};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let raw = std::fs::read(&args[1]).expect("audio");
    let rate: f32 = args[2].parse().unwrap();
    let bpm: f64 = args[3].parse().unwrap();
    let first: f64 = args[4].parse().unwrap();
    let samples: Vec<f32> = raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let frames = samples.len() / 2;
    let left: Vec<f32> = (0..frames).map(|i| samples[2 * i]).collect();
    let right: Vec<f32> = (0..frames).map(|i| samples[2 * i + 1]).collect();

    let mut values = vec![0.0f32; params::CHORUS_DEPTH as usize + 1];
    values[params::APPETITE as usize] = args.get(5).map_or(4.0, |a| a.parse().unwrap());
    values[params::MEMORY as usize] = args.get(6).map_or(1.0, |a| a.parse().unwrap());
    values[params::BEATS_PER_BAR as usize] = 4.0;
    values[params::SIDECHAIN as usize] = 1.0;
    values[params::STUTTER as usize] = 1.0;
    values[params::TAPE as usize] = 1.0;
    values[params::SPRINT as usize] = 1.0;
    values[params::MIX as usize] = 1.0;
    let spq = rate as f64 * 60.0 / bpm;
    let transport = |at: usize| Transport {
        tempo_bpm: bpm,
        samples_per_quarter: spq,
        position_quarters: Some((at as f64 / rate as f64 - first) * bpm / 60.0),
    };
    let mut plugin = Schroedinger::new(rate, &Host::from_values(&values, transport(0)));
    let (mut out_left, mut out_right) = (vec![0.0f32; 128], vec![0.0f32; 128]);
    let mut at = 0;
    while at < frames {
        let n = 128.min(frames - at);
        let host = Host::from_values(&values, transport(at));
        plugin.process(
            &host,
            Audio {
                in_left: &left[at..at + n],
                in_right: &right[at..at + n],
                out_left: &mut out_left[..n],
                out_right: &mut out_right[..n],
            },
        );
        at += n;
    }
    let line: Vec<String> = plugin.landings().iter().map(|b| b.to_string()).collect();
    println!("{}", line.join(" "));
}
