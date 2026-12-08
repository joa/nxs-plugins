//! The onset detector through an MP3 round trip: the validation scenes of
//! `onsets::reference` (clicks, noise bursts, kicks and metal hits over a noise-and-chord
//! background, singles and rolls down to 12 ms) are encoded with ffmpeg's LAME at
//! 128 and 320 kb/s, decoded, and detected again. Music in the local source is MP3,
//! so this is the floor the rhythm statistics stand on.
//!
//!   cargo run --release -p nxs-analysis --example onsets_validate -- <scratch dir>
//!
//! Needs `ffmpeg` on the path. Prints, per kind of hit and bit rate: found, missed,
//! extra, the bias and the spread around it.

use nxs_analysis::lag::lag;
use nxs_analysis::onsets::reference::{ALL, scene};
use nxs_analysis::onsets::{OnsetSettings, match_onsets, onsets};
use nxs_analysis::{read_wav, write_wav};
use std::path::PathBuf;
use std::process::Command;

const RATE: f64 = 48000.0;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn report(label: &str, x: &[f32], truth: &[f64]) {
    let found: Vec<f64> = onsets(x, RATE, &OnsetSettings::default())
        .iter()
        .map(|o| o.time)
        .collect();
    let m = match_onsets(truth, &found, 0.005);
    let bias = median(m.errors.clone());
    let dev: Vec<f64> = m.errors.iter().map(|e| (e - bias).abs()).collect();
    let worst = dev.iter().fold(0.0f64, |w, d| w.max(*d));
    println!(
        "{label:<22} found {:>2}/{}  missed {}  extra {}  bias {:+.3} ms  median |dev| {:.3} ms  worst {:.3} ms",
        m.errors.len(),
        truth.len(),
        m.missed,
        m.extra,
        bias * 1e3,
        median(dev.clone()) * 1e3,
        worst * 1e3
    );
}

fn main() {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: onsets_validate <scratch dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    for hit in ALL {
        let (x, truth) = scene(hit, 3);
        report(&format!("{hit:?} wav"), &x, &truth);
        let wav = dir.join(format!("{hit:?}.wav"));
        write_wav(&wav, &x, RATE as u32).unwrap();
        for kbps in [128, 320] {
            let mp3 = dir.join(format!("{hit:?}-{kbps}.mp3"));
            let back = dir.join(format!("{hit:?}-{kbps}.wav"));
            let run = |args: &[&str]| {
                let ok = Command::new("ffmpeg")
                    .args(["-v", "error", "-y"])
                    .args(args)
                    .status()
                    .expect("ffmpeg");
                assert!(ok.success());
            };
            run(&[
                "-i",
                wav.to_str().unwrap(),
                "-c:a",
                "libmp3lame",
                "-b:a",
                &format!("{kbps}k"),
                mp3.to_str().unwrap(),
            ]);
            run(&[
                "-i",
                mp3.to_str().unwrap(),
                "-ac",
                "1",
                "-ar",
                "48000",
                "-c:a",
                "pcm_f32le",
                back.to_str().unwrap(),
            ]);
            let (y, _) = read_wav(&back).unwrap();
            // The decoder should remove the encoder's delay; check, and say so.
            let l = lag(&x[..48000 * 4], &y[..48000 * 4], 4096);
            let shift = l.samples;
            let aligned: Vec<f32> = if shift >= 0 {
                y[shift as usize..].to_vec()
            } else {
                let mut v = vec![0.0; (-shift) as usize];
                v.extend_from_slice(&y);
                v
            };
            report(
                &format!("{hit:?} mp3 {kbps} (lag {shift})"),
                &aligned,
                &truth,
            );
        }
    }
}
