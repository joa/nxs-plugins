//! Hot Tin Roof's claims about its sound, each against a stated threshold. Every
//! analyser is first checked on signals with a known answer (here, or in
//! `nxs-analysis` and `docs/rhythm-machine/phase0.md` §1). Results go to
//! target/budgets/hot-tin-roof-*.txt. The timing proofs run on the wasm (test.mjs).
//!
//! | Claim                                              | Threshold                         |
//! |----------------------------------------------------|-----------------------------------|
//! | Metal at Vary 0: every hit the same                | bit-identical                     |
//! | Metal at Vary 100 %: hits differ, same sound       | 0.5 ≤ median, p95 ≤ 6 dB (200)    |
//! | Rolls: gaps, lengths and shape as Phase 0 measured | presets inside §4's ranges        |
//! | A hit cutting off the one before doesn't click     | ≤ 3 dB over the hit alone (>8 kHz)|
//! | Blip doesn't alias                                 | folded partials ≤ −80 dB          |
//! | The ceiling, driven, doesn't alias                 | folded partials ≤ −60 dB          |

mod common;

use common::*;
use nxs::Host;
use nxs_analysis::aliasing::aliasing;
use nxs_analysis::clicks::high_band_frames;
use nxs_analysis::rhythm::{distance_db, fingerprint};
use nxs_dsp::drums::parts::Voice;
use nxs_hot_tin_roof::blip::{Blip, BlipSettings};
use nxs_hot_tin_roof::metal::{Kind, Metal, MetalSettings};
use nxs_hot_tin_roof::read_sequence;
use nxs_hot_tin_roof::sequencer::{Globals, LANES, LaneSettings, MAX_STEPS, Sequencer};

const METAL: usize = 2;

fn percentile(values: &[f64], p: f64) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// One voice's hit, `seconds` long.
fn hit<V: Voice + Default>(settings: &V::Settings, seconds: f32) -> Vec<f32> {
    let mut voice = V::default();
    voice.start(settings, RATE);
    (0..(seconds * RATE) as usize)
        .map(|_| voice.tick())
        .collect()
}

// ---------- Metal: Vary ----------

/// The keys the sequencer gives Metal's first `count` hits: its default lane (7 steps,
/// 3 hits) at 170 BPM, Mutate and rolls off so every hit is a plain one.
fn metal_keys(count: usize) -> Vec<u64> {
    let off = LaneSettings {
        hits: 0,
        chance: 0.0,
        ..LaneSettings::default()
    };
    let mut lanes = [off; LANES];
    lanes[METAL] = LaneSettings {
        steps: 7,
        hits: 3,
        rotate: 1,
        ..LaneSettings::default()
    };
    let globals = Globals::default();
    let drawn = [[0; MAX_STEPS]; LANES];
    let spq = RATE as f64 * 60.0 / 170.0;
    let mut sequencer = Sequencer::new();
    let mut keys = Vec::new();
    let mut position = 0.0;
    while keys.len() < count {
        sequencer.advance(
            Some(position),
            spq,
            RATE as f64,
            512,
            &lanes,
            &globals,
            &drawn,
        );
        keys.extend(
            sequencer
                .events()
                .iter()
                .filter(|e| e.lane == METAL)
                .map(|e| e.key),
        );
        position += 512.0 / spq;
    }
    keys.truncate(count);
    keys
}

#[test]
fn the_fingerprint_reads_level_as_the_same_sound_and_another_material_as_different() {
    // Known answers: a hit and the same hit 12 dB quieter are the same sound (the
    // fingerprint removes the level); a bell and a tube are not (> 6 dB).
    let bell = hit::<Metal>(&MetalSettings::default(), 0.1);
    let quiet: Vec<f32> = bell.iter().map(|x| x * 0.25).collect();
    let tube = hit::<Metal>(
        &MetalSettings {
            kind: Kind::Tube,
            ..MetalSettings::default()
        },
        0.1,
    );
    let print = |x: &[f32]| fingerprint(x, RATE as f64, 0.0, 0.02);
    assert!(distance_db(&print(&bell), &print(&quiet)) < 0.01);
    assert!(distance_db(&print(&bell), &print(&tube)) > 6.0);
}

#[test]
fn metal_hits_are_identical_at_vary_0_and_vary_within_the_same_sound_at_100() {
    let keys = metal_keys(200);
    let mut lines = vec![
        "Metal per-hit spectral distance, consecutive hits (200 hits, keys from the sequencer)"
            .into(),
        "  budget: Vary 0 bit-identical; Vary 100 %: 0.5 dB ≤ median and p95 ≤ 6 dB".into(),
    ];
    let mut failures = Vec::new();
    for kind in Kind::ALL {
        let render = |vary: f32, key: u64| {
            hit::<Metal>(
                &MetalSettings {
                    kind,
                    vary,
                    key,
                    ..MetalSettings::default()
                },
                0.05,
            )
        };
        let still: Vec<Vec<f32>> = keys.iter().map(|&k| render(0.0, k)).collect();
        assert!(
            still.windows(2).all(|w| w[0] == w[1]),
            "{kind:?}: Vary 0 hits differ"
        );

        let prints: Vec<_> = keys
            .iter()
            .map(|&k| fingerprint(&render(1.0, k), RATE as f64, 0.0, 0.02))
            .collect();
        let distances: Vec<f64> = prints
            .windows(2)
            .map(|w| distance_db(&w[0], &w[1]))
            .collect();
        let (median, p95) = (percentile(&distances, 0.5), percentile(&distances, 0.95));
        lines.push(format!(
            "  {kind:?}: median {median:.2} dB, p95 {p95:.2} dB"
        ));
        if !(median >= 0.5 && p95 <= 6.0) {
            failures.push(lines.last().unwrap().clone());
        }
    }
    report("vary", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Rolls against the music ----------

/// One roll as it played: its hits' samples.
fn rolls_of(events: &[(u64, usize, u32, u32)], lane: usize) -> Vec<Vec<u64>> {
    let mut out: Vec<Vec<u64>> = Vec::new();
    let mut last: Option<(u32, u32)> = None;
    for &(at, l, index, of) in events {
        if l != lane || of < 2 {
            continue;
        }
        let continues = last.is_some_and(|(i, n)| index > i && i + 1 < n);
        if !continues {
            out.push(Vec::new());
        }
        out.last_mut().unwrap().push(at);
        last = Some((index, of));
    }
    out
}

#[test]
fn the_presets_roll_like_the_music_phase_0_measured() {
    // Phase 0 §4 (strong onsets): gaps p5 6.0, median 14.1, p95 44.7 ms; hits per
    // roll p5 3, median 4, p95 10; last gap / first gap p5 0.57, p95 2.04.
    // Budgets: the presets' median gap and median roll length inside the music's
    // p5..p95; every gap at least 4 ms (Roll Rate is the mean gap, 6 ms at the
    // fastest, and Curve ±1 spreads a roll's gaps around it down to about 4 ms); every
    // last/first ratio inside 0.5–2.04 (Curve's ends give 0.5 and 2 exactly: the low
    // end sits under the music's p5).
    let manifest = manifest();
    let rate = RATE as f64;
    let tempo = 172.0;
    let spq = rate * 60.0 / tempo;
    let (mut gaps, mut lengths, mut ratios) = (Vec::new(), Vec::new(), Vec::new());
    let mut lines = vec![format!(
        "Rolls of the 8 presets, 64 bars each at {tempo} BPM (the sequencer itself)"
    )];
    for preset in manifest.get("presets").list() {
        let mut values = defaults();
        for (name, value) in preset.get("values").entries() {
            values[id_of(name) as usize] = value.number() as f32;
        }
        let (lanes, globals) =
            read_sequence(&Host::from_values(&values, transport(tempo, Some(0.0))));
        let drawn = [[0; MAX_STEPS]; LANES];
        let mut sequencer = Sequencer::new();
        let mut events = Vec::new();
        let mut sample = 0u64;
        while (sample as f64) < 256.0 * spq {
            sequencer.advance(
                Some(sample as f64 / spq),
                spq,
                rate,
                512,
                &lanes,
                &globals,
                &drawn,
            );
            events.extend(
                sequencer
                    .events()
                    .iter()
                    .map(|e| (sample + e.offset as u64, e.lane, e.index, e.of)),
            );
            sample += 512;
        }
        let mut count = 0;
        for lane in 0..LANES {
            for roll in rolls_of(&events, lane) {
                count += 1;
                lengths.push(roll.len() as f64);
                let g: Vec<f64> = roll
                    .windows(2)
                    .map(|w| (w[1] - w[0]) as f64 / rate * 1000.0)
                    .collect();
                if g.len() >= 2 {
                    ratios.push(g[g.len() - 1] / g[0]);
                }
                gaps.extend(g);
            }
        }
        lines.push(format!("  {}: {count} rolls", preset.get("name").text()));
    }
    let p = |v: &[f64], q: f64| percentile(v, q);
    lines.push(format!(
        "  gaps: p5 {:.1}, median {:.1}, p95 {:.1} ms, range {:.1}–{:.1} (music: 6.0 / 14.1 / 44.7)",
        p(&gaps, 0.05), p(&gaps, 0.5), p(&gaps, 0.95), p(&gaps, 0.0), p(&gaps, 1.0)
    ));
    lines.push(format!(
        "  hits per roll: p5 {}, median {}, p95 {}, max {} (music: 3 / 4 / 10, max 34)",
        p(&lengths, 0.05),
        p(&lengths, 0.5),
        p(&lengths, 0.95),
        p(&lengths, 1.0)
    ));
    lines.push(format!(
        "  last gap / first gap: p5 {:.2}, median {:.2}, p95 {:.2}, range {:.2}–{:.2} (music: 0.57 / 1.00 / 2.04)",
        p(&ratios, 0.05), p(&ratios, 0.5), p(&ratios, 0.95), p(&ratios, 0.0), p(&ratios, 1.0)
    ));
    report("rolls", &lines);
    assert!(gaps.len() > 500, "{} gaps", gaps.len());
    assert!((6.0..=44.7).contains(&p(&gaps, 0.5)), "{lines:?}");
    assert!(p(&gaps, 0.0) >= 4.0, "{lines:?}");
    assert!((3.0..=10.0).contains(&p(&lengths, 0.5)), "{lines:?}");
    assert!(
        p(&ratios, 0.0) >= 0.499 && p(&ratios, 1.0) <= 2.04,
        "{lines:?}"
    );
}

// ---------- A hit cutting off the one before ----------

/// The loudest 1 ms frame of high-band (> 8 kHz) power within 2 ms of each time, dB.
fn onset_highs(x: &[f32], times: &[usize]) -> Vec<f64> {
    let frames = high_band_frames(x, RATE as f64);
    let ms = RATE as usize / 1000;
    times
        .iter()
        .map(|&t| {
            let (a, b) = ((t / ms).saturating_sub(1), (t / ms + 2).min(frames.len()));
            10.0 * frames[a..b].iter().cloned().fold(1e-30, f64::max).log10()
        })
        .collect()
}

#[test]
fn a_hit_cutting_off_the_one_before_adds_no_click() {
    // Each lane alone, one step per bar rolling 16× at 20 ms with Roll Decay 100 %:
    // every roll hit lands on the one before while it is still loud and hands its
    // voice over. The high band at each handover may not exceed the same hit played
    // into silence by more than 3 dB.
    let lanes = ["Kick", "Snare", "Metal", "Blip"];
    let mut lines = vec!["Handover clicks: high band (> 8 kHz) at a hit landing on a sounding one, re the hit alone (budget +3 dB)".into()];
    let mut failures = Vec::new();
    for lane in lanes {
        let mut changes: Vec<(String, Value)> = lanes
            .iter()
            .filter(|&&l| l != lane)
            .map(|l| (format!("{l} Hits"), Value::N(0.0)))
            .collect();
        changes.extend([
            ("Mutate".to_string(), Value::N(0.0)),
            (format!("{lane} Steps"), Value::N(16.0)),
            (format!("{lane} Hits"), Value::N(1.0)),
            (format!("{lane} Rotate"), Value::N(0.0)),
            (format!("{lane} Roll Rate"), Value::N(20.0)),
            (format!("{lane} Repeats"), Value::N(16.0)),
            (format!("{lane} Roll Decay"), Value::N(1.0)),
        ]);
        let rig = |roll_chance: f32| {
            let roll = (format!("{lane} Roll Chance"), Value::N(roll_chance));
            let all: Vec<(&str, Value)> = changes
                .iter()
                .chain([&roll])
                .map(|(n, v)| (n.as_str(), *v))
                .collect();
            Rig::with(&all)
        };
        // The hit alone: no roll, one hit on the bar.
        let mut alone = rig(0.0);
        alone.play(0.0);
        let single = alone.render(RATE as usize / 2);
        let reference = onset_highs(&single, &[0])[0];
        // The roll: 16 hits at 20 ms ending on the bar line at 4 q (2 s at 120 BPM).
        let mut rolling = rig(1.0);
        rolling.play(3.0);
        let x = rolling.render(RATE as usize);
        let end = RATE as usize / 2; // 4 q is half a second after 3 q
        let gap = (0.02 * RATE) as usize;
        let handovers: Vec<usize> = (1..16).map(|i| end - (15 - i) * gap).collect();
        let worst = onset_highs(&x, &handovers)
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        lines.push(format!("  {lane}: {:+.1} dB", worst - reference));
        if worst - reference > 3.0 {
            failures.push(lines.last().unwrap().clone());
        }
    }
    report("handover", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Aliasing ----------

#[test]
fn blip_does_not_alias() {
    // The analyser's known answers are in nxs-analysis (a band-limited saw reads
    // clean, a naive one doesn't). Blip at its longest decay, measured 40–240 ms
    // into the hit, near the top of its range and two lower pitches, square and
    // mixed. No pitch divides 48 kHz: then folded partials would land on harmonics
    // and couldn't be told apart.
    let mut lines = vec![
        "Blip aliasing: loudest folded partial re the loudest harmonic (budget −80 dB)".into(),
    ];
    let mut failures = Vec::new();
    for hz in [443.0, 1187.0, 3951.0] {
        for shape in [1.0, 0.3] {
            let x = hit::<Blip>(
                &BlipSettings {
                    hz,
                    decay: 0.5,
                    shape,
                },
                0.25,
            );
            let a = aliasing(&x[(0.04 * RATE) as usize..], RATE as f64, hz as f64);
            lines.push(format!(
                "  {hz} Hz, Shape {shape}: {:.1} dB",
                a.folded_worst_db
            ));
            if a.folded_worst_db > -80.0 {
                failures.push(lines.last().unwrap().clone());
            }
        }
    }
    report("aliasing-blip", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn the_ceiling_driven_hard_does_not_alias() {
    // A sine blip (Shape 0) at its longest decay, everything at +6 dB: it peaks well
    // into the knee, so the ceiling bends it and makes harmonics. Its own harmonics
    // fold back above Nyquist only if the knee is sharper than the sample rate allows.
    let mut lines = vec!["Ceiling aliasing, a sine blip driven into it: loudest folded partial re the loudest harmonic (budget −60 dB)".into()];
    let mut failures = Vec::new();
    for hz in [1187.0, 2953.0] {
        let mut rig = Rig::with(&[
            ("Level", Value::N(6.0)),
            ("Blip Level", Value::N(6.0)),
            ("Blip Shape", Value::N(0.0)),
            ("Blip Tune", Value::N(hz)),
            ("Blip Decay", Value::N(0.5)),
        ]);
        rig.note_on(46, 127);
        let x = rig.render((0.25 * RATE) as usize);
        let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let a = aliasing(&x[(0.04 * RATE) as usize..], RATE as f64, hz as f64);
        lines.push(format!(
            "  {hz} Hz, peak {:.1} dBFS: {:.1} dB",
            20.0 * peak.log10(),
            a.folded_worst_db
        ));
        if a.folded_worst_db > -60.0 {
            failures.push(lines.last().unwrap().clone());
        }
    }
    report("aliasing-ceiling", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}
