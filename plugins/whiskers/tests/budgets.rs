//! Whiskers' measured budgets: what the whiskers ring, measured from rendered audio
//! with `nxs-analysis` (each analyser validated on known signals in its own tests).
//!
//! Every number is printed and kept in target/budgets/ (`make test` lists them).

mod common;

use common::*;
use nxs_analysis::clicks::clicks;
use nxs_analysis::key::{NAMES, key};
use nxs_analysis::modes::{Band, cents, fit_modes};
use nxs_whiskers::materials::Material;

const MATERIALS: [&str; 4] = ["String", "Glass", "Wood", "Metal"];

/// Pitch error of every mode against note × the cited ratio: 0.5 cents.
const CENTS_BUDGET: f64 = 0.5;
/// Fitted T60 against the setting (pitch mode) and against Decay × the cited relative
/// decay (every other mode): 2 %.
const T60_BUDGET: f64 = 0.02;

/// One whisker on `key`, struck once by a click; the wet alone.
fn ring(material: &'static str, key: f32, decay: f32, seconds: f64) -> Vec<f32> {
    // Chord mode, Power chord, one whisker: the root. Octave 3 has C on key 48.
    let octave = ((key as i32) / 12 - 1) as f32;
    let root = (key as i32 % 12) as f32;
    let mut rig = Rig::with(&[
        ("Mix", Value::N(1.0)),
        ("Pitch Source", Value::C("Chord")),
        ("Chord", Value::C("Power")),
        ("Root", Value::N(root)),
        ("Octave", Value::N(octave)),
        ("Whiskers", Value::N(1.0)),
        ("Material", Value::C(material)),
        ("Decay", Value::N(decay)),
        ("Tone", Value::N(100.0)),
        ("Sustain", Value::N(0.0)),
    ]);
    rig.mono(&click(0.01, seconds, 0.5))
}

/// The bands to fit: modes within 2 % of each other (doublets) share a band. A band is
/// wide enough for its modes' own line width (a mode that decays in T60 is about
/// 2.2/T60 Hz wide), so a fast decay isn't clipped.
///
/// A doublet that doesn't beat even once before it has decayed (spacing × T60 < 1)
/// can't be told apart from one mode by any method: its lines overlap many times
/// over. It is fitted as one mode, at the pair's mean, to within half their spacing.
fn bands(modes: &[(f64, f64)]) -> Vec<(Band, Vec<usize>)> {
    let mut order: Vec<usize> = (0..modes.len()).collect();
    order.sort_by(|&a, &b| modes[a].0.total_cmp(&modes[b].0));
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in order {
        match groups.last_mut() {
            Some(g) if modes[i].0 < modes[*g.last().unwrap()].0 * 1.02 => g.push(i),
            _ => groups.push(vec![i]),
        }
    }
    groups
        .into_iter()
        .map(|g| {
            let lo = modes[g[0]].0;
            let hi = modes[*g.last().unwrap()].0;
            let shortest = g.iter().map(|&i| modes[i].1).fold(f64::INFINITY, f64::min);
            let line = 2.0 * 3.0 * std::f64::consts::LN_10 / (std::f64::consts::PI * shortest);
            let merged = g.len() > 1 && (hi - lo) * shortest < 1.0;
            let band = Band {
                center_hz: 0.5 * (lo + hi),
                half_width_hz: (0.5 * (hi - lo) + 0.006 * lo).max(4.0).max(line),
                count: if merged { 1 } else { g.len() },
            };
            (band, g)
        })
        .collect()
}

#[test]
fn every_mode_rings_at_its_cited_ratio_and_decay() {
    let mut lines = vec![format!(
        "Modes vs the cited tables (budgets: {CENTS_BUDGET} cents, T60 {:.0} %)",
        100.0 * T60_BUDGET
    )];
    for (m, name) in MATERIALS.iter().enumerate() {
        let material = Material::ALL[m];
        // A low and a middle note at Decay 1 s, and a high one at 8 s, where the
        // doublets ring long enough to beat apart.
        for (key, decay) in [(45.0f32, 1.0f64), (69.0, 1.0), (81.0, 8.0)] {
            let note = hz(key as f64);
            let table = material.modes_at(note);
            let modes: Vec<(f64, f64)> = table
                .as_slice()
                .iter()
                .map(|&(r, t)| (note * r, decay * t))
                .collect();
            let longest = modes.iter().fold(0.0f64, |a, m| a.max(m.1)).min(30.0);
            let seconds = (0.6 * longest).clamp(1.5, 6.0);
            let y = ring(name, key, decay as f32, seconds + 0.2);
            let groups = bands(&modes);
            // Each band over about its own decay, from 10 ms after the strike.
            let fits: Vec<_> = groups
                .iter()
                .map(|(band, members)| {
                    let t60 = members.iter().map(|&i| modes[i].1).fold(0.0f64, f64::max);
                    fit_modes(
                        &y,
                        48000.0,
                        &[*band],
                        0.021,
                        (2.0 * t60).clamp(0.3, seconds),
                    )
                    .remove(0)
                })
                .collect();
            let (mut worst_cents, mut worst_t60, mut merged) = (0.0f64, 0.0f64, 0);
            for ((band, members), fit) in groups.iter().zip(&fits) {
                assert_eq!(
                    fit.len(),
                    band.count,
                    "{name} {key}: band of {members:?} fitted {fit:?}"
                );
                if band.count < members.len() {
                    // An unresolvable doublet: one mode at the pair's mean.
                    merged += 1;
                    let half = cents(modes[members[1]].0, modes[members[0]].0).abs() / 2.0;
                    let off = cents(fit[0].hz, band.center_hz).abs();
                    assert!(
                        off <= half + CENTS_BUDGET,
                        "{name} {key}: merged doublet {off} cents off"
                    );
                    continue;
                }
                let mut want: Vec<(f64, f64)> = members.iter().map(|&i| modes[i]).collect();
                want.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (got, want) in fit.iter().zip(&want) {
                    if cents(got.hz, want.0).abs() > CENTS_BUDGET
                        || (got.t60 / want.1 - 1.0).abs() > T60_BUDGET
                    {
                        println!("{name} {key}: want {want:?}, got {got:?}");
                    }
                    worst_cents = worst_cents.max(cents(got.hz, want.0).abs());
                    worst_t60 = worst_t60.max((got.t60 / want.1 - 1.0).abs());
                }
            }
            lines.push(format!(
                "{name:>6} on {}{} at {decay} s: {} modes, worst pitch {worst_cents:.3} cents, worst T60 {:.2} %{}",
                NAMES[key as usize % 12],
                key as i32 / 12 - 1,
                modes.len(),
                100.0 * worst_t60,
                if merged > 0 { format!(" ({merged} doublet(s) too short to beat, checked at their mean)") } else { String::new() }
            ));
            assert!(
                worst_cents <= CENTS_BUDGET,
                "{name} {key}: {worst_cents} cents"
            );
            assert!(
                worst_t60 <= T60_BUDGET,
                "{name} {key}: T60 off by {worst_t60}"
            );
        }
    }
    report("modes", &lines);
}

#[test]
fn the_pitch_mode_decays_as_set_across_the_decay_range() {
    let mut lines = vec![format!(
        "Fitted T60 of the pitch mode vs Decay (String, A3; budget {:.0} %)",
        100.0 * T60_BUDGET
    )];
    for decay in [0.05f32, 0.2, 1.0, 4.0, 8.0] {
        // Fit over the first ~50 dB of the decay, in a band as wide as the line.
        let seconds = (0.8 * decay as f64).min(6.0);
        let y = ring("String", 57.0, decay, seconds + 0.1);
        let line = 2.0 * 3.0 * std::f64::consts::LN_10 / (std::f64::consts::PI * decay as f64);
        let fit = fit_modes(
            &y,
            48000.0,
            &[Band {
                center_hz: 220.0,
                half_width_hz: line.max(20.0),
                count: 1,
            }],
            0.012,
            seconds,
        );
        let t60 = fit[0][0].t60;
        let err = t60 / decay as f64 - 1.0;
        lines.push(format!(
            "Decay {decay:>4} s: fitted {t60:.3} s ({:+.2} %)",
            100.0 * err
        ));
        assert!(err.abs() <= T60_BUDGET, "Decay {decay}: {t60}");
    }
    report("t60", &lines);
}

/// The chord changes every half second while a dense loop plays, at the longest decay
/// and with every whisker: the worst case for ring-out and slot stealing.
#[test]
fn chord_changes_do_not_click() {
    const BUDGET_DB: f64 = 3.0;
    let mut lines = vec![format!(
        "Clicks at chord changes (budget: {BUDGET_DB} dB over the steady sound)"
    )];
    for (material, routing) in [
        ("String", "Bands"),
        ("Glass", "All"),
        ("Metal", "Bands"),
        ("Wood", "All"),
    ] {
        let mut rig = Rig::with(&[
            ("Mix", Value::N(1.0)),
            ("Material", Value::C(material)),
            ("Decay", Value::N(8.0)),
            ("Whiskers", Value::N(8.0)),
            ("Routing", Value::C(routing)),
            ("Chord", Value::C("Min9")),
            ("Sustain", Value::N(50.0)),
        ]);
        let (x, _) = hats(0.0625, 12.0, 0.5, 5);
        let mut y = Vec::new();
        // Roots that share no note: every change replaces the whole chord.
        let roots = [9.0, 3.0, 10.0, 4.0, 11.0, 5.0, 0.0, 6.0];
        for (k, chunk) in x.chunks(24000).enumerate() {
            rig.set("Root", Value::N(roots[k % roots.len()]));
            y.extend(rig.mono(chunk));
        }
        let switches: Vec<(f64, f64)> = (4..24)
            .map(|k| (k as f64 * 0.5 - 0.002, k as f64 * 0.5 + 0.02))
            .collect();
        let steady: Vec<(f64, f64)> = (4..24)
            .map(|k| (k as f64 * 0.5 + 0.1, k as f64 * 0.5 + 0.45))
            .collect();
        let c = clicks(&y, 48000.0, &switches, &steady);
        lines.push(format!(
            "{material:>6}, {routing}: {:+.1} dB at {:.2} s",
            c.excess_db, c.at
        ));
        assert!(
            c.excess_db <= BUDGET_DB,
            "{material}: {:.1} dB",
            c.excess_db
        );
    }
    report("clicks", &lines);
}

/// An independent key detector (Krumhansl–Schmuckler on audio) names the set key of a
/// rendered loop. Scale mode, every root, major and minor; wet only.
#[test]
fn a_key_detector_names_the_set_key() {
    let mut lines =
        vec!["Key detected on rendered loops (Scale mode, drums in, wet only)".to_string()];
    let x = drums(8.0, 0.8);
    for material in MATERIALS {
        let mut right = 0;
        let mut misses = Vec::new();
        for root in 0..12 {
            for (scale, minor) in [("Major", false), ("Minor", true)] {
                let mut rig = Rig::with(&[
                    ("Mix", Value::N(1.0)),
                    ("Pitch Source", Value::C("Scale")),
                    ("Scale", Value::C(scale)),
                    ("Root", Value::N(root as f32)),
                    ("Whiskers", Value::N(7.0)),
                    ("Routing", Value::C("All")),
                    ("Material", Value::C(material)),
                ]);
                let y = rig.mono(&x);
                let k = key(&y[48000..], 48000.0);
                if (k.tonic, k.minor) == (root, minor) {
                    right += 1;
                } else {
                    misses.push(format!("{} {scale} → {}", NAMES[root], k.name()));
                }
            }
        }
        lines.push(format!(
            "{material:>6}: {right}/24{}",
            if misses.is_empty() {
                String::new()
            } else {
                format!("; missed {}", misses.join(", "))
            }
        ));
    }
    report("key", &lines);
    // Asserted per material in docs/whiskers.md's terms: String, Glass and Wood carry
    // their key; Metal's measured bell partials (a tierce at +374 cents, a quint at
    // +887 cents) are reported, not asserted.
    for line in &lines[1..4] {
        assert!(line.contains(": 24/24"), "{line}");
    }
}
