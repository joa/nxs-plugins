//! Builds the blind vowel-identification listening test.
//!
//!   cargo run --release -p nxs-nyan-vocalist --example listening_test
//!
//! Writes `dist/listening-test/`:
//! - `clips/clip_01.wav` … `clip_30.wav`: the five vowels (AA EH EE OH OO) at C3, C4
//!   and C5, twice each, in a shuffled order (fixed seed, so the test is reproducible).
//!   Each clip is the plugin at its defaults (vibrato, jitter and breath on, as it
//!   ships), 1.2 s, 16-bit, normalised to the same loudness by the plugin itself.
//! - `../listening-test-key/answer-key.csv`: clip, vowel, note, in its own folder so
//!   the folder you hand to listeners never contains it.
//! - `README.md`: instructions to give each listener, with the response form.
//! - `responses-template.csv`: what each listener fills in.
//!
//! Score with `node plugins/nyan-vocalist/research/score-listening.mjs`.

use nxs::{Audio, Host, Instrument, Plugin, Transport};
use nxs_nyan_vocalist::{NyanVocalist, params};
use std::fs;
use std::path::Path;

const RATE: f32 = 48000.0;
const VOWELS: [(&str, &str, f32); 5] = [
    ("AA", "a as in father", 0.0),
    ("EH", "e as in bed", 1.0),
    ("EE", "ee as in see", 2.0),
    ("OH", "o as in a pure Italian o", 3.0),
    ("OO", "oo as in boot", 4.0),
];
const NOTES: [(&str, u8); 3] = [("C3", 48), ("C4", 60), ("C5", 72)];
const REPEATS: usize = 2;
const SEED: u32 = 20261130;

fn main() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/listening-test");
    fs::create_dir_all(out.join("clips")).expect("create dist/listening-test");

    let mut trials: Vec<(usize, usize)> = (0..REPEATS)
        .flat_map(|_| (0..VOWELS.len()).flat_map(|v| (0..NOTES.len()).map(move |n| (v, n))))
        .collect();
    shuffle(&mut trials, SEED);

    let mut key = String::from("clip,vowel,note\n");
    for (i, &(v, n)) in trials.iter().enumerate() {
        let name = format!("clip_{:02}", i + 1);
        let samples = render(VOWELS[v].2, NOTES[n].1);
        write_wav16(&out.join("clips").join(format!("{name}.wav")), &samples);
        key.push_str(&format!("{name},{},{}\n", VOWELS[v].0, NOTES[n].0));
    }
    let key_dir = out.with_file_name("listening-test-key");
    fs::create_dir_all(&key_dir).unwrap();
    fs::write(key_dir.join("answer-key.csv"), key).unwrap();

    let mut template = String::from("clip,heard\n");
    for i in 0..trials.len() {
        template.push_str(&format!("clip_{:02},\n", i + 1));
    }
    fs::write(out.join("responses-template.csv"), template).unwrap();

    let choices: Vec<String> = VOWELS
        .iter()
        .map(|(c, d, _)| format!("- **{c}**: {d}"))
        .collect();
    fs::write(
        out.join("README.md"),
        format!(
            "# Which vowel do you hear?\n\n\
             You'll hear {n} short sung notes, one per file in `clips/`. For each, write the vowel\n\
             you hear in `responses-template.csv` (save it with your name), using one of:\n\n\
             {choices}\n\n\
             - Listen on headphones, at a comfortable level, in a quiet room.\n\
             - Play each clip as often as you like, in order, and don't go back to change an answer.\n\
             - If you can't tell, write your best guess; don't leave blanks.\n\
             - It takes about five minutes.\n",
            n = trials.len(),
            choices = choices.join("\n")
        ),
    )
    .unwrap();
    println!(
        "wrote {} clips, the answer key and instructions to {}",
        trials.len(),
        out.display()
    );
}

/// The plugin at its defaults, one note, rendered like the host would.
fn render(phoneme: f32, key: u8) -> Vec<f32> {
    let mut values = defaults();
    values[params::PHONEME as usize] = phoneme;
    let transport = Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24000.0,
        position_quarters: None,
    };
    let mut plugin = NyanVocalist::new(RATE, &Host::from_values(&values, transport));
    plugin.note_on(key, 100);
    let mut out = Vec::new();
    let silence = [0.0; 512];
    let (mut l, mut r) = ([0.0; 512], [0.0; 512]);
    let total = (1.2 * RATE) as usize;
    while out.len() < total {
        if out.len() >= (0.9 * RATE) as usize && out.len() < (0.9 * RATE) as usize + 512 {
            plugin.note_off(key);
        }
        let host = Host::from_values(&values, transport);
        plugin.process(
            &host,
            Audio {
                in_left: &silence,
                in_right: &silence,
                out_left: &mut l,
                out_right: &mut r,
            },
        );
        out.extend_from_slice(&l);
    }
    out.truncate(total);
    out
}

/// plugin.json's defaults as plain values by id (envelope included).
fn defaults() -> Vec<f32> {
    let json = include_str!("../plugin.json");
    let mut values = vec![0.0; NyanVocalist::NUM_PARAMS as usize];
    for chunk in json.split("\"id\":").skip(1) {
        let id: usize = chunk.split(',').next().unwrap().trim().parse().unwrap();
        let default = chunk.split("\"default\":").nth(1).unwrap();
        values[id] = default
            .split([',', '}'])
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
    }
    let env = params::ENVELOPE as usize;
    values[env..env + 5].copy_from_slice(&[0.03, 0.2, 0.9, 0.25, 0.0]);
    values
}

/// Fisher–Yates with a small deterministic generator.
fn shuffle<T>(items: &mut [T], seed: u32) {
    let mut state = seed;
    for i in (1..items.len()).rev() {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let j = (state >> 8) as usize % (i + 1);
        items.swap(i, j);
    }
}

fn write_wav16(path: &Path, samples: &[f32]) {
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    let data = (samples.len() * 2) as u32;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 1] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(&(RATE as u32).to_le_bytes());
    bytes.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    for v in [2u16, 16] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}
