//! The differential test (DESIGN.md §7.2): the same register logs through Caticom's
//! chip path and through a reference APU, blargg's Nes_Apu from Game_Music_Emu 0.6.4,
//! compared on the pitch and the level of every harmonic.
//!
//! `make apu-reference` regenerates the reference side:
//! 1. `write_logs` (ignored) writes the logs below to target/apu-reference/logs/;
//! 2. tools/apu-reference/run.mjs downloads the pinned reference source into target/,
//!    compiles it with clang++ and renders every log;
//! 3. `measure_reference` (ignored) measures the renders into tests/reference.json,
//!    which is committed. Nothing of the reference itself is.
//!
//! `make check` then only runs `caticom_matches_the_reference`, against the json.
//!
//! The reference mixes the channels linearly, with the NESdev wiki's linear weights.
//! So Caticom plays the logs with its Linear mixer (a departure in the plugin, the
//! like-for-like setting here). What this compares is everything before the mixer:
//! timers, duty sequences, the triangle, the noise register, the sweep and the 4-bit
//! levels. The non-linear mixer is checked against the wiki's formulas in
//! crates/dsp/src/apu.rs.
//!
//! Two differences are the reference's conventions, not the chip's, and are taken out
//! exactly before comparing:
//! - Its time base. Blip_Buffer turns CPU cycles into samples with a 16-bit
//!   fixed-point factor, round(48000 / 1789773 · 2¹⁶) = 1758 instead of 1757.62, so its
//!   sample clock runs 0.37 cents fast and every pitch reads that much low. The
//!   reference's pitches are scaled back by that exact factor. Caticom's pitch is also
//!   held to the period formula itself, f = f_CPU / (16·(t + 1)).
//! - Its output scale: every channel comes out at twice the wiki's linear weights
//!   (+6.02 dB). One gain is removed for the whole test, after checking it is that
//!   factor of 2; a wrong duty, volume or weight between channels still shows.
//! - Its band-limiting. Nes_Oscs.h renders the pulses with a `Blip_Synth` of
//!   `blip_good_quality` but the triangle and noise with `blip_med_quality`, whose
//!   response rises above about 7.5 kHz at 48 kHz (+0.4 dB at 8.1 kHz, the same in
//!   both channels at the same frequency). Triangle and noise harmonics are compared
//!   up to 7 kHz; the pulses' up to 10 kHz.
//!
//! Not covered here, because a steady harmonic comparison can't see them: the hardware
//! envelope, the length counter, and long-mode noise (no harmonic series). Their logic
//! has unit tests in crates/dsp/src/apu.rs, against the NESdev pages only.
//!
//! Tolerances, and why:
//! - Pitch within 0.1 cent. Equal periods make equal frequencies; one period step at
//!   A4 is about 6.8 cents, so any timer error shows by far.
//! - Every harmonic within 60 dB of the fundamental and below 10 kHz within ±0.3 dB.
//!   The smallest 4-bit volume step, 15 to 14, is 20·log10(15/14) = 0.60 dB; agreeing
//!   to half of that shows the same levels, duties and mixer weights.

mod common;

use common::{Json, parse, report};
use nxs_analysis::harmonics::partials;
use nxs_caticom::console::render_register_log;
use std::collections::BTreeMap;
use std::path::PathBuf;

const RATE: f32 = 48_000.0;
const SECONDS: f64 = 2.0;
/// The analysis starts here, after any sweep has settled.
const FROM: usize = 36_000;
const PITCH_CENTS: f64 = 0.1;
const LEVEL_DB: f64 = 0.3;
const RANGE_DB: f64 = 60.0;
const MAX_HZ: f64 = 10_000.0;
/// Where the reference's medium-quality synth (triangle, noise) is still flat.
const MAX_HZ_MEDIUM: f64 = 7_000.0;

/// Up to where a case's harmonics are compared.
fn limit(name: &str) -> f64 {
    if name.starts_with("triangle") || name.starts_with("noise") {
        MAX_HZ_MEDIUM
    } else {
        MAX_HZ
    }
}

type Log = Vec<(u64, u16, u8)>;

/// Power-up as both chips see it: the 4-step frame sequence, then the channels.
fn start(enable: u8) -> Log {
    vec![(0, 0x4017, 0x00), (0, 0x4015, enable)]
}

fn pulse(channel: u16, duty: u8, volume: u8, period: u16) -> Log {
    let base = 0x4000 + 4 * channel;
    let mut log = start(1 << channel);
    log.extend([
        (2, base, duty << 6 | 0x30 | volume),
        (2, base + 1, 0x08),
        (2, base + 2, (period & 0xFF) as u8),
        (2, base + 3, (period >> 8) as u8),
    ]);
    log
}

/// A pulse swept from `period`, the sweep stopped between two half frames (so a
/// few cycles of difference in when either chip clocks its frame counter can't change
/// how many steps it took).
fn swept(channel: u16, period: u16, sweep: u8) -> Log {
    let base = 0x4000 + 4 * channel;
    let mut log = pulse(channel, 2, 15, period);
    log.push((4, base + 1, sweep));
    log.push((127_000, base + 1, 0x08));
    log
}

/// The logs, all written for this test, and a guess at each one's pitch.
fn cases() -> Vec<(&'static str, Log, f64)> {
    let cpu = 1_789_773.0;
    let pulse_hz = |t: f64| cpu / (16.0 * (t + 1.0));
    let mut cases: Vec<(&'static str, Log, f64)> = vec![
        ("pulse1-duty0", pulse(0, 0, 15, 0x0FD), pulse_hz(253.0)),
        ("pulse1-duty1", pulse(0, 1, 15, 0x0FD), pulse_hz(253.0)),
        ("pulse1-duty2", pulse(0, 2, 15, 0x0FD), pulse_hz(253.0)),
        ("pulse1-duty3", pulse(0, 3, 15, 0x0FD), pulse_hz(253.0)),
        ("pulse1-volume8", pulse(0, 2, 8, 0x0FD), pulse_hz(253.0)),
        (
            "pulse2-duty1-period427",
            pulse(1, 1, 15, 0x1AB),
            pulse_hz(427.0),
        ),
        // The ends of the range: near the longest period, and a short one.
        (
            "pulse1-duty2-period2032",
            pulse(0, 2, 15, 0x7F0),
            pulse_hz(2032.0),
        ),
        (
            "pulse1-duty1-period32",
            pulse(0, 1, 15, 0x020),
            pulse_hz(32.0),
        ),
    ];
    let mut triangle = start(4);
    triangle.extend([(2, 0x4008, 0xFF), (2, 0x400A, 0xFD), (2, 0x400B, 0x00)]);
    cases.push(("triangle-period253", triangle, cpu / (32.0 * 254.0)));
    let mut high = start(4);
    high.extend([(2, 0x4008, 0xFF), (2, 0x400A, 0x30), (2, 0x400B, 0x00)]);
    cases.push(("triangle-period48", high, cpu / (32.0 * 49.0)));
    // Short ("metallic") noise is periodic: 93 steps of the register from power-up.
    let mut noise = start(8);
    noise.extend([
        (2, 0x400C, 0x30 | 15),
        (2, 0x400E, 0x80 | 8),
        (2, 0x400F, 0x00),
    ]);
    cases.push(("noise-short-period202", noise, cpu / (202.0 * 93.0)));
    for (index, name, period) in [
        (4u8, "noise-short-period64", 64.0),
        (10, "noise-short-period380", 380.0),
    ] {
        let mut noise = start(8);
        noise.extend([
            (2, 0x400C, 0x30 | 15),
            (2, 0x400E, 0x80 | index),
            (2, 0x400F, 0x00),
        ]);
        cases.push((name, noise, cpu / (period * 93.0)));
    }
    // Sweeps: up by t >> 4 on Pulse 1; down by t >> 2 on both, where Pulse 1 subtracts
    // one more (ones' complement) than Pulse 2 (two's).
    cases.push(("sweep-up-pulse1", swept(0, 0x100, 0x80 | 1 << 4 | 4), 0.0));
    cases.push((
        "sweep-down-pulse1",
        swept(0, 0x300, 0x80 | 1 << 4 | 0x08 | 2),
        0.0,
    ));
    cases.push((
        "sweep-down-pulse2",
        swept(1, 0x300, 0x80 | 1 << 4 | 0x08 | 2),
        0.0,
    ));
    cases
}

/// Pitch and harmonic levels (dB, the analyser's units) of a steady render.
fn measure(samples: &[f32], guess: f64) -> (f64, Vec<f64>) {
    let steady = &samples[FROM..];
    // Sweeps end where they end: find the pitch from the loudest low peak.
    let guess = if guess > 0.0 {
        guess
    } else {
        let s = nxs_analysis::harmonics::Spectrum::of(steady, RATE as f64);
        let top = (3000.0 / s.hz_per_bin) as usize;
        let k = (2..top)
            .max_by(|&a, &b| s.power[a].total_cmp(&s.power[b]))
            .unwrap();
        k as f64 * s.hz_per_bin
    };
    let (f0, list) = partials(steady, RATE as f64, guess, MAX_HZ);
    (
        f0,
        list.iter()
            .map(|p| 10.0 * p.power.max(1e-30).log10())
            .collect(),
    )
}

fn work() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/apu-reference")
}

#[test]
#[ignore = "run by `make apu-reference`"]
fn write_logs() {
    let dir = work().join("logs");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, log, _) in cases() {
        let text: String = log
            .iter()
            .map(|(t, a, v)| format!("{t} {a} {v}\n"))
            .collect();
        std::fs::write(dir.join(format!("{name}.txt")), text).unwrap();
    }
}

#[test]
#[ignore = "run by `make apu-reference`, after tools/apu-reference/run.mjs"]
fn measure_reference() {
    let mut json = String::from("{\n");
    let all = cases();
    for (i, (name, _, guess)) in all.iter().enumerate() {
        let bytes = std::fs::read(work().join("out").join(format!("{name}.f32"))).unwrap();
        let samples: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let (f0, levels) = measure(&samples, *guess);
        let list: Vec<String> = levels.iter().map(|l| format!("{l:.4}")).collect();
        json += &format!(
            "  \"{name}\": {{ \"f0\": {f0:.6}, \"levels\": [{}] }}{}\n",
            list.join(", "),
            if i + 1 < all.len() { "," } else { "" }
        );
    }
    json += "}\n";
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/reference.json");
    std::fs::write(path, json).unwrap();
}

#[test]
fn caticom_matches_the_reference() {
    let text = include_str!("reference.json");
    let reference: BTreeMap<String, Json> = match parse(text) {
        Json::Object(map) => map,
        _ => panic!("reference.json: not an object"),
    };
    let mut lines = vec![format!(
        "differential test against Nes_Apu (Game_Music_Emu 0.6.4), linear mixer: pitch within {PITCH_CENTS} ct, harmonics within ±{LEVEL_DB} dB (within {RANGE_DB} dB of the loudest; pulses below {MAX_HZ} Hz, triangle and noise below {MAX_HZ_MEDIUM} Hz)"
    )];
    // The reference's sample clock (see the module documentation).
    let ratio = RATE as f64 / 1_789_773.0;
    let factor = (ratio * 65_536.0 + 0.5).floor() / 65_536.0;
    let clock = factor / ratio;

    let mut failures = Vec::new();
    let mut measured = Vec::new();
    for (name, log, guess) in cases() {
        let entry = reference
            .get(name)
            .unwrap_or_else(|| panic!("{name}: not in reference.json (run make apu-reference)"));
        let theirs_f0 = entry.get("f0").number() * clock;
        let theirs: Vec<f64> = entry
            .get("levels")
            .list()
            .iter()
            .map(Json::number)
            .collect();
        let samples = render_register_log(&log, SECONDS, RATE, true);
        let (f0, ours) = measure(&samples, if guess > 0.0 { guess } else { theirs_f0 });
        measured.push((name, f0, theirs_f0, guess, ours, theirs));
    }
    // One gain for everything: the mean difference over every compared harmonic.
    let loudest = |levels: &[f64]| levels.iter().copied().fold(f64::MIN, f64::max);
    let differences: Vec<f64> = measured
        .iter()
        .flat_map(|(name, f0, _, _, ours, theirs)| {
            let top = loudest(theirs);
            let count = (limit(name) / f0) as usize;
            ours.iter()
                .zip(theirs.iter())
                .take(count)
                .filter(move |(_, b)| **b >= top - RANGE_DB)
                .map(|(a, b)| a - b)
        })
        .collect();
    let gain = differences.iter().sum::<f64>() / differences.len() as f64;
    lines.push(format!(
        "  reference output scale: {:+.3} dB (expected a factor of 2, +6.02 dB); its clock: {:+.3} ct",
        -gain,
        1200.0 * clock.log2()
    ));
    if (gain + 6.0206).abs() > 0.1 {
        failures.push(format!(
            "the reference's scale is {:+.3} dB, not a factor of 2",
            -gain
        ));
    }
    for (name, f0, theirs_f0, guess, ours, theirs) in &measured {
        let cents = 1200.0 * (f0 / theirs_f0).log2();
        if cents.abs() > PITCH_CENTS {
            failures.push(format!(
                "{name}: pitch {cents:+.3} ct against the reference"
            ));
        }
        // Where the log names the period, Caticom must hit the formula itself.
        let formula = if *guess > 0.0 {
            let c = 1200.0 * (f0 / guess).log2();
            if c.abs() > PITCH_CENTS {
                failures.push(format!(
                    "{name}: pitch {c:+.3} ct against the period formula"
                ));
            }
            format!(", {c:+.4} ct re formula")
        } else {
            String::new()
        };
        let top = loudest(theirs);
        let (mut worst, mut compared) = (0.0_f64, 0);
        for (k, (a, b)) in ours.iter().zip(theirs.iter()).enumerate() {
            if *b < top - RANGE_DB || (k + 1) as f64 * f0 > limit(name) {
                continue;
            }
            compared += 1;
            let d = a - b - gain;
            if d.abs() > worst.abs() {
                worst = d;
            }
            if d.abs() > LEVEL_DB {
                failures.push(format!("{name}: harmonic {} {d:+.2} dB", k + 1));
            }
        }
        lines.push(format!(
            "  {name}: f0 {f0:.3} Hz ({cents:+.4} ct re reference{formula}), {compared} harmonics, worst {worst:+.3} dB"
        ));
    }
    report("reference", &lines);
    assert!(failures.is_empty(), "{failures:#?}");
}
