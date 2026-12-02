//! Phase 3: measured proof that Nyan Vocalist sings well. Each test renders part of the
//! fixed test script natively, writes it to `target/nyan-vocalist/*.wav` for
//! listening, and asserts a measurement against a stated threshold.
//!
//! | Claim                                   | Threshold                                     |
//! |-----------------------------------------|-----------------------------------------------|
//! | formants match the table, every pitch   | filters: F1–F4 within 1 %; response peaks F1–F3 within 2 %; audio (inverse-filtered) F1–F3 within 5 % at C3/C4 |
//! | no aliasing at the top note (C6)        | folded partials ≤ −80 dB re the harmonics, at 44.1 and 48 kHz |
//! | no clicks in switches and glides        | high band never more than 1 dB above the steady sound |
//! | never NaN or infinity                   | any block size 1–4096, 44.1/48/96 kHz, any params |
//! | CPU                                     | asserted on the packed wasm in `test.mjs`; printed here |
//!
//! The targets are the published values in `crates/dsp/data/vocal/targets.csv`; the tests read the file,
//! so they follow any change to it.

mod common;
use common::*;

use nxs_analysis::clicks::{click_excess, high_band_frames, steady_level};
use nxs_analysis::{aliasing, rms};
use nxs_dsp::glottal::GlottalTables;
use nxs_nyan_vocalist::params;
use nxs_nyan_vocalist::phonemes::{PITCH_NAMES, Phoneme, Row, TABLE_PITCHES, Targets, track_f0};

const PITCHES: [u8; 3] = [C3, C4, C5];

/// The phoneme and the moment to look at for each table row.
fn probe(row: Row) -> (&'static str, f32) {
    match row {
        // Diphthongs hold their first target for the first 84 ms, and are at their
        // second after 280 ms.
        Row::AyStart => ("AY", 0.04),
        Row::AyEnd => ("AY", 0.8),
        Row::OyStart => ("OY", 0.04),
        Row::OyEnd => ("OY", 0.8),
        _ => (
            Phoneme::ALL
                .iter()
                .find(|p| p.rows().0 == row)
                .unwrap()
                .code(),
            0.8,
        ),
    }
}

/// The table's F1..F4 at a table pitch, with the documented F1 rule applied.
fn expected(targets: &Targets, row: Row, pitch: usize) -> ([f32; 4], [f32; 4]) {
    let e = targets.entry(row, pitch);
    let mut f = e.formants;
    f[0] = track_f0(f[0], TABLE_PITCHES[pitch]);
    (f, e.bandwidths)
}

fn is_nasal(row: Row) -> bool {
    matches!(row, Row::MM | Row::NN)
}

#[test]
fn formants_match_the_table_at_every_test_pitch() {
    let targets = Targets::builtin();
    let mut failures = Vec::new();
    for row in Row::ALL {
        let (code, at) = probe(row);
        for (p, &key) in PITCHES.iter().enumerate() {
            let mut rig = Rig::new(clean());
            rig.phoneme(code);
            rig.on(key, 100);
            rig.render(at);
            let setting = *rig.plugin.voice(0).setting();
            let (want_f, want_b) = expected(&targets, row, p);
            let label = format!("{} at {}", row.name(), PITCH_NAMES[p]);

            // 1. What the filters are set to.
            for k in 0..4 {
                let f_err = setting.formants[k] / want_f[k] - 1.0;
                let b_err = setting.bandwidths[k] / want_b[k] - 1.0;
                if f_err.abs() > 0.01 || b_err.abs() > 0.01 {
                    failures.push(format!(
                        "{label}: F{} {:.0}/{:.0} B{} {:.0}/{:.0}",
                        k + 1,
                        setting.formants[k],
                        want_f[k],
                        k + 1,
                        setting.bandwidths[k],
                        want_b[k]
                    ));
                }
            }

            // 2. What the filters actually do: the response of the plugin's own tract
            //    must peak at each formant. (Nasals: F1 sits beside the nasal zero and
            //    its peak moves; F2 and F3 are checked.)
            let (db, bin) = tract_response_db(&setting);
            let peaks = response_peaks(&db, bin, 5800.0);
            let first = if is_nasal(row) { 1 } else { 0 };
            for (k, &pole) in want_f.iter().enumerate().take(3).skip(first) {
                // A two-pole low-pass peaks below its pole frequency, at F·√(1 − k²/2)
                // with k = B/F: 2.6 % low for VV's broad F1, negligible elsewhere.
                let damping = want_b[k] / pole;
                let want = pole * (1.0 - damping * damping / 2.0).max(0.0).sqrt();
                let nearest = peaks.iter().map(|p| p.frequency).min_by(|a, b| {
                    (a / want as f64 - 1.0)
                        .abs()
                        .total_cmp(&(b / want as f64 - 1.0).abs())
                });
                let error = nearest.map_or(1.0, |f| f / want as f64 - 1.0);
                if error.abs() > 0.02 {
                    failures.push(format!(
                        "{label}: response peak for F{} at {:?}, want {want:.0}",
                        k + 1,
                        nearest.map(|f| f.round())
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The audible path, end to end: render each vowel, divide the known source out of its
/// harmonics, and fit five formants (at the band edge, 5000 to 6000 Hz, whose fit best
/// reproduces the harmonics; see `best_tract_formants`). Valid where the harmonics resolve the
/// formants: at C3 and C4, and only for formants more than 450 Hz from their
/// neighbours (closer ones merge in the fit). The tolerance, 5 %, is the fit's own
/// worst error here: OH at C4 has F1 32 Hz from the second harmonic, so the fit sees
/// little of that resonance and reads it 4.3 % low. C5 is covered by the filter test.
#[test]
fn audio_formants_match_the_table_at_c3_and_c4() {
    let targets = Targets::builtin();
    let tables = GlottalTables::new(RATE);
    let mut failures = Vec::new();
    for code in ["AA", "EH", "EE", "OH", "OO"] {
        let row = Phoneme::from_code(code.as_bytes()).unwrap().rows().0;
        for (p, &key) in PITCHES.iter().enumerate().take(2) {
            let mut rig = Rig::new(clean());
            rig.phoneme(code);
            rig.on(key, 100);
            let x = rig.render(1.5);
            save(&format!("proof_sustain_{code}_{}", PITCH_NAMES[p]), &x);
            let found = best_tract_formants(&x[(0.4 * RATE) as usize..], &tables, hz(key), 1.0);
            let (want, _) = expected(&targets, row, p);
            let mut report = format!("{code} at {}:", PITCH_NAMES[p]);
            for k in 0..3_usize {
                let nearest = found.iter().map(|f| f.frequency).min_by(|a, b| {
                    (a / want[k] as f64 - 1.0)
                        .abs()
                        .total_cmp(&(b / want[k] as f64 - 1.0).abs())
                });
                let error = nearest.map_or(1.0, |f| f / want[k] as f64 - 1.0);
                // Two formants closer than 450 Hz merge into one peak for any fit from
                // harmonics alone: reported, but only the filters prove them.
                let neighbours = [k.checked_sub(1).map(|j| want[j]), want.get(k + 1).copied()];
                let close = neighbours
                    .iter()
                    .flatten()
                    .any(|&n| (n - want[k]).abs() < 450.0);
                report += &format!(
                    " F{} {:.0}/{:.0} ({:+.1} %{})",
                    k + 1,
                    nearest.unwrap_or(0.0),
                    want[k],
                    100.0 * error,
                    if close { ", close pair" } else { "" }
                );
                if close {
                    continue;
                }
                if error.abs() > 0.05 {
                    failures.push(format!(
                        "{code} at {}: F{} measured {:?}, want {:.0}",
                        PITCH_NAMES[p],
                        k + 1,
                        nearest.map(|f| f.round()),
                        want[k]
                    ));
                }
            }
            println!("{report}");
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The top note of the test script is C6 (1046.5 Hz). At Level 0 dB and the default
/// Drive, with vibrato and jitter off (so the note is exactly periodic and anything
/// between the harmonics is aliasing), the folded-back partials stay below −80 dB.
#[test]
fn no_aliasing_at_the_top_note() {
    for rate in [44100.0, 48000.0] {
        for code in ["AA", "EE", "OO"] {
            for drive in [0.1, 1.0] {
                let mut v = clean();
                v[params::LEVEL as usize] = 0.0;
                v[params::DRIVE as usize] = drive;
                let mut rig = Rig::at_rate(v, rate);
                rig.phoneme(code);
                rig.on(C6, 127);
                let x = rig.render_frames((1.5 * rate) as usize);
                let a = aliasing(&x[(0.4 * rate) as usize..], rate as f64, hz(C6));
                println!(
                    "{code} C6 at {rate} Hz, drive {drive}: folded {:.1} dB, worst {:.1} dB, off-harmonic {:.1} dB",
                    a.folded_db, a.folded_worst_db, a.total_db
                );
                if drive == 0.1 {
                    assert!(
                        a.folded_db < -80.0,
                        "{code} at {rate} Hz: folded {:.1} dB",
                        a.folded_db
                    );
                    assert!(
                        a.total_db < -75.0,
                        "{code} at {rate} Hz: off-harmonic {:.1} dB",
                        a.total_db
                    );
                }
            }
        }
    }
}

/// Renders a steady vowel at a pitch for the click baseline.
fn steady_band(code: &str, key: u8, values: &[f32]) -> f64 {
    let mut rig = Rig::new(values.to_vec());
    rig.phoneme(code);
    rig.on(key, 100);
    let x = rig.render(1.2);
    steady_level(&high_band_frames(&x, RATE as f64), (0.4, 1.15))
}

fn assert_no_click(name: &str, x: &[f32], switches: &[(f64, f64)], baseline: f64) {
    save(name, x);
    let c = click_excess(&high_band_frames(x, RATE as f64), switches, baseline);
    println!(
        "{name}: {:.1} dB over the steady sound at {:.3} s",
        c.excess_db, c.at
    );
    assert!(
        c.excess_db < 1.0,
        "{name}: {:.1} dB at {:.3} s",
        c.excess_db,
        c.at
    );
}

fn measurement_settings() -> Vec<f32> {
    let mut v = clean();
    v[params::LEVEL as usize] = 0.0;
    v[params::DRIVE as usize] = 0.1;
    v
}

#[test]
fn phoneme_switches_do_not_click() {
    let v = measurement_settings();
    let baseline = ["AA", "EE", "OO"]
        .iter()
        .map(|c| steady_band(c, C4, &v))
        .fold(0.0, f64::max);
    // The fastest Morph (20 ms) and the default.
    for morph in [20.0, 70.0] {
        let mut values = v.clone();
        values[params::MORPH as usize] = morph;
        let mut rig = Rig::new(values);
        rig.phoneme("AA");
        rig.on(C4, 100);
        let mut x = rig.render(0.5);
        let seq = ["EE", "OO", "AA"];
        let mut switches = Vec::new();
        for i in 0..20 {
            switches.push((0.5 + 0.06 * i as f64 - 0.002, 0.5 + 0.06 * i as f64 + 0.04));
            rig.phoneme(seq[i % 3]);
            x.extend(rig.render(0.06));
        }
        x.extend(rig.render(0.5));
        assert_no_click(
            &format!("proof_fast_switch_morph{morph}"),
            &x,
            &switches,
            baseline,
        );
    }
}

#[test]
fn legato_glides_and_retriggers_do_not_click() {
    let v = measurement_settings();
    let keys = [60u8, 64, 67, 64, 60];
    let vowels = ["AA", "EE", "OO", "EE", "AA"];
    let baseline = keys
        .iter()
        .zip(vowels)
        .map(|(&k, c)| steady_band(c, k, &v))
        .fold(0.0, f64::max);
    for (mode, name) in [(0.0, "legato"), (1.0, "retrigger")] {
        let mut values = v.clone();
        values[params::MODE as usize] = mode;
        let mut rig = Rig::new(values);
        let mut x = Vec::new();
        let mut switches = Vec::new();
        for (i, (&key, vowel)) in keys.iter().zip(vowels).enumerate() {
            rig.phoneme(vowel);
            rig.on(key, 100);
            if i > 0 {
                let t = x.len() as f64 / RATE as f64;
                switches.push((t - 0.002, t + 0.15));
                x.extend(rig.render(0.03));
                rig.off(keys[i - 1]);
                x.extend(rig.render(0.37));
            } else {
                x.extend(rig.render(0.4));
            }
        }
        rig.off(60);
        x.extend(rig.render(0.5));
        assert_no_click(&format!("proof_{name}_phrase"), &x, &switches, baseline);
    }
}

#[test]
fn stealing_a_voice_does_not_click() {
    let mut v = measurement_settings();
    v[params::MODE as usize] = 2.0;
    let keys = [60u8, 64, 67, 71, 72, 74];
    let baseline = {
        let mut rig = Rig::new(v.clone());
        rig.phoneme("AA");
        for &k in &keys[2..] {
            rig.on(k, 100);
        }
        let x = rig.render(1.2);
        steady_level(&high_band_frames(&x, RATE as f64), (0.4, 1.15))
    };
    let mut rig = Rig::new(v);
    rig.phoneme("AA");
    let mut x = Vec::new();
    let mut switches = Vec::new();
    for &k in &keys {
        let t = x.len() as f64 / RATE as f64;
        rig.on(k, 100);
        if x.len() > (0.8 * RATE) as usize {
            switches.push((t - 0.002, t + 0.05)); // the fifth and sixth notes steal
        }
        x.extend(rig.render(0.2));
    }
    x.extend(rig.render(0.6));
    assert_no_click("proof_voice_steal", &x, &switches, baseline);
}

#[test]
fn output_is_finite_for_any_block_size_rate_and_settings() {
    let mut seed = 12345_u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    // (id, min, max) of every param that changes the sound.
    let ranges = [
        (params::PHONEME, 0.0, 10.0),
        (params::TENSENESS, 0.3, 2.7),
        (params::BREATH, 0.0, 1.0),
        (params::JITTER, 0.0, 3.0),
        (params::SHIMMER, 0.0, 10.0),
        (params::VIBRATO_RATE, 4.0, 7.0),
        (params::VIBRATO_DEPTH, 0.0, 100.0),
        (params::MORPH, 20.0, 1000.0),
        (params::TRACT, 0.75, 1.35),
        (params::MODE, 0.0, 2.0),
        (params::GLIDE, 10.0, 1000.0),
        (params::LEAD, 0.0, 120.0),
        (params::DRIVE, 0.0, 1.0),
        (params::PHRASE, 0.0, 2.0),
        (params::STEP, 0.0, 31.0),
        (params::LEVEL, -60.0, 12.0),
    ];
    let phrases = [
        r#"["NN-AA","MM-OO","ZZ-EE","VV-AY","OY"]"#,
        "[]",
        r#"["nonsense", 3, null]"#,
        r#"["AA"]"#,
    ];
    for rate in [44100.0, 48000.0, 96000.0] {
        for blocks in [vec![1], vec![4096], vec![1, 7, 64, 333, 4096, 2, 1024]] {
            let mut rig = Rig::at_rate(defaults(), rate);
            rig.blocks = blocks;
            for round in 0..60 {
                for &(id, lo, hi) in &ranges {
                    if rnd() < 0.3 {
                        // Extremes a third of the time, else anywhere in between.
                        let r = rnd();
                        let value = if r < 0.15 {
                            lo
                        } else if r < 0.3 {
                            hi
                        } else {
                            lo + rnd() * (hi - lo)
                        };
                        let value = if [params::PHONEME, params::MODE, params::PHRASE, params::STEP]
                            .contains(&id)
                        {
                            value.round()
                        } else {
                            value
                        };
                        rig.set(id, value);
                    }
                }
                if round % 10 == 0 {
                    rig.state(&[("phrase", phrases[(round / 10) % phrases.len()])]);
                }
                let key = if rnd() < 0.1 {
                    127
                } else if rnd() < 0.1 {
                    0
                } else {
                    (24.0 + rnd() * 84.0) as u8
                };
                rig.on(key, 1 + (rnd() * 126.0) as u8);
                let x = rig.render_frames((0.03 * rate) as usize);
                assert!(x.iter().all(|s| s.is_finite()), "non-finite at {rate} Hz");
                if rnd() < 0.5 {
                    rig.off(key);
                }
            }
            // After all that, a plain note must still sound: a voice must not have
            // been silently poisoned (the output stage hides non-finite samples).
            rig.plugin_reset();
            rig.values = defaults();
            rig.on(C4, 100);
            let x = rig.render_frames((0.5 * rate) as usize);
            assert!(
                rms(&x[(0.2 * rate) as usize..]) > 0.02,
                "silent after the sweep at {rate} Hz"
            );
        }
    }
}

#[test]
fn the_tract_stays_bounded_under_extreme_modulation() {
    // The plugin at minimum Morph, the narrowest bandwidths of the table, and the tract
    // and phoneme jumping every 10 ms at the top note.
    let mut v = measurement_settings();
    v[params::MORPH as usize] = 20.0;
    let mut rig = Rig::new(v);
    rig.on(C6, 127);
    let mut peak = 0.0_f32;
    for i in 0..400 {
        rig.set(params::PHONEME, (i * 7 % 11) as f32);
        rig.set(params::TRACT, if i % 2 == 0 { 0.75 } else { 1.35 });
        rig.set(params::TENSENESS, if i % 3 == 0 { 0.3 } else { 2.7 });
        let x = rig.render(0.01);
        peak = x.iter().fold(peak, |m, s| m.max(s.abs()));
        assert!(x.iter().all(|s| s.is_finite()));
    }
    // A plugin-level smoke test: the soft clip would hide a blown-up filter, which is
    // why the filters are stressed on their own below. Here the output must stay finite
    // and recover to the normal level once the jumping stops.
    rig.set(params::PHONEME, 0.0);
    rig.set(params::TRACT, 1.0);
    rig.render(1.0);
    let settled = rig.render(0.5);
    assert!(
        peak <= 1.0 && rms(&settled) > 0.02 && rms(&settled) < 0.3,
        "peak {peak}, settled rms {}",
        rms(&settled)
    );
}

#[test]
fn no_stuck_notes_when_mode_or_lead_change_mid_note() {
    // A chord held in Poly, then Mode switched to Legato before the keys go up.
    let mut v = defaults();
    v[params::MODE as usize] = 2.0;
    let mut rig = Rig::new(v);
    for k in [60, 64, 67] {
        rig.on(k, 100);
    }
    rig.render(0.2);
    rig.set(params::MODE, 0.0);
    rig.render(0.05);
    for k in [60, 64, 67] {
        rig.off(k);
    }
    let tail = rig.render(2.0);
    assert_eq!(
        rms(&tail[(1.5 * RATE) as usize..]),
        0.0,
        "mode switch left a note sounding"
    );

    // A note that waits for a long Lead, released after Lead was turned to 0.
    let mut v = defaults();
    v[params::LEAD as usize] = 120.0;
    let mut rig = Rig::new(v);
    rig.on(60, 100);
    rig.render(0.01);
    rig.set(params::LEAD, 0.0);
    rig.off(60);
    let tail = rig.render(2.0);
    assert_eq!(
        rms(&tail[(1.5 * RATE) as usize..]),
        0.0,
        "lead change left a note sounding"
    );
}

#[test]
fn consonant_onsets_do_not_click() {
    let v = measurement_settings();
    let keys = [60u8, 62, 64, 65];
    let steps = [("NN", "AA"), ("MM", "OO"), ("ZZ", "EE"), ("VV", "AA")];
    // The baseline: every sound in the phrase, held steady at its pitch.
    let baseline = keys
        .iter()
        .zip(steps)
        .flat_map(|(&k, (c, vowel))| [(c, k), (vowel, k)])
        .map(|(code, k)| steady_band(code, k, &v))
        .fold(0.0, f64::max);
    for lead in [0.0, 80.0] {
        let mut values = v.clone();
        values[params::PHRASE as usize] = 2.0;
        values[params::LEAD as usize] = lead;
        let mut rig = Rig::new(values);
        rig.state(&[("phrase", r#"["NN-AA","MM-OO","ZZ-EE","VV-AA"]"#)]);
        let mut x = Vec::new();
        let mut switches = Vec::new();
        for (i, &key) in keys.iter().enumerate() {
            let t = x.len() as f64 / RATE as f64;
            switches.push((t - 0.002, t + 0.25));
            rig.on(key, 100);
            if i > 0 {
                x.extend(rig.render(0.03));
                rig.off(keys[i - 1]);
                x.extend(rig.render(0.47));
            } else {
                x.extend(rig.render(0.5));
            }
        }
        rig.off(65);
        x.extend(rig.render(0.5));
        assert_no_click(
            &format!("proof_consonant_phrase_lead{lead}"),
            &x,
            &switches,
            baseline,
        );
    }
}

/// Native cost per voice, asserted against a generous budget (the tight one, on the
/// packed wasm that actually runs in the browser, is in test.mjs). The plugin crates
/// are optimised in test builds too (Cargo.toml), so this holds under `make check`.
#[test]
fn native_cost_per_voice_is_within_budget() {
    use nxs::{Audio, Host, Instrument, Plugin, Transport};
    use nxs_nyan_vocalist::NyanVocalist;
    const BUDGET_PERCENT: [(usize, f64); 2] = [(1, 1.5), (4, 4.0)];
    let transport = Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24000.0,
        position_quarters: None,
    };
    for (voices, budget) in BUDGET_PERCENT {
        let mut values = defaults();
        values[params::MODE as usize] = if voices > 1 { 2.0 } else { 0.0 };
        let mut plugin = NyanVocalist::new(RATE, &Host::from_values(&values, transport));
        for k in [60u8, 64, 67, 71].iter().take(voices) {
            plugin.note_on(*k, 100);
        }
        let silence = [0.0; 128];
        let (mut l, mut r) = ([0.0; 128], [0.0; 128]);
        let mut block = |plugin: &mut NyanVocalist| {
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
        };
        for _ in 0..375 {
            block(&mut plugin); // 1 s warm-up
        }
        let blocks = 1875; // 5 s
        let start = std::time::Instant::now();
        for _ in 0..blocks {
            block(&mut plugin);
        }
        let seconds = start.elapsed().as_secs_f64();
        let percent = seconds / (blocks as f64 * 128.0 / RATE as f64) * 100.0;
        // On a CI runner (a shared VM, CI=true) only a far larger cost fails, as in
        // scripts/harness.mjs: timing there measures the machine more than the plugin.
        let limit = if std::env::var("CI").as_deref() == Ok("true") {
            5.0 * budget
        } else {
            budget
        };
        println!(
            "{voices} voice(s): {percent:.2} % of real time natively (budget {budget} %, limit here {limit} %)"
        );
        assert!(percent < limit, "{voices} voices: {percent:.2} %");
    }
}

/// The filters themselves, before the soft clip (which would hide a blow-up): random
/// targets every control block for two seconds, with bandwidths down to 30 Hz, then
/// silence. Every sample is finite, and the stored energy dies away, which it only does
/// if every pole stayed inside the unit circle.
#[test]
fn the_tract_filters_stay_stable_under_random_targets_every_block() {
    use nxs_nyan_vocalist::tract::{CONTROL_BLOCK, Tract, TractSetting};
    let mut seed = 99_u32;
    let mut rnd = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1 << 24) as f32
    };
    let log_range = |r: f32, lo: f32, hi: f32| (lo.ln() + r * (hi / lo).ln()).exp();
    let mut tract = Tract::default();
    let mut last = None;
    for block in 0..(2.0 * RATE) as usize / CONTROL_BLOCK {
        let mut formants = [0.0_f32; 5];
        for f in &mut formants {
            *f = log_range(rnd(), 150.0, 6000.0);
        }
        formants.sort_by(f32::total_cmp);
        let mut bandwidths = [0.0_f32; 5];
        for b in &mut bandwidths {
            *b = log_range(rnd(), 30.0, 600.0);
        }
        let band = (
            log_range(rnd(), 2000.0, 9000.0),
            log_range(rnd(), 300.0, 8000.0),
            rnd(),
        );
        let setting = TractSetting {
            formants,
            bandwidths,
            nasal_pole: (
                log_range(rnd(), 200.0, 600.0),
                log_range(rnd(), 50.0, 400.0),
            ),
            nasal_zero: (
                log_range(rnd(), 200.0, 700.0),
                log_range(rnd(), 50.0, 400.0),
            ),
            voicing: rnd(),
            frication: rnd(),
            bands: [band; 2],
        };
        tract.target(&setting, RATE);
        for i in 0..CONTROL_BLOCK {
            let x = if (block * CONTROL_BLOCK + i).is_multiple_of(200) {
                1.0
            } else {
                0.0
            };
            let y = tract.tick(x, 0.0, rnd() - 0.5);
            assert!(y.is_finite() && y.abs() < 1e6, "block {block}: {y}");
        }
        last = Some(setting);
    }
    // Hold the last setting with no input: the stored energy has to die away.
    let setting = last.unwrap();
    let mut tail = 0.0_f32;
    for i in 0..RATE as usize {
        if i % CONTROL_BLOCK == 0 {
            tract.target(&setting, RATE);
        }
        let y = tract.tick(0.0, 0.0, 0.0);
        if i > RATE as usize / 2 {
            tail = tail.max(y.abs());
        }
    }
    assert!(tail < 1e-6, "still ringing after 0.5 s: {tail}");
}

/// The audible path against the filter design, at every test pitch including C5, for
/// every steady table row (nasals with their zero, diphthong ends, fricatives'
/// voicing): each rendered harmonic, divided by the known source's harmonic, must match
/// the tract's exact response |H(k·f0)|² (`tract::response_power`) to within 1 dB,
/// after one overall gain. Harmonics more than 40 dB below the strongest are skipped.
/// For the fricatives, whose frication noise adds to the weak harmonics, only harmonics
/// within 20 dB of the strongest and below 2.5 kHz count.
#[test]
fn the_audio_path_matches_the_filters_at_every_test_pitch() {
    use nxs_analysis::harmonics::partials;
    use nxs_nyan_vocalist::tract::response_power;
    let tables = GlottalTables::new(RATE);
    let mut failures = Vec::new();
    for row in Row::ALL {
        if matches!(row, Row::AyStart | Row::OyStart) {
            continue; // a diphthong's start lasts 84 ms: too short to measure as a steady note
        }
        let (code, _) = probe(row);
        for (p, &key) in PITCHES.iter().enumerate() {
            let mut rig = Rig::new(clean());
            rig.phoneme(code);
            rig.on(key, 100);
            let x = rig.render(1.6);
            let setting = *rig.plugin.voice(0).setting();
            let top = if matches!(row, Row::ZZ | Row::VV) {
                2500.0
            } else {
                5000.0
            };
            let (f0, list) = partials(&x[(0.5 * RATE) as usize..], RATE as f64, hz(key), top);
            let source = source_power(&tables, f0, 1.0);
            let predicted: Vec<f64> = list
                .iter()
                .enumerate()
                .map(|(k, h)| source[k] * response_power(&setting, h.frequency as f32, RATE) as f64)
                .collect();
            let loudest = predicted.iter().cloned().fold(0.0, f64::max);
            let range = if matches!(row, Row::ZZ | Row::VV) {
                1e-2
            } else {
                1e-4
            };
            let pairs: Vec<(f64, f64)> = list
                .iter()
                .zip(&predicted)
                .filter(|(_, q)| **q > loudest * range)
                .map(|(h, q)| (h.frequency, 10.0 * (h.power / q).log10()))
                .collect();
            let mut offsets: Vec<f64> = pairs.iter().map(|(_, d)| *d).collect();
            offsets.sort_by(f64::total_cmp);
            let median = offsets[offsets.len() / 2];
            let worst = pairs
                .iter()
                .map(|(f, d)| (*f, d - median))
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .unwrap();
            println!(
                "{} at {}: worst {:+.2} dB at {:.0} Hz",
                row.name(),
                PITCH_NAMES[p],
                worst.1,
                worst.0
            );
            if worst.1.abs() > 1.0 {
                failures.push(format!(
                    "{} at {}: {:+.2} dB at {:.0} Hz",
                    row.name(),
                    PITCH_NAMES[p],
                    worst.1,
                    worst.0
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Turning Tenseness or Breath all the way in one block (the largest the host sends)
/// must glide, not step.
#[test]
fn tenseness_and_breath_jumps_do_not_click() {
    let cases = [
        (params::TENSENESS, 2.7, 0.3, "tenseness"),
        (params::BREATH, 0.0, 1.0, "breath"),
    ];
    for (id, from, to, name) in cases {
        let steady = |value: f32| {
            let mut v = measurement_settings();
            v[id as usize] = value;
            steady_band("AA", C4, &v)
        };
        let baseline = steady(from).max(steady(to));
        let mut v = measurement_settings();
        v[id as usize] = from;
        let mut rig = Rig::new(v);
        rig.blocks = vec![4096];
        rig.phoneme("AA");
        rig.on(C4, 100);
        let mut x = rig.render_frames(4096 * 12);
        let t = x.len() as f64 / RATE as f64;
        rig.set(id, to);
        x.extend(rig.render_frames(4096 * 12));
        assert_no_click(
            &format!("proof_{name}_jump"),
            &x,
            &[(t - 0.002, t + 0.1)],
            baseline,
        );
    }
}
