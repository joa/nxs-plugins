//! Renders the two listening-test takes, a stab and a pad, plus the exact MIDI of each,
//! so a hardware reference can be recorded playing the same notes:
//!
//! ```sh
//! cargo run --release -p nxs-sedere-di-gatto --example render
//! ```
//!
//! Writes to `target/sedere-di-gatto/renders/`: `stab.wav`, `pad.wav` (48 kHz, 32-bit
//! float stereo, Volume 0 dB, no normalisation) and `stab.mid`, `pad.mid` (120 BPM,
//! 480 ticks per quarter).

use nxs::{Audio, Host, Instrument, Plugin, Transport};
use nxs_sedere_di_gatto::SedereDiGatto;
use std::path::PathBuf;

// The same plugin.json reader the budget tests use, so a take plays exactly the preset
// the tests and the UI see.
#[path = "../tests/common/mod.rs"]
mod common;
use common::preset;

const RATE: f32 = 48000.0;
const BPM: f64 = 120.0;
const TRANSPORT: Transport = Transport {
    tempo_bpm: BPM,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

/// (start in quarter notes, length in quarter notes, key, velocity)
type Note = (f64, f64, u8, u8);

/// The stab: two bars of off-beat sixteenths, Cm7 then Abmaj7, preset "Milano 1983".
fn stab() -> Vec<Note> {
    let mut notes = Vec::new();
    let chords: [[u8; 4]; 2] = [[60, 63, 67, 70], [56, 60, 63, 67]];
    for (bar, chord) in chords.iter().enumerate() {
        for beat in 0..4 {
            let start = bar as f64 * 4.0 + beat as f64 + 0.5;
            for &key in chord {
                notes.push((start, 0.25, key, 110));
            }
        }
    }
    notes
}

/// The pad: four chords of one bar each, held, preset "Cosmic Chords".
fn pad() -> Vec<Note> {
    let chords: [&[u8]; 4] = [
        &[57, 60, 64, 71],
        &[53, 57, 60, 64],
        &[48, 55, 60, 64, 67],
        &[55, 59, 62, 69],
    ];
    let mut notes = Vec::new();
    for (bar, chord) in chords.iter().enumerate() {
        for &key in chord.iter() {
            notes.push((bar as f64 * 4.0, 3.9, key, 96));
        }
    }
    notes
}

fn render(values: &[f32], notes: &[Note], tail_seconds: f64) -> (Vec<f32>, Vec<f32>) {
    let samples_per_quarter = 60.0 / BPM * RATE as f64;
    let end = notes.iter().map(|n| n.0 + n.1).fold(0.0, f64::max) * samples_per_quarter
        + tail_seconds * RATE as f64;
    let mut events: Vec<(usize, bool, u8, u8)> = Vec::new();
    for &(start, length, key, velocity) in notes {
        events.push(((start * samples_per_quarter) as usize, true, key, velocity));
        events.push((
            ((start + length) * samples_per_quarter) as usize,
            false,
            key,
            0,
        ));
    }
    // Note-offs before note-ons at the same moment, as a sequencer sends them.
    events.sort_by_key(|e| (e.0, e.1));
    let mut plugin = SedereDiGatto::new(RATE, &Host::from_values(values, TRANSPORT));
    let frames = end as usize;
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    let silence = vec![0.0; 128];
    let mut pos = 0;
    let mut next = 0;
    while pos < frames {
        while next < events.len() && events[next].0 <= pos {
            let (_, on, key, velocity) = events[next];
            if on {
                plugin.note_on(key, velocity);
            } else {
                plugin.note_off(key);
            }
            next += 1;
        }
        // Blocks end at the next event, so every note lands on its sample.
        let until = events.get(next).map_or(frames, |e| e.0.min(frames));
        let n = (until - pos).clamp(1, 128);
        plugin.process(
            &Host::from_values(values, TRANSPORT),
            Audio {
                in_left: &silence[..n],
                in_right: &silence[..n],
                out_left: &mut left[pos..pos + n],
                out_right: &mut right[pos..pos + n],
            },
        );
        pos += n;
    }
    (left, right)
}

/// A format-0 Standard MIDI File of the notes.
fn midi(notes: &[Note]) -> Vec<u8> {
    const TICKS: f64 = 480.0;
    let mut events: Vec<(u32, u8, u8, u8)> = Vec::new();
    for &(start, length, key, velocity) in notes {
        events.push(((start * TICKS) as u32, 0x90, key, velocity));
        events.push((((start + length) * TICKS) as u32, 0x80, key, 64));
    }
    events.sort_by_key(|e| (e.0, e.1 == 0x90));
    let mut track = Vec::new();
    let tempo = (60_000_000.0 / BPM) as u32;
    track.extend_from_slice(&[0x00, 0xFF, 0x51, 0x03]);
    track.extend_from_slice(&tempo.to_be_bytes()[1..]);
    let mut previous = 0;
    for (tick, status, key, velocity) in events {
        let mut delta = tick - previous;
        previous = tick;
        let mut bytes = vec![(delta & 0x7F) as u8];
        delta >>= 7;
        while delta > 0 {
            bytes.insert(0, (delta & 0x7F) as u8 | 0x80);
            delta >>= 7;
        }
        track.extend(bytes);
        track.extend_from_slice(&[status, key, velocity]);
    }
    track.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    let mut file = b"MThd".to_vec();
    file.extend_from_slice(&[0, 0, 0, 6, 0, 0, 0, 1]);
    file.extend_from_slice(&(TICKS as u16).to_be_bytes());
    file.extend_from_slice(b"MTrk");
    file.extend_from_slice(&(track.len() as u32).to_be_bytes());
    file.extend(track);
    file
}

fn main() {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/sedere-di-gatto/renders");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, preset_name, notes, tail) in [
        ("stab", "Milano 1983", stab(), 1.5),
        ("pad", "Cosmic Chords", pad(), 4.0),
    ] {
        let (left, right) = render(&preset(preset_name), &notes, tail);
        let peak = left
            .iter()
            .chain(&right)
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        nxs_analysis::write_wav_stereo(dir.join(format!("{name}.wav")), &left, &right, RATE as u32)
            .unwrap();
        std::fs::write(dir.join(format!("{name}.mid")), midi(&notes)).unwrap();
        println!(
            "{name}: preset \"{preset_name}\", {:.2} s, peak {:.1} dBFS -> {}",
            left.len() as f32 / RATE,
            20.0 * peak.log10(),
            dir.join(format!("{name}.wav"))
                .canonicalize()
                .unwrap()
                .display()
        );
    }
}
