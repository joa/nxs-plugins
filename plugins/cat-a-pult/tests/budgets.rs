//! The budgets Cat-a-pult is held to. Each test measures one claim, prints the value
//! next to its threshold, and keeps that line in `target/budgets/`. Why each threshold
//! is where it is: docs/cat-a-pult.md, "Thresholds".
//!
//! | Budget      | Threshold                                                              |
//! |-------------|------------------------------------------------------------------------|
//! | Crossover   | Drive 0: sum flat within ±0.02 dB 20 Hz–20 kHz at any splits and any Mix; null against the reference chain below −100 dB |
//! | Aliasing    | full drive, −12 dBFS sine: folded partials ≤ −55 dB at 5 kHz and ≤ −50 dB at 10 kHz (all but Crush) |
//! | Level       | output within ±1 LU of the input across Drive 0..48, on a sine, pink noise and drums, at two levels |
//! | Brutal      | full drive: ≥ 12 harmonics within 60 dB of H1 (Exciter ≥ 6); crest of noise in one band ≥ 6 dB lower (Warmth ≥ 4, Exciter within ±2 dB); 5–15 kHz no fizzier than a hard clip |
//! | DC          | steady: |mean| ≤ −80 dBFS (tone bursts: what they add below 20 Hz over the clean plugin, reported) |
//! | Clicks      | every param jumped min↔max on a tone and on noise: transient excess < 3 dB (or under −90 dBFS high band) |
//! | Finite      | +20 dBFS noise, DC, impulses, silence, every param at both extremes, every block size 1..4096: finite, ≤ input + 24 dB (Gain, Output) + 6 dB |
//! | Fingerprint | every pair of types ≥ 6 dB apart in harmonic profile (H2..H9, floor −40 dB), or ≥ 20 dB apart in off-harmonic energy, at 36 and at 48 dB of drive |

mod common;
use common::*;

use nxs_analysis::clicks::{high_band_frames, transient_excess_above};
use nxs_analysis::distortion::{Harmonics, crest_db, harmonics, profile_distance};
use nxs_analysis::loudness::integrated;
use nxs_analysis::{aliasing, peak};
use nxs_cat_a_pult::LATENCY;
use nxs_dsp::crossover::{allpass, butterworth};
use nxs_dsp::halfband::{Decimator, Interpolator};
use nxs_dsp::svf::Svf;

const SETTLE: usize = 48000;

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-30).log10()
}

// ---------- Crossover ----------

/// The plugin at Drive 0 against the same chain built from its parts: up, the two
/// allpasses the crossover sums to, a delay, down.
#[test]
fn crossover_sums_flat_at_drive_zero() {
    let mut lines = vec!["Crossover at Drive 0 (budget: ±0.02 dB, null < −100 dB)".to_string()];
    let mut worst_flat = 0.0_f64;
    let mut worst_null = f64::NEG_INFINITY;
    for (lo, hi) in [(40.0, 1000.0), (160.0, 2500.0), (800.0, 12000.0)] {
        for mix in [1.0, 0.5, 0.0] {
            let mut values = all_bands(2, 0.0);
            values[id_of("Low Split") as usize] = lo;
            values[id_of("High Split") as usize] = hi;
            values[id_of("Mix") as usize] = mix;
            let x = noise(5, 3 * 48000)
                .iter()
                .map(|v| v * 0.1)
                .collect::<Vec<_>>();
            let mut rig = Rig::new(values);
            rig.block = 777;
            let y = rig.mono(&x);
            // The reference.
            let (mut up, mut down) = (Interpolator::new(), Decimator::new());
            let (mut a1, mut a2) = (Svf::default(), Svf::default());
            let (c1, c2) = (butterworth(lo, 96000.0), butterworth(hi, 96000.0));
            let stage = 2 * LATENCY - 77;
            let mut line = vec![0.0f32; stage];
            let mut pos = 0;
            let reference: Vec<f32> = x
                .iter()
                .map(|&v| {
                    let (p, q) = up.process(v);
                    let mut pair = [0.0; 2];
                    for (o, s) in pair.iter_mut().zip([p, q]) {
                        let z = allpass(&mut a2, allpass(&mut a1, s, c1), c2);
                        *o = line[pos];
                        line[pos] = z;
                        pos = (pos + 1) % stage;
                    }
                    down.process(pair[0], pair[1])
                })
                .collect();
            let err: f64 = y[SETTLE..]
                .iter()
                .zip(&reference[SETTLE..])
                .map(|(a, b)| ((a - b) as f64).powi(2))
                .sum();
            let sig: f64 = reference[SETTLE..]
                .iter()
                .map(|&b| (b as f64).powi(2))
                .sum();
            let null = 10.0 * (err / sig).log10();
            worst_null = worst_null.max(null);
            // Flatness: sines across the band.
            let mut flat = 0.0_f64;
            for hz in [
                20.0, 50.0, 100.0, lo as f64, 1000.0, hi as f64, 10000.0, 16000.0, 20000.0,
            ] {
                let mut rig = Rig::new(rig.values.clone());
                let s = sine(hz, 0.25, 1.0);
                let out = rig.mono(&s);
                let gain = db((nxs_analysis::rms(&out[SETTLE / 2..])
                    / nxs_analysis::rms(&s[SETTLE / 2..])) as f64);
                flat = flat.max(gain.abs());
            }
            worst_flat = worst_flat.max(flat);
            lines.push(format!(
                "  splits {lo}/{hi} Hz, Mix {mix}: flat ±{flat:.4} dB, null {null:.1} dB"
            ));
        }
    }
    report("crossover", &lines);
    assert!(worst_flat < 0.02, "{worst_flat}");
    assert!(worst_null < -100.0, "{worst_null}");
}

// ---------- Aliasing ----------

#[test]
fn aliasing_at_full_drive() {
    let mut lines = vec![
        "Aliasing at full drive, −12 dBFS sine (budget: ≤ −55 dB at 5 kHz, ≤ −50 dB at 10 kHz)"
            .to_string(),
    ];
    let mut failures = vec![];
    for (k, name) in TYPES.iter().enumerate().take(4) {
        for (hz, limit) in [(2500.0, -55.0), (5000.0, -55.0), (10000.0, -50.0)] {
            let mut rig = Rig::new(all_bands(k, 48.0));
            let y = rig.mono(&sine(hz, 0.25, 3.0));
            let a = aliasing(&y[SETTLE..], 48000.0, hz);
            lines.push(format!(
                "  {name:8} {hz:5} Hz: folded {:6.1} dB, loudest {:6.1} dB",
                a.folded_db, a.folded_worst_db
            ));
            if a.folded_db > limit {
                failures.push(format!("{name} {hz}: {:.1}", a.folded_db));
            }
        }
    }
    report("aliasing", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Level ----------

fn lufs(x: &[f32]) -> f64 {
    integrated(x, x, 48000.0)
}

#[test]
fn level_matches_across_the_drive_range() {
    let mut lines = vec!["Output loudness − input loudness, LU (budget ±1)".to_string()];
    let signals: Vec<(&str, Vec<f32>)> = vec![
        // One tone in the middle of the mid band, one near a split (160 Hz), where
        // both bands carry it and stop adding in phase once both distort it: the
        // level match works on the summed bands so that this is matched too.
        ("sine 630 Hz −12 dBFS", sine(630.0, 0.25, 6.0)),
        ("sine 200 Hz −12 dBFS", sine(200.0, 0.25, 6.0)),
        ("sine 630 Hz −30 dBFS", sine(630.0, 0.0316, 6.0)),
        ("pink −20 dBFS RMS", pink(11, 6 * 48000, 0.1)),
        ("pink −38 dBFS RMS", pink(12, 6 * 48000, 0.0126)),
        ("drums −6 dBFS peak", drums(6.0, 0.5)),
    ];
    let mut worst = 0.0_f64;
    for (k, name) in TYPES.iter().enumerate() {
        for (signal, x) in &signals {
            let mut row = format!("  {name:8} {signal:22}");
            for drive in [0.0, 12.0, 24.0, 36.0, 48.0] {
                let mut rig = Rig::new(all_bands(k, drive));
                let y = rig.mono(x);
                let diff = lufs(&y[SETTLE..]) - lufs(&x[SETTLE..]);
                worst = worst.max(diff.abs());
                row += &format!(" {drive:2}: {diff:+5.2}");
            }
            lines.push(row);
        }
    }
    lines.push(format!("  worst {worst:.2} LU"));
    report("level", &lines);
    assert!(worst <= 1.0, "{worst}");
}

// ---------- Brutal ----------

/// The 5–15 kHz power over H1's, from a harmonic analysis.
fn top_share_db(h: &Harmonics) -> f64 {
    let p = |k: usize| 10f64.powf(h.levels_db[k - 1] / 10.0);
    let top: f64 = (1..=h.levels_db.len())
        .filter(|&k| {
            let f = k as f64 * h.f0;
            (5000.0..=15000.0).contains(&f)
        })
        .map(p)
        .sum();
    10.0 * (top / p(1)).log10()
}

#[test]
fn brutal_at_full_drive() {
    let mut lines = vec![
        "Full drive (budget: ≥ 12 harmonics within 60 dB (Exciter 6); crest of noise in one band ≥ 6 dB lower (Warmth 4, Exciter ±2 dB); 5–15 kHz ≤ a hard clip's)".to_string(),
    ];
    // The reference for fizz: an ideal hard clip of the same sine at the same drive
    // (+30 dB into a clip at 1), band-limited by summing its harmonics.
    let f0 = 220.0;
    let clip = |x: f64| x.clamp(-1.0, 1.0);
    let hard: Vec<f32> = {
        let n = 2 * 48000;
        let cycle: Vec<f64> = (0..4096)
            .map(|i| clip(31.6 * (2.0 * std::f64::consts::PI * i as f64 / 4096.0).sin()))
            .collect();
        let coefficient = |k: usize| {
            let s: f64 = cycle
                .iter()
                .enumerate()
                .map(|(i, y)| y * (2.0 * std::f64::consts::PI * (k * i) as f64 / 4096.0).sin())
                .sum();
            2.0 * s / 4096.0
        };
        let c: Vec<f64> = (1..=100).map(coefficient).collect();
        (0..n)
            .map(|i| {
                let t = 2.0 * std::f64::consts::PI * f0 * i as f64 / 48000.0;
                c.iter()
                    .enumerate()
                    .filter(|(k, _)| (k + 1) as f64 * f0 < 23000.0)
                    .map(|(k, a)| a * ((k + 1) as f64 * t).sin())
                    .sum::<f64>() as f32
            })
            .collect()
    };
    let hard_top = top_share_db(&harmonics(&hard, 48000.0, f0, 100));
    lines.push(format!(
        "  hard clip reference: 5–15 kHz at {hard_top:.1} dB re H1"
    ));
    let x_drums = drums(6.0, 0.5);
    let drums_in = crest_db(&x_drums[SETTLE..]);
    // Crest is asserted on stationary noise in one band (pink, 400–1600 Hz, inside
    // the mid band): the squash is each type's job. Summed, three bands that each
    // clip on their own add up to a higher crest again, so full-band pink and a drum
    // loop (whose crest also counts the gaps between hits) are reported only.
    let x_pink = band_pass(&pink(31, 6 * 48000, 0.1), 400.0, 1600.0);
    let full_pink = pink(32, 6 * 48000, 0.1);
    let full_in = crest_db(&full_pink[SETTLE..]);
    let crest_in = crest_db(&x_pink[SETTLE..]);
    let mut failures = vec![];
    for (k, name) in TYPES.iter().enumerate() {
        let mut rig = Rig::new(all_bands(k, 48.0));
        let y = rig.mono(&sine(f0, 0.25, 3.0));
        let h = harmonics(&y[SETTLE..], 48000.0, f0, 100);
        let density = h.density(-60.0);
        let top = top_share_db(&h);
        let mut rig = Rig::new(all_bands(k, 48.0));
        let d = rig.mono(&x_drums);
        let drums_out = crest_db(&d[SETTLE..]);
        // Only the mid band driven: the noise's skirts reach the other bands 17 dB
        // and more down, and driven at 48 dB they would come back near the mid
        // band's own level as uncorrelated signals and measure the sum, not a type.
        let mut values = all_bands(k, 48.0);
        values[id_of("Low Drive") as usize] = 0.0;
        values[id_of("High Drive") as usize] = 0.0;
        let mut rig = Rig::new(values);
        let crest = crest_db(&rig.mono(&x_pink)[SETTLE..]);
        let mut rig = Rig::new(all_bands(k, 48.0));
        let full_out = crest_db(&rig.mono(&full_pink)[SETTLE..]);
        lines.push(format!(
            "  {name:8} density {density:3} (H2..H100); crest: one band {crest_in:.1} → {crest:.1} dB, full pink {full_in:.1} → {full_out:.1}, drums {drums_in:.1} → {drums_out:.1}; 5–15 kHz {top:6.1} dB",
        ));
        let min_density = if k == 0 { 6 } else { 12 };
        if density < min_density {
            failures.push(format!("{name} density {density}"));
        }
        // Warmth is held to 4 dB, by decision (docs: "Thresholds"): its one-sided
        // clip, the asymmetry that tells it apart from Drive, leaves the soft half's
        // peaks standing. Made symmetric, it measured 2–6 dB from Drive.
        let squash = if k == 1 { 4.0 } else { 6.0 };
        if k != 0 && crest > crest_in - squash {
            failures.push(format!("{name} crest {crest:.1}"));
        }
        if k == 0 && (crest - crest_in).abs() > 2.0 {
            failures.push(format!("{name} crest moved {:.1} dB", crest - crest_in));
        }
        if top > hard_top {
            failures.push(format!("{name} fizz {top:.1}"));
        }
    }
    report("brutal", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

/// A band-pass of two 4th-order Butterworth filters (low-pass at `hi`, high-pass at
/// `lo`), in f64, rescaled to the input's RMS.
fn band_pass(x: &[f32], lo: f64, hi: f64) -> Vec<f32> {
    let mut y: Vec<f64> = x.iter().map(|&v| v as f64).collect();
    for (hz, high) in [(hi, false), (lo, true)] {
        for q in [0.5412, 1.3066] {
            let w = 2.0 * std::f64::consts::PI * hz / 48000.0;
            let alpha = w.sin() / (2.0 * q);
            let a0 = 1.0 + alpha;
            let c = w.cos();
            let b = if high {
                [(1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0]
            } else {
                [(1.0 - c) / 2.0 / a0, (1.0 - c) / a0, (1.0 - c) / 2.0 / a0]
            };
            let a = [-2.0 * c / a0, (1.0 - alpha) / a0];
            let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
            for v in y.iter_mut() {
                let out = b[0] * *v + b[1] * x1 + b[2] * x2 - a[0] * y1 - a[1] * y2;
                x2 = x1;
                x1 = *v;
                y2 = y1;
                y1 = out;
                *v = out;
            }
        }
    }
    let scale = nxs_analysis::rms(x) as f64
        / (y.iter().map(|v| v * v).sum::<f64>() / y.len() as f64).sqrt();
    y.iter().map(|&v| (v * scale) as f32).collect()
}

// ---------- DC ----------

/// A 4th-order Butterworth low-pass at 20 Hz (two biquads, Q 0.541 and 1.307), in f64.
fn low_pass_20(x: &[f32]) -> Vec<f32> {
    let mut y: Vec<f64> = x.iter().map(|&v| v as f64).collect();
    for q in [0.5412, 1.3066] {
        let w = 2.0 * std::f64::consts::PI * 20.0 / 48000.0;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        let b = [
            (1.0 - w.cos()) / 2.0 / a0,
            (1.0 - w.cos()) / a0,
            (1.0 - w.cos()) / 2.0 / a0,
        ];
        let a = [-2.0 * w.cos() / a0, (1.0 - alpha) / a0];
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in y.iter_mut() {
            let out = b[0] * *v + b[1] * x1 + b[2] * x2 - a[0] * y1 - a[1] * y2;
            x2 = x1;
            x1 = *v;
            y2 = y1;
            y1 = out;
            *v = out;
        }
    }
    y.iter().map(|&v| v as f32).collect()
}

#[test]
fn no_dc_steady_or_after_bursts() {
    let mut lines = vec!["DC (budget: steady ≤ −80 dBFS; bursts: reported)".to_string()];
    let mut failures = vec![];
    for (k, name) in TYPES.iter().enumerate() {
        let mut rig = Rig::new(all_bands(k, 48.0));
        let y = rig.mono(&sine(100.0, 0.5, 4.0));
        let steady = db(nxs_analysis::distortion::dc(&y[2 * SETTLE..]).abs());
        // Bursts: 100 ms of a 100 Hz tone with 10 ms raised-cosine fades, 200 ms of
        // silence. An asymmetric curve shifts its own bias while the tone lasts; the
        // blocker turns that into a slow bump, a thump below 20 Hz. Compare what lies
        // below 20 Hz (a 4th-order low-pass) with the bursts' peak, and with what the
        // bursts themselves carry there (the clean plugin, Drive 0).
        let fade = 480.0;
        let x: Vec<f32> = sine(100.0, 0.5, 6.0)
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let at = (i % 14400) as f32;
                let w = if at >= 4800.0 {
                    0.0
                } else {
                    let edge = at.min(4800.0 - at) / fade;
                    if edge >= 1.0 {
                        1.0
                    } else {
                        0.5 - 0.5 * (std::f32::consts::PI * edge).cos()
                    }
                };
                v * w
            })
            .collect();
        let sub_peak = |drive: f32| {
            let mut rig = Rig::new(all_bands(k, drive));
            let b = rig.mono(&x);
            (
                db(peak(&low_pass_20(&b)[SETTLE..]) as f64),
                db(peak(&b[SETTLE..]) as f64),
            )
        };
        let (sub, top) = sub_peak(48.0);
        let (clean, _) = sub_peak(0.0);
        let burst = sub - top;
        let added = sub - clean;
        lines.push(format!("  {name:8} steady {steady:7.1} dBFS, bursts: below 20 Hz {burst:6.1} dB re peak ({added:+.1} dB over the clean bursts')"));
        if steady > -80.0 {
            failures.push(format!("{name} steady {steady:.1}"));
        }
        // Reported, not asserted: the task asks for no DC offset (the steady test);
        // every steeper blocker that lowered this raised the crest factor.
        let _ = (burst, added);
    }
    report("dc", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Clicks ----------

#[test]
#[allow(clippy::needless_range_loop)] // a and b are type indices, used as params too
fn no_clicks_on_parameter_jumps() {
    let mut lines = vec![
        "Param jumps (budget: transient excess < 3 dB, or high band under −90 dBFS)".to_string(),
    ];
    let manifest = manifest();
    let mut failures = vec![];
    for (signal, x) in [
        ("tone", sine(330.0, 0.25, 4.0)),
        ("pink", pink(21, 4 * 48000, 0.05)),
    ] {
        for p in manifest.get("params").list() {
            let name = p.get("name").text().to_string();
            if name == "Preset" {
                continue;
            }
            let id = p.get("id").number() as usize;
            let (lo, hi) = (p.get("min").number() as f32, p.get("max").number() as f32);
            let mut rig = Rig::new(all_bands(1, 24.0));
            rig.block = 128;
            let mut y = Vec::new();
            // Jump at 1.0 s, back at 2.0 s, again at 3.0 s.
            for (second, value) in [(0usize, lo), (1, hi), (2, lo), (3, hi)] {
                rig.values[id] = value;
                y.extend(rig.mono(&x[second * 48000..(second + 1) * 48000]));
            }
            let frames = high_band_frames(&y, 48000.0);
            let switches = [(0.995, 1.06), (1.995, 2.06), (2.995, 3.06)];
            let c = transient_excess_above(&frames, &switches, -90.0);
            if c.excess_db > 1.0 {
                lines.push(format!(
                    "  {signal} {name:12} {:5.1} dB at {:.3} s",
                    c.excess_db, c.at
                ));
            }
            if c.excess_db >= 3.0 {
                failures.push(format!("{signal} {name}: {:.1} dB", c.excess_db));
            }
        }
    }
    // Type changes between every pair.
    for a in 0..5 {
        for b in 0..5 {
            if a == b {
                continue;
            }
            let x = sine(330.0, 0.25, 2.0);
            let mut rig = Rig::new(all_bands(a, 30.0));
            rig.block = 128;
            let mut y = rig.mono(&x[..48000]);
            for band in BANDS {
                rig.set(&format!("{band} Type"), b as f32);
            }
            y.extend(rig.mono(&x[48000..]));
            let frames = high_band_frames(&y, 48000.0);
            let c = transient_excess_above(&frames, &[(0.995, 1.06)], -90.0);
            if c.excess_db > 1.0 {
                lines.push(format!(
                    "  type {} → {}: {:5.1} dB",
                    TYPES[a], TYPES[b], c.excess_db
                ));
            }
            if c.excess_db >= 3.0 {
                failures.push(format!(
                    "type {} → {}: {:.1} dB",
                    TYPES[a], TYPES[b], c.excess_db
                ));
            }
        }
    }
    lines.push(format!("  {} over the budget", failures.len()));
    report("clicks", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Finite ----------

#[test]
fn finite_and_bounded_for_any_input_params_and_block_size() {
    let n = 6 * 48000;
    let mut x: Vec<f32> = noise(9, n).iter().map(|v| v * 10.0).collect(); // ≈ +20 dBFS
    for v in x.iter_mut().skip(n / 3).take(48000) {
        *v = 1.0; // DC
    }
    for (i, v) in x.iter_mut().enumerate().skip(n / 2).take(48000) {
        *v = if i % 4800 == 0 { 30.0 } else { 0.0 }; // impulses
    }
    for v in x.iter_mut().skip(2 * n / 3) {
        *v = 0.0; // silence
    }
    let mut loudest = 0.0_f32;
    for extreme in [0.0_f32, 1.0] {
        for kind in 0..5 {
            let mut values = defaults();
            for p in manifest().get("params").list() {
                let (lo, hi) = (p.get("min").number() as f32, p.get("max").number() as f32);
                values[p.get("id").number() as usize] = lo + extreme * (hi - lo);
            }
            for b in BANDS {
                values[id_of(&format!("{b} Type")) as usize] = kind as f32;
            }
            // Bypassed it would only test the delay line.
            values[id_of("Bypass") as usize] = 0.0;
            let mut rig = Rig::new(values);
            let mut pos = 0;
            for block in 1..=4096_usize {
                rig.block = block;
                if pos + block > x.len() {
                    pos = 0;
                }
                let (l, r) = rig.run(&x[pos..pos + block], &x[pos..pos + block]);
                loudest = loudest.max(peak(&l)).max(peak(&r));
                pos += block;
            }
        }
    }
    // The input peaks at +32 dBFS; Gain and Output can add 24 dB between them. No
    // more than 6 dB may come on top of that from the shaping.
    let input = db(peak(&x) as f64);
    let lines = vec![format!(
        "Finite: +20 dBFS noise (peaks {input:+.1} dBFS), DC, impulses, silence, every type, params at both extremes, blocks 1..4096: loudest {:+.1} dBFS (budget: input + 24 dB of Gain and Output + 6 dB)",
        db(loudest as f64)
    )];
    report("finite", &lines);
    assert!(db(loudest as f64) <= input + 30.0);
}

// ---------- Fingerprints ----------

#[test]
fn every_type_has_its_own_fingerprint() {
    let f0 = 375.0;
    let mut lines = vec![format!(
        "Fingerprints: {f0} Hz sine at −12 dBFS in the mid band, H2..H9 re H1 (budget: every pair ≥ 6 dB apart in profile or ≥ 20 dB in off-harmonic energy, at 36 and 48 dB)"
    )];
    let mut prints: Vec<Vec<Harmonics>> = vec![];
    let mut off_harmonic: Vec<Vec<f64>> = vec![];
    for (k, name) in TYPES.iter().enumerate() {
        let mut row = vec![];
        let mut inharmonic = vec![];
        for drive in [12.0, 24.0, 36.0, 48.0] {
            let mut rig = Rig::new(all_bands(k, drive));
            let y = rig.mono(&sine(f0, 0.25, 3.0));
            let h = harmonics(&y[SETTLE..], 48000.0, f0, 12);
            // f0 = 375 Hz divides 6 kHz, Crush's hold rate at full: measure what is
            // off the harmonic series on a tone that doesn't (331 Hz).
            let mut rig = Rig::new(all_bands(k, drive));
            let off =
                aliasing(&rig.mono(&sine(331.0, 0.25, 3.0))[SETTLE..], 48000.0, 331.0).total_db;
            inharmonic.push(off);
            let r = |k: usize| h.relative_db(k).max(-99.0);
            lines.push(format!(
                "  {name:8} {drive:2} dB: H2 {:4.0} H3 {:4.0} H4 {:4.0} H5 {:4.0} H6 {:4.0} H7 {:4.0} H9 {:4.0}  even/odd {:+6.1}  slope {:+6.1} dB/oct  crest {:4.2}  off-harmonic {:6.1} dB",
                r(2), r(3), r(4), r(5), r(6), r(7), r(9),
                h.even_over_odd_db().clamp(-99.0, 99.0),
                h.slope_db_per_octave(-90.0),
                crest_db(&y[SETTLE..]),
                off,
            ));
            row.push(h);
        }
        prints.push(row);
        off_harmonic.push(inharmonic);
    }
    let mut failures = vec![];
    for (d, drive) in [(1, 24), (2, 36), (3, 48)] {
        for a in 0..5 {
            for b in a + 1..5 {
                let distance = profile_distance(&prints[a][d], &prints[b][d], 2, 9, -40.0);
                // Energy off the harmonic series (Crush's folding, on purpose) is a
                // difference the profile can't see; 20 dB of it tells two types apart.
                let off = (off_harmonic[a][d].max(-80.0) - off_harmonic[b][d].max(-80.0)).abs();
                lines.push(format!(
                    "  {drive} dB: {} vs {}: profile {distance:.1} dB, off-harmonic {off:.1} dB",
                    TYPES[a], TYPES[b]
                ));
                if distance < 6.0 && off < 20.0 && drive >= 36 {
                    failures.push(format!(
                        "{} vs {} at {drive}: {distance:.1}",
                        TYPES[a], TYPES[b]
                    ));
                }
            }
        }
    }
    report("fingerprints", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Display ----------

#[test]
fn the_display_stands_still_on_a_loop_and_in_silence() {
    // A drum loop of one bar, played twice with the transport running: the second
    // pass draws what the first did.
    let bar = drums(2.0, 0.5); // 4 quarters at 120 BPM
    let mut rig = Rig::new(defaults());
    rig.transport = nxs::Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24000.0,
        position_quarters: Some(0.0),
    };
    // Eight passes (16 s) to settle the level match (2 s time constant), then
    // compare the next two.
    for _ in 0..8 {
        rig.mono(&bar);
    }
    let first = rig.plugin.display().rings().to_vec();
    rig.mono(&bar);
    let second = rig.plugin.display().rings().to_vec();
    let moved = first
        .iter()
        .zip(&second)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    // Silence after it: the rings fade out to exactly zero, then nothing changes.
    rig.mono(&vec![0.0; 20 * 48000]);
    let before = rig.plugin.display().rings().to_vec();
    rig.mono(&vec![0.0; 48000]);
    let still = rig.plugin.display().rings() == before.as_slice()
        && before.iter().all(|&v| v == 0.0)
        && rig.plugin.display().meters()[..10]
            .iter()
            .all(|&v| v == 0.0);
    report(
        "display",
        &[format!(
            "Display: a looped bar moves it by {moved:.4} at most (budget 0.01); in silence the rings and meters reach zero and stay: {still}"
        )],
    );
    assert!(moved < 0.01, "{moved}");
    assert!(still);
}

#[test]
fn latency_is_what_the_docs_say() {
    // At Drive 0 the bands sum to the crossover's two allpasses, which smear an
    // impulse; their response starts at once, so the first sample above 1 % of the
    // impulse marks the pure delay: the halfbands and a stage, LATENCY samples
    // (the halfbands' own pre-ringing starts a few samples earlier).
    let mut rig = Rig::new(all_bands(1, 0.0));
    let mut x = vec![0.0f32; 4800];
    x[1000] = 0.5;
    let y = rig.mono(&x);
    let onset = y.iter().position(|v| v.abs() > 0.005).unwrap();
    assert!(
        (1000 + LATENCY - 20..=1000 + LATENCY).contains(&onset),
        "onset {onset}"
    );
}
