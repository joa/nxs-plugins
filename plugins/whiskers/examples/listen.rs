//! Renders for the listening note: the three local loops (sparse, dense, vocal)
//! through Whiskers and through plain filtering, written as WAVs outside the repo,
//! with the numbers the note quotes.
//!
//!   cargo run --release -p nxs-whiskers --example listen -- <folder of WAVs> <out folder>
//!
//! The loops are picked by role (`sparse`, `dense`, `vocal` given as file names on
//! the command line after the folders), so no file name is written in the repo.

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use nxs_analysis::pluck::{onsets, pluck_contrast};
use nxs_whiskers::Experiment;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (folder, out) = (&args[1], std::path::PathBuf::from(&args[2]));
    std::fs::create_dir_all(&out).unwrap();
    let roles = [
        ("sparse", &args[3], "Init"),
        ("dense", &args[4], "Init"),
        ("vocal", &args[5], "Vocal Halo"),
    ];
    for (role, file, preset) in roles {
        let (l, r, rate) =
            nxs_analysis::read_wav_stereo(std::path::Path::new(folder).join(file)).unwrap();
        assert_eq!(rate, 48000);
        // Loop to 16 s.
        let (mut xl, mut xr) = (Vec::new(), Vec::new());
        while xl.len() < 16 * 48000 {
            xl.extend_from_slice(&l);
            xr.extend_from_slice(&r);
        }
        let mono: Vec<f32> = xl.iter().zip(&xr).map(|(a, b)| 0.5 * (a + b)).collect();
        let hits: Vec<f64> = onsets(&mono, 48000.0)
            .into_iter()
            .filter(|&t| t > 4.0 && t < 15.8)
            .collect();
        for (name, experiment) in [
            ("whiskers", Experiment::default()),
            (
                "plain",
                Experiment {
                    plain: true,
                    choke: false,
                    band_gate: false,
                },
            ),
        ] {
            let mut rig = Rig::new(preset_values(preset));
            rig.plugin.set_experiment(experiment);
            // Wet alone for the measurement, and the preset's own mix to listen to.
            let mix = rig.values[id_of("Mix") as usize];
            rig.values[id_of("Mix") as usize] = 1.0;
            let (wl, wr) = rig.run(&xl, &xr);
            let mut rig = Rig::new(preset_values(preset));
            rig.plugin.set_experiment(experiment);
            rig.values[id_of("Mix") as usize] = mix;
            let (ml, mr) = rig.run(&xl, &xr);
            nxs_analysis::write_wav_stereo(
                out.join(format!("{role}-{name}-wet.wav")),
                &wl,
                &wr,
                48000,
            )
            .unwrap();
            nxs_analysis::write_wav_stereo(
                out.join(format!("{role}-{name}-mix.wav")),
                &ml,
                &mr,
                48000,
            )
            .unwrap();
            let wet: Vec<f32> = wl.iter().zip(&wr).map(|(a, b)| 0.5 * (a + b)).collect();
            let notes = whisker_notes(&rig.values);
            let c = pluck_contrast(&wet, 48000.0, &notes, &hits);
            let audible = c.hits.iter().filter(|h| h.0 >= 6.0).count();
            let changes = c.hits.windows(2).filter(|w| w[0].1 != w[1].1).count();
            println!(
                "{role:>6} {name:>8} ({preset}): {} hits, contrast {:.1} dB, {:.0} % of hits rise ≥ 6 dB, note changes at {:.0} % of hits, halo {:.1} dB",
                c.hits.len(),
                c.median_db,
                100.0 * audible as f64 / c.hits.len().max(1) as f64,
                100.0 * changes as f64 / (c.hits.len().max(2) - 1) as f64,
                halo(&mono[4 * 48000..], &wet[4 * 48000..])
            );
        }
    }
}

/// The halo measure of `tests/budgets.rs` (sustain_makes_a_halo…) on real audio: the
/// wet's mean level (dB) in 100 ms frames where the dry is within 20 dB of its
/// loudest (the voice) minus where it is more than 45 dB under (the gaps). A halo is
/// far apart; a smear rings on through the gaps.
fn halo(dry: &[f32], wet: &[f32]) -> f64 {
    let level = |x: &[f32]| -> Vec<f64> {
        x.chunks(4800)
            .map(|c| c.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / c.len() as f64)
            .collect()
    };
    let (d, w) = (level(dry), level(wet));
    let top = d.iter().cloned().fold(0.0, f64::max);
    let mean_db = |keep: &dyn Fn(f64) -> bool| {
        let v: Vec<f64> = d
            .iter()
            .zip(&w)
            .filter(|(a, _)| keep(**a))
            .map(|(_, b)| *b)
            .collect();
        10.0 * (v.iter().sum::<f64>() / v.len().max(1) as f64 + 1e-20).log10()
    };
    mean_db(&|a| a > top * 0.01) - mean_db(&|a| a < top * 3.2e-5)
}

/// A preset's values over the defaults.
fn preset_values(name: &str) -> Vec<f32> {
    let mut v = defaults();
    let m = manifest();
    let preset = m
        .get("presets")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .unwrap()
        .clone();
    for (param, value) in preset.get("values").entries() {
        v[id_of(param) as usize] = value.number() as f32;
    }
    v
}

/// The pitch-mode frequencies of the whiskers a Chord-mode setting plays.
fn whisker_notes(values: &[f32]) -> Vec<f64> {
    let root = values[id_of("Root") as usize] as i32;
    let octave = values[id_of("Octave") as usize] as i32;
    let count = values[id_of("Whiskers") as usize] as usize;
    let chord = values[id_of("Chord") as usize] as usize;
    nxs_whiskers::pitch::chord(12 * (octave + 1) + root, chord, count)
        .as_slice()
        .iter()
        .map(|&k| hz(k as f64))
        .collect()
}
