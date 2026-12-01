//! Where the loudness trim settles on different loops (Mix 100 %): the pluck energy
//! (`PLUCK_SECONDS`) is calibrated so that it sits near 0 dB.
//!
//!   cargo run --release -p nxs-whiskers --example calibrate [-- <folder of WAVs>]

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;

fn settle(x: &[f32], decay: f32) -> f32 {
    let mut rig = Rig::with(&[("Mix", Value::N(1.0)), ("Decay", Value::N(decay))]);
    let mut looped = Vec::new();
    while looped.len() < 24 * 48000 {
        looped.extend_from_slice(x);
    }
    rig.mono(&looped);
    rig.plugin.trim_db()
}

fn main() {
    let mut loops: Vec<(String, Vec<f32>)> = vec![
        ("synthetic drums".into(), drums(4.0, 0.8)),
        ("synthetic 16th hats".into(), hats(0.125, 4.0, 0.5, 3).0),
        ("one hit a bar".into(), {
            let mut x = vec![0.0f32; 96000];
            let hit = drums(0.25, 0.8);
            x[..hit.len()].copy_from_slice(&hit);
            x
        }),
    ];
    if let Some(folder) = std::env::args().nth(1) {
        let mut files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        for (k, path) in files.iter().enumerate() {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let kind = name.split('-').next().unwrap_or("").to_string();
            if !["drums", "vocal", "foley"].contains(&kind.as_str()) {
                continue;
            }
            let (l, r, _) = nxs_analysis::read_wav_stereo(path).unwrap();
            loops.push((
                format!("local {kind} {k}"),
                l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect(),
            ));
        }
    }
    for (name, x) in &loops {
        println!(
            "{name:>22}: trim {:+.1} dB (decay 0.3 s), {:+.1} dB (1.2 s), {:+.1} dB (4 s)",
            settle(x, 0.3),
            settle(x, 1.2),
            settle(x, 4.0)
        );
    }
}
