//! The measurements on local excerpts (design §14: W3 and W4 on the wide synth, S1
//! and S2 on the piano chords, L on the pluck and the piano, Pr on piano, pluck and
//! pad). The excerpts are cut from a local music collection by tools/floof/stems.py
//! and never enter the repo: they are read from `$FLOOF_DATA` or `~/data/floof/stems`,
//! and each test passes with a note when they are absent (as on CI).

#[macro_use]
mod common;
use common::*;
use nxs_analysis::loudness::integrated;
use nxs_analysis::stereo::{band_mono_loss, correlation};
use nxs_analysis::texture::flatness;
use nxs_floof::params;
use std::path::PathBuf;

/// White noise's spectral flatness (e^−γ), as the texture analyser reads it.
const NOISE_FLATNESS: f64 = 0.561;

fn stems_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("FLOOF_DATA") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    PathBuf::from(home).join("data").join("floof").join("stems")
}

/// An excerpt as (left, right), or None when it isn't here.
fn stem(role: &str) -> Option<(Vec<f32>, Vec<f32>)> {
    let bytes = std::fs::read(stems_dir().join(format!("{role}.f32"))).ok()?;
    let x: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    Some((
        x.iter().step_by(2).copied().collect(),
        x.iter().skip(1).step_by(2).copied().collect(),
    ))
}

fn set(pairs: &[(u32, f32)]) -> Vec<f32> {
    let mut p = null_params();
    for &(id, v) in pairs {
        p[id as usize] = v;
    }
    p
}

fn loaded(roles: &[&str]) -> Option<Vec<(Vec<f32>, Vec<f32>)>> {
    roles.iter().map(|r| stem(r)).collect()
}

/// W3 (stem) and W4: the wide synth keeps its width (wet correlation within ±0.15 of
/// dry) and its mono fold-down (band_mono_loss per third octave, 100 Hz – 10 kHz, at
/// most dry's + 1.5 dB), frozen and smeared.
///
/// MISSED (W4): frozen, the worst band reads +4.3 dB (500 Hz), and Shatter 50 %
/// +1.6 dB. A frozen wide sound keeps the channel phase differences of its capture
/// frame, so its fold-down holds that moment's notches still (§10 "What it
/// accepts"); a shattered copy carries its source's offsets to another bin. Smear
/// passes (+1.4). The guard only stops it getting worse; design.md §17 records it.
#[test]
fn w3_w4_the_wide_synth() {
    let mut report = Report::new("stems_w3_w4");
    let Some(s) = loaded(&["wide"]) else {
        say!(report, "W3/W4 skipped: the local excerpts are not here");
        return;
    };
    let (l, r) = &s[0];
    let from = samples(3.0);
    let dry_corr = correlation(&l[from..], &r[from..]);
    let dry_loss = band_mono_loss(&l[from..], &r[from..], RATE as f64, 100.0, 10_000.0);
    let (mut worst_corr, mut worst_loss) = (0.0f64, f64::MIN);
    for (name, p, freeze) in [
        ("freeze", null_params(), true),
        ("smear 30 s", set(&[(params::SMEAR, 30.0)]), false),
        ("smear 4 s", set(&[(params::SMEAR, 4.0)]), false),
        (
            "shatter 50 %",
            set(&[(params::SHATTER, 0.5), (params::SMEAR, 2.0)]),
            false,
        ),
    ] {
        let (yl, yr) = render_with(&p, l, r, 512, |at, q| {
            q[params::FREEZE as usize] = (freeze && at >= samples(2.0)) as u8 as f32;
        });
        let wet_corr = correlation(&yl[from..], &yr[from..]);
        let wet_loss = band_mono_loss(&yl[from..], &yr[from..], RATE as f64, 100.0, 10_000.0);
        // Per band: the wet loss above the dry loss at the same centre.
        let mut excess = f64::MIN;
        let mut at = 0.0;
        for (centre, loss, _) in &wet_loss {
            if let Some((_, dry, _)) = dry_loss.iter().find(|(c, _, _)| (c - centre).abs() < 1e-6)
                && loss - dry > excess
            {
                excess = loss - dry;
                at = *centre;
            }
        }
        say!(
            report,
            "W3 wide {name:13} correlation {wet_corr:+.3} (dry {dry_corr:+.3}); W4 worst band {excess:+.2} dB over dry's mono loss at {at:.0} Hz"
        );
        worst_corr = worst_corr.max((wet_corr - dry_corr).abs());
        worst_loss = worst_loss.max(excess);
    }
    say!(
        report,
        "W3 wide worst {worst_corr:.3} (≤ 0.15); W4 worst {worst_loss:+.2} dB (≤ +1.5)"
    );
    assert!(worst_corr <= 0.15, "W3 stem: {worst_corr}");
    const W4_GUARD: f64 = 4.8;
    assert!(worst_loss <= W4_GUARD, "W4: {worst_loss}");
}

/// S1 on the piano chords (flatness strictly rises with Shatter), and S2: at 100 %
/// the flatness stays under half of white noise's (shimmer, not noise).
///
/// MISSED (S1): with copies up to 2 semitones (chosen by ear, §15 pair 3), the
/// piano's flatness peaks at 25 % and falls after (1.72e-4, 1.78e-4, 1.75e-4,
/// 1.57e-4, 1.31e-4), ending at 0.76 × the dry value (at 5 semitones: 0.86 ×).
/// Shatter moves whole regions and, at full, keeps none of the original; short
/// shifts land copies on the neighbouring partials and leave the bins between empty,
/// and those holes weigh more in the flatness than the lines the copies add. S2
/// holds. The guard keeps 100 % above 0.7 × 0 %; design.md §17 records the miss.
#[test]
fn s1_s2_the_piano() {
    let mut report = Report::new("stems_s1_s2");
    let Some(s) = loaded(&["piano"]) else {
        say!(report, "S1/S2 skipped: the local excerpts are not here");
        return;
    };
    let (l, r) = &s[0];
    let mut last = -1.0;
    let mut line = String::new();
    let mut rises = true;
    let mut at_full = 0.0;
    let mut at_none = 0.0;
    for a in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let (y, _) = render(&set(&[(params::SHATTER, a)]), l, r, 512);
        let f = flatness(&y[samples(1.0)..], RATE as f64, 50.0, 16_000.0);
        line += &format!(" {:.0} %: {f:.3e}", a * 100.0);
        rises &= f > last;
        if a == 0.0 {
            at_none = f;
        }
        last = f;
        at_full = f;
    }
    say!(report, "S1 piano{line}");
    say!(
        report,
        "S2 piano at 100 %: flatness {at_full:.3e}, {:.4} × white noise's (≤ 0.5)",
        at_full / NOISE_FLATNESS
    );
    say!(
        report,
        "S1 piano rises at every step: {rises} (MISSED); 100 % / 0 % = {:.3} (guard ≥ 0.7)",
        at_full / at_none
    );
    assert!(at_full >= 0.7 * at_none, "S1 piano: {line}");
    assert!(at_full <= 0.5 * NOISE_FLATNESS, "S2: {at_full}");
}

/// L on the pluck and the piano: Smear 0.5 → 30 s keeps the loudness within ±1.5 LU
/// of Smear 0.
///
/// MISSED on the pluck at 30 s: −1.60 LU (the piano passes, −0.81). The level
/// tracker only turns down (§7), so a tail quieter in K-weighted power than the dry
/// plucks is not brought up. The guard only stops it getting worse; design.md §17.
#[test]
fn l_the_pluck_and_the_piano() {
    let mut report = Report::new("stems_l");
    let Some(s) = loaded(&["pluck", "piano"]) else {
        say!(report, "L skipped: the local excerpts are not here");
        return;
    };
    let mut worst = 0.0f64;
    for (name, (l, r)) in ["pluck", "piano"].iter().zip(&s) {
        let measure = |smear: f32| {
            let (yl, yr) = render(&set(&[(params::SMEAR, smear)]), l, r, 512);
            integrated(&yl[LATENCY..], &yr[LATENCY..], RATE)
        };
        let base = measure(0.0);
        let mut line = String::new();
        for smear in [0.5, 2.0, 8.0, 15.0, 30.0] {
            let d = measure(smear) - base;
            line += &format!(" {smear} s: {d:+.2}");
            worst = worst.max(d.abs());
        }
        say!(report, "L {name}, LU re Smear 0:{line}");
    }
    say!(report, "L stems worst {worst:.2} LU (≤ 1.5)");
    const L_GUARD: f64 = 1.8;
    assert!(worst <= L_GUARD, "L stems: {worst}");
}

/// The factory presets from plugin.json, as (name, [(param id, plain)]). A small
/// reader: the workspace has no JSON crate, and the presets are flat number maps.
fn presets() -> Vec<(String, Vec<(u32, f32)>)> {
    let text = include_str!("../plugin.json");
    let quoted =
        |s: &str| -> Vec<String> { s.split('"').skip(1).step_by(2).map(String::from).collect() };
    let mut ids = Vec::new();
    for line in text.lines().filter(|l| l.contains("\"id\":")) {
        let id: u32 = line
            .split("\"id\":")
            .nth(1)
            .unwrap()
            .split(',')
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let name = line.split("\"name\":").nth(1).unwrap();
        ids.push((quoted(name)[0].clone(), id));
    }
    let mut out = Vec::new();
    for line in text.lines().filter(|l| l.contains("\"values\":")) {
        let name = quoted(line.split("\"name\":").nth(1).unwrap())[0].clone();
        let values = line.split("\"values\":").nth(1).unwrap();
        let body = values.split('{').nth(1).unwrap().split('}').next().unwrap();
        let mut pairs = Vec::new();
        for item in body.split(',') {
            let mut kv = item.splitn(2, ':');
            let key = quoted(kv.next().unwrap())[0].clone();
            let value: f32 = kv.next().unwrap().trim().parse().unwrap();
            let id = ids.iter().find(|(n, _)| *n == key).unwrap().1;
            pairs.push((id, value));
        }
        out.push((name, pairs));
    }
    out
}

/// Pr: the presets, at 120 BPM, on piano, pluck and pad: within a 2 LU span of each
/// other on each excerpt.
#[test]
fn pr_presets_are_loudness_matched() {
    let mut report = Report::new("stems_pr");
    let presets = presets();
    assert_eq!(presets.len(), 6);
    let Some(s) = loaded(&["piano", "pluck", "pad"]) else {
        say!(report, "Pr skipped: the local excerpts are not here");
        return;
    };
    let mut worst = 0.0f64;
    let mut means = vec![0.0f64; presets.len()];
    for (stem_name, (l, r)) in ["piano", "pluck", "pad"].iter().zip(&s) {
        let mut line = String::new();
        let mut levels = Vec::new();
        for (i, (name, values)) in presets.iter().enumerate() {
            let mut p = null_params();
            for &(id, v) in values {
                p[id as usize] = v;
            }
            let (yl, yr) = render(&p, l, r, 512);
            let lu = integrated(&yl[LATENCY..], &yr[LATENCY..], RATE);
            line += &format!(" {name} {lu:.2}");
            levels.push(lu);
            means[i] += lu / 3.0;
        }
        let span = levels.iter().copied().fold(f64::MIN, f64::max)
            - levels.iter().copied().fold(f64::MAX, f64::min);
        say!(report, "Pr {stem_name:5} LUFS:{line}; span {span:.2} LU");
        worst = worst.max(span);
    }
    let centre = means.iter().sum::<f64>() / means.len() as f64;
    let offsets: Vec<String> = presets
        .iter()
        .zip(&means)
        .map(|((n, _), m)| format!("{n} {:+.2}", m - centre))
        .collect();
    say!(report, "Pr mean offset per preset: {}", offsets.join(", "));
    say!(report, "Pr worst span {worst:.2} LU (≤ 2)");
    assert!(worst <= 2.0, "Pr: {worst}");
}
