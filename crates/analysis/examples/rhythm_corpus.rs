//! Phase 0 rhythm measurements on the local source (see `tools/rhythm-machine`).
//!
//!   cargo run --release -p nxs-analysis --example rhythm_corpus -- screen <data dir>
//!   cargo run --release -p nxs-analysis --example rhythm_corpus -- stats <data dir>
//!
//! `screen` detects the onsets of every track in `<data>/audio` and writes them to
//! `<data>/onsets/<id>.csv` (time, strength, loudest band, then the 12-band shape),
//! and prints each track's rolls per minute with the screening rule fixed in
//! `tools/rhythm-machine/README.md`: rolls of the `rhythm` module with a 60 ms
//! sixteenth (every gap under 45 ms), before any tempo is known.
//!
//! `stats` reads the onsets and the beat tracker's downbeats
//! (`<data>/beats/<id>.csv`, one downbeat time per line) for the corpus listed in
//! `<data>/corpus.txt`, and prints the roll, timing and bar-change statistics.
//! Only ids and numbers are printed.

use nxs_analysis::onsets::{OnsetSettings, onsets};
use nxs_analysis::read_wav;
use nxs_analysis::rhythm::{
    BANDS, Curve, Fingerprint, bar_distance, bar_pattern, distance_db, fingerprint, fit_curve,
    grid_residuals, rolls, swing,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Keeps only onsets at or above the track's median strength (with `STRONG` set):
/// a check that rolls aren't grains or textures read as hits.
fn load_onsets(path: &Path) -> (Vec<f64>, Vec<Fingerprint>) {
    let (t, p, s) = load_onsets_all(path);
    if std::env::var("STRONG").is_err() {
        return (t, p);
    }
    let median = percentile(&s, 0.5);
    let keep: Vec<usize> = (0..t.len()).filter(|&i| s[i] >= median).collect();
    (
        keep.iter().map(|&i| t[i]).collect(),
        keep.iter().map(|&i| p[i]).collect(),
    )
}

fn load_onsets_all(path: &Path) -> (Vec<f64>, Vec<Fingerprint>, Vec<f64>) {
    let text = fs::read_to_string(path).unwrap();
    let mut times = Vec::new();
    let mut prints = Vec::new();
    let mut strengths = Vec::new();
    for line in text.lines() {
        let v: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        times.push(v[0]);
        strengths.push(v[1]);
        let mut shape = [0.0; BANDS];
        shape.copy_from_slice(&v[3..3 + BANDS]);
        prints.push(Fingerprint {
            shape,
            level_db: v[3 + BANDS],
            loudest: v[2] as usize,
        });
    }
    (times, prints, strengths)
}

fn screen(data: &Path) {
    let out = data.join("onsets");
    fs::create_dir_all(&out).unwrap();
    let mut ids: Vec<PathBuf> = fs::read_dir(data.join("audio"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    ids.sort();
    // A second worker can run from the other end: tracks already done are skipped.
    if std::env::var("SCREEN_REVERSE").is_ok() {
        ids.reverse();
    }
    for wav in ids {
        let id = wav.file_stem().unwrap().to_string_lossy().to_string();
        let csv = out.join(format!("{id}.csv"));
        if !csv.exists() {
            let (x, rate) = read_wav(&wav).unwrap();
            let rate = rate as f64;
            let found = onsets(&x, rate, &OnsetSettings::default());
            let mut text = String::new();
            for (i, o) in found.iter().enumerate() {
                let next = found.get(i + 1).map_or(0.02, |n| n.time - o.time);
                let p = fingerprint(&x, rate, o.time, next);
                text += &format!("{:.6},{:.3},{}", o.time, o.strength, p.loudest);
                for s in p.shape {
                    text += &format!(",{s:.2}");
                }
                text += &format!(",{:.2}\n", p.level_db);
            }
            fs::write(&csv, text).unwrap();
        }
        let (times, prints) = load_onsets(&csv);
        let minutes = times.last().copied().unwrap_or(1.0) / 60.0;
        let r = rolls(&times, &prints, 0.060);
        println!(
            "{id} onsets/min {:.0} rolls/min {:.2}",
            times.len() as f64 / minutes,
            r.len() as f64 / minutes
        );
    }
}

fn percentile(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    if s.is_empty() {
        return f64::NAN;
    }
    s[((s.len() - 1) as f64 * p).round() as usize]
}

fn stats(data: &Path) {
    let corpus = fs::read_to_string(data.join("corpus.txt")).unwrap();
    let mut all_rolls: Vec<(String, usize, f64, f64, Curve, f64, f64)> = Vec::new();
    let mut all_even = Vec::new();
    let mut lines = Vec::new();
    for id in corpus.split_whitespace() {
        let (times, prints) = load_onsets(&data.join("onsets").join(format!("{id}.csv")));
        let beats = fs::read_to_string(data.join("beats").join(format!("{id}.csv"))).unwrap();
        let downbeats: Vec<f64> = beats.lines().map(|l| l.trim().parse().unwrap()).collect();
        let bar = percentile(
            &downbeats
                .windows(2)
                .map(|w| w[1] - w[0])
                .collect::<Vec<_>>(),
            0.5,
        );
        let sixteenth = bar / 16.0;
        let bpm = 60.0 / (bar / 4.0);

        // Rolls.
        let found = rolls(&times, &prints, sixteenth);
        for r in &found {
            let gaps: Vec<f64> = r
                .hits
                .windows(2)
                .map(|w| times[w[1]] - times[w[0]])
                .collect();
            let fit = fit_curve(&gaps);
            // Where the roll ends, against the grid: the last hit's offset from the
            // nearest sixteenth, as a share of a sixteenth (tracker grid).
            let last = times[*r.hits.last().unwrap()];
            let k = downbeats.partition_point(|d| *d <= last);
            let land = if k > 0 && k < downbeats.len() {
                let b0 = downbeats[k - 1];
                let s = (downbeats[k] - b0) / 16.0;
                let x = (last - b0) / s;
                x - x.round()
            } else {
                f64::NAN
            };
            // The next onset of the same sound after the roll: does the roll lead
            // into it, and how far after the last hit?
            all_rolls.push((
                id.to_string(),
                r.hits.len(),
                fit.first,
                fit.last,
                fit.curve,
                land,
                bpm,
            ));
        }

        // Timing around the grid.
        let placed = grid_residuals(&times, &downbeats);
        let even: Vec<f64> = placed
            .iter()
            .filter(|q| q.sixteenth % 2 == 0)
            .map(|q| q.residual)
            .collect();
        let mut swings = Vec::new();
        let bars = downbeats.len().saturating_sub(1);
        for b in 0..bars {
            let in_bar: Vec<_> = placed.iter().filter(|q| q.bar == b).copied().collect();
            if in_bar.iter().filter(|q| q.sixteenth % 2 == 1).count() >= 3
                && let Some(sw) = swing(&in_bar, sixteenth)
            {
                swings.push(sw);
            }
        }
        all_even.extend(even.iter().copied());

        // Bar changes: classes are low (loudest band below ~300 Hz), mid, high.
        let classes: Vec<usize> = prints
            .iter()
            .map(|p| match p.loudest {
                0..=2 => 0,
                3..=6 => 1,
                _ => 2,
            })
            .collect();
        let patterns: Vec<Vec<(usize, usize)>> = (0..bars)
            .map(|b| bar_pattern(&times, &classes, downbeats[b], downbeats[b + 1]))
            .collect();
        let mut d1 = Vec::new();
        let mut fresh = Vec::new();
        for b in 4..bars {
            if patterns[b].is_empty() {
                continue;
            }
            let d = |k: usize| bar_distance(&patterns[b], &patterns[b - k]);
            d1.push(d(1));
            fresh.push(d(1).min(d(2)).min(d(4)));
        }
        let share =
            |v: &[f64], t: f64| v.iter().filter(|x| **x > t).count() as f64 / v.len().max(1) as f64;
        let mad = percentile(&even.iter().map(|x| x.abs()).collect::<Vec<_>>(), 0.5);
        lines.push(format!(
            "{id}: {bpm:.1} BPM, {bars} bars, {} rolls | even-16th residual: median |r| {:.2} ms, p5..p95 {:+.2}..{:+.2} ms, n {} | swing median {:.3} (bars {}) | bar change d1 median {:.2}, >0.25 {:.0} %, new (vs 1,2,4 back) >0.25 {:.0} %",
            found.len(),
            mad * 1e3,
            percentile(&even, 0.05) * 1e3,
            percentile(&even, 0.95) * 1e3,
            even.len(),
            percentile(&swings, 0.5),
            swings.len(),
            percentile(&d1, 0.5),
            share(&d1, 0.25) * 100.0,
            share(&fresh, 0.25) * 100.0,
        ));
    }
    for l in &lines {
        println!("{l}");
    }

    println!(
        "\nall even-16th residuals: n {}, median |r| {:.2} ms, p5..p95 {:+.2}..{:+.2} ms, p1..p99 {:+.2}..{:+.2} ms",
        all_even.len(),
        percentile(&all_even.iter().map(|x| x.abs()).collect::<Vec<_>>(), 0.5) * 1e3,
        percentile(&all_even, 0.05) * 1e3,
        percentile(&all_even, 0.95) * 1e3,
        percentile(&all_even, 0.01) * 1e3,
        percentile(&all_even, 0.99) * 1e3
    );

    let counts: Vec<f64> = all_rolls.iter().map(|r| r.1 as f64).collect();
    println!("\nrolls: {}", all_rolls.len());
    println!(
        "  hits per roll: p5 {:.0}, median {:.0}, p95 {:.0}, max {:.0}",
        percentile(&counts, 0.05),
        percentile(&counts, 0.5),
        percentile(&counts, 0.95),
        percentile(&counts, 1.0)
    );
    let mut hist = [0usize; 18];
    for c in &counts {
        hist[(*c as usize).min(17)] += 1;
    }
    println!(
        "  histogram (hits: rolls): {:?}",
        hist.iter()
            .enumerate()
            .skip(3)
            .map(|(k, n)| format!("{k}:{n}"))
            .collect::<Vec<_>>()
    );
    // Rates in notes per bar at the track's tempo: a gap g at a sixteenth s is a
    // 1/(16·s/g) note.
    let note = |gap: f64, bpm: f64| 16.0 * (60.0 / bpm / 4.0) / gap;
    let firsts: Vec<f64> = all_rolls.iter().map(|r| note(r.2, r.6)).collect();
    let lasts: Vec<f64> = all_rolls.iter().map(|r| note(r.3, r.6)).collect();
    let gaps_ms: Vec<f64> = all_rolls
        .iter()
        .flat_map(|r| [r.2 * 1e3, r.3 * 1e3])
        .collect();
    println!(
        "  first gap as a note (1/x): p5 {:.0}, median {:.0}, p95 {:.0}; last gap: p5 {:.0}, median {:.0}, p95 {:.0}",
        percentile(&firsts, 0.05),
        percentile(&firsts, 0.5),
        percentile(&firsts, 0.95),
        percentile(&lasts, 0.05),
        percentile(&lasts, 0.5),
        percentile(&lasts, 0.95)
    );
    println!(
        "  gaps in ms (first and last): p5 {:.1}, median {:.1}, p95 {:.1}",
        percentile(&gaps_ms, 0.05),
        percentile(&gaps_ms, 0.5),
        percentile(&gaps_ms, 0.95)
    );
    let ratio: Vec<f64> = all_rolls.iter().map(|r| r.3 / r.2).collect();
    println!(
        "  last/first gap: p5 {:.2}, p25 {:.2}, median {:.2}, p75 {:.2}, p95 {:.2}",
        percentile(&ratio, 0.05),
        percentile(&ratio, 0.25),
        percentile(&ratio, 0.5),
        percentile(&ratio, 0.75),
        percentile(&ratio, 0.95)
    );
    let long: Vec<_> = all_rolls.iter().filter(|r| r.1 >= 5).collect();
    let by = |c: Curve| long.iter().filter(|r| r.4 == c).count();
    println!(
        "  curve, rolls of 5+ hits ({}): constant {}, geometric {}, linear {}; speeding up {}, slowing down {}",
        long.len(),
        by(Curve::Constant),
        by(Curve::Geometric),
        by(Curve::Linear),
        long.iter()
            .filter(|r| r.4 != Curve::Constant && r.3 < r.2)
            .count(),
        long.iter()
            .filter(|r| r.4 != Curve::Constant && r.3 > r.2)
            .count()
    );
    let land: Vec<f64> = all_rolls
        .iter()
        .map(|r| r.5)
        .filter(|x| x.is_finite())
        .collect();
    println!(
        "  last hit from the nearest 16th (share of a 16th): within ±0.1: {:.0} %, ±0.25: {:.0} %",
        land.iter().filter(|x| x.abs() <= 0.1).count() as f64 * 100.0 / land.len() as f64,
        land.iter().filter(|x| x.abs() <= 0.25).count() as f64 * 100.0 / land.len() as f64
    );
    let _ = distance_db;
}

/// One metallic hit found in a track.
struct MetalHit {
    track: String,
    time: f64,
    print: Fingerprint,
    /// (frequency, T60, level dB), by frequency.
    partials: Vec<(f64, f64, f64)>,
    centroid: f64,
    spacing: f64,
}

/// Metallic hits: a clear stretch after the onset (no other onset for 150 ms), most
/// energy above 1 kHz (loudest fingerprint band 6 or up), at least 4 partials that
/// decay as exponentials (r² ≥ 0.8, T60 30 ms to 5 s), and inharmonic: no f0 (a
/// partial divided by 1..4) puts 75 % of the partials within 2 % of its multiples.
fn metal(data: &Path) {
    use nxs_analysis::partials::{even_spacing, partials};
    use nxs_analysis::spectral::centroid;
    // METAL_POOL: look in the whole pool, not only the corpus (clear hits are rare).
    let list = if std::env::var("METAL_POOL").is_ok() {
        "pool-ids.txt"
    } else {
        "corpus.txt"
    };
    let corpus = fs::read_to_string(data.join(list)).unwrap();
    let mut hits: Vec<MetalHit> = Vec::new();
    let mut considered = 0;
    let (mut few, mut not_ringing, mut harmonic_count) = (0, 0, 0);
    let mut ungated: Vec<f64> = Vec::new();
    for id in corpus.split_whitespace() {
        let (times, prints) = load_onsets(&data.join("onsets").join(format!("{id}.csv")));
        let (x, rate) = read_wav(data.join("audio").join(format!("{id}.wav"))).unwrap();
        let rate = rate as f64;
        for i in 0..times.len().saturating_sub(1) {
            let gap = times[i + 1] - times[i];
            if gap < 0.15 || prints[i].loudest < 6 {
                continue;
            }
            considered += 1;
            let found = partials(&x, rate, times[i], gap.min(0.4), 12);
            if found.len() >= 5 {
                let hz: Vec<f64> = found.iter().map(|p| p.hz).collect();
                ungated.push(even_spacing(&hz, 0.03, 80.0));
            }
            if found.len() < 4 {
                few += 1;
            }
            let ringing: Vec<_> = found
                .iter()
                .filter(|p| p.r2 >= 0.8 && (0.03..=5.0).contains(&p.t60))
                .collect();
            if ringing.len() < 4 {
                if found.len() >= 4 {
                    not_ringing += 1;
                }
                continue;
            }
            let hz: Vec<f64> = ringing.iter().map(|p| p.hz).collect();
            let harmonic = hz.iter().any(|&f| {
                (1..=4).any(|n| {
                    let f0 = f / n as f64;
                    f0 > 50.0
                        && hz
                            .iter()
                            .filter(|&&g| ((g / f0) - (g / f0).round()).abs() * f0 <= 0.02 * g)
                            .count() as f64
                            >= 0.75 * hz.len() as f64
                })
            });
            if harmonic {
                harmonic_count += 1;
                continue;
            }
            let start = (times[i] * rate) as usize;
            let end = ((times[i] + 0.05) * rate) as usize;
            let c = centroid(&x[start..end.min(x.len())], rate, (200.0, 20000.0));
            let mut parts: Vec<(f64, f64, f64)> =
                ringing.iter().map(|p| (p.hz, p.t60, p.level_db)).collect();
            parts.sort_by(|a, b| a.0.total_cmp(&b.0));
            hits.push(MetalHit {
                track: id.to_string(),
                time: times[i],
                print: prints[i],
                partials: parts,
                centroid: c,
                spacing: if hz.len() >= 5 {
                    even_spacing(&hz, 0.03, 80.0)
                } else {
                    f64::NAN
                },
            });
        }
    }
    println!(
        "considered {considered} clear bright onsets; {} metallic hits",
        hits.len()
    );
    println!(
        "rejected: fewer than 4 peaks {few}, peaks not decaying as exponentials {not_ringing}, harmonic {harmonic_count}"
    );
    println!(
        "even spacing without the decay gate (onsets with 5+ peaks: {}): >= 0.9: {:.0} %, <= 0.6: {:.0} %, median {:.2}",
        ungated.len(),
        ungated.iter().filter(|s| **s >= 0.9).count() as f64 * 100.0 / ungated.len().max(1) as f64,
        ungated.iter().filter(|s| **s <= 0.6).count() as f64 * 100.0 / ungated.len().max(1) as f64,
        percentile(&ungated, 0.5)
    );
    let per_track: Vec<String> = corpus
        .split_whitespace()
        .map(|id| format!("{id}:{}", hits.iter().filter(|h| h.track == id).count()))
        .collect();
    println!("per track: {}", per_track.join(" "));
    if hits.is_empty() {
        return;
    }
    let counts: Vec<f64> = hits.iter().map(|h| h.partials.len() as f64).collect();
    println!(
        "partials per hit: p10 {:.0}, median {:.0}, p90 {:.0}",
        percentile(&counts, 0.1),
        percentile(&counts, 0.5),
        percentile(&counts, 0.9)
    );
    let cents: Vec<f64> = hits.iter().map(|h| h.centroid).collect();
    println!(
        "centroid 0-50 ms: p10 {:.0}, median {:.0}, p90 {:.0} Hz",
        percentile(&cents, 0.1),
        percentile(&cents, 0.5),
        percentile(&cents, 0.9)
    );
    let lowest: Vec<f64> = hits.iter().map(|h| h.partials[0].0).collect();
    println!(
        "lowest partial: p10 {:.0}, median {:.0}, p90 {:.0} Hz",
        percentile(&lowest, 0.1),
        percentile(&lowest, 0.5),
        percentile(&lowest, 0.9)
    );
    // Ratios to the lowest partial.
    let ratios: Vec<f64> = hits
        .iter()
        .flat_map(|h| {
            h.partials
                .iter()
                .skip(1)
                .map(move |p| p.0 / h.partials[0].0)
        })
        .collect();
    let mut hist = [0usize; 12];
    for r in &ratios {
        hist[((r - 1.0) / 0.5).floor().clamp(0.0, 11.0) as usize] += 1;
    }
    println!("ratios to the lowest partial, in bins of 0.5 from 1.0: {hist:?}");
    println!(
        "ratio p10 {:.2}, median {:.2}, p90 {:.2}",
        percentile(&ratios, 0.1),
        percentile(&ratios, 0.5),
        percentile(&ratios, 0.9)
    );
    let t60: Vec<f64> = hits
        .iter()
        .flat_map(|h| h.partials.iter().map(|p| p.1))
        .collect();
    println!(
        "partial T60: p10 {:.3}, median {:.3}, p90 {:.3} s",
        percentile(&t60, 0.1),
        percentile(&t60, 0.5),
        percentile(&t60, 0.9)
    );
    // Does T60 fall with frequency within a hit? Slope of log T60 on log f.
    let slopes: Vec<f64> = hits
        .iter()
        .map(|h| {
            let pts: Vec<(f64, f64)> = h.partials.iter().map(|p| (p.0.ln(), p.1.ln())).collect();
            let n = pts.len() as f64;
            let mx = pts.iter().map(|p| p.0).sum::<f64>() / n;
            let my = pts.iter().map(|p| p.1).sum::<f64>() / n;
            let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
            pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>() / sxx
        })
        .collect();
    println!(
        "T60 against frequency (log-log slope): p10 {:.2}, median {:.2}, p90 {:.2}",
        percentile(&slopes, 0.1),
        percentile(&slopes, 0.5),
        percentile(&slopes, 0.9)
    );
    let spread: Vec<f64> = hits
        .iter()
        .map(|h| {
            let l: Vec<f64> = h.partials.iter().map(|p| p.1.ln()).collect();
            let m = l.iter().sum::<f64>() / l.len() as f64;
            (l.iter().map(|x| (x - m).powi(2)).sum::<f64>() / l.len() as f64).sqrt()
        })
        .collect();
    println!(
        "spread of ln T60 within a hit: p10 {:.2}, median {:.2}, p90 {:.2}",
        percentile(&spread, 0.1),
        percentile(&spread, 0.5),
        percentile(&spread, 0.9)
    );
    let sp: Vec<f64> = hits
        .iter()
        .map(|h| h.spacing)
        .filter(|s| s.is_finite())
        .collect();
    println!(
        "even spacing (hits with 5+ partials: {}): share >= 0.9: {:.0} %, <= 0.6: {:.0} %, median {:.2}",
        sp.len(),
        sp.iter().filter(|s| **s >= 0.9).count() as f64 * 100.0 / sp.len().max(1) as f64,
        sp.iter().filter(|s| **s <= 0.6).count() as f64 * 100.0 / sp.len().max(1) as f64,
        percentile(&sp, 0.5)
    );

    // Repeats of one sound in one track: hits whose fingerprints are the same sound
    // and whose lowest partial is within 3 %. Variation between repeats.
    let mut cents_dev = Vec::new();
    let mut t60_dev = Vec::new();
    let mut centroid_dev = Vec::new();
    let mut level_dev = Vec::new();
    let mut groups = 0;
    let mut used = vec![false; hits.len()];
    for i in 0..hits.len() {
        if used[i] {
            continue;
        }
        let members: Vec<usize> = (i..hits.len())
            .filter(|&j| {
                !used[j]
                    && hits[j].track == hits[i].track
                    && distance_db(&hits[i].print, &hits[j].print)
                        <= nxs_analysis::rhythm::SAME_SOUND_DB
                    && (hits[j].partials[0].0 / hits[i].partials[0].0 - 1.0).abs() <= 0.03
            })
            .collect();
        for &j in &members {
            used[j] = true;
        }
        if members.len() < 3 {
            continue;
        }
        groups += 1;
        let sd = |v: &[f64]| {
            let m = v.iter().sum::<f64>() / v.len() as f64;
            (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
        };
        let f: Vec<f64> = members
            .iter()
            .map(|&j| 1200.0 * hits[j].partials[0].0.log2())
            .collect();
        let t: Vec<f64> = members
            .iter()
            .map(|&j| hits[j].partials[0].1.ln())
            .collect();
        let c: Vec<f64> = members.iter().map(|&j| hits[j].centroid.ln()).collect();
        let l: Vec<f64> = members.iter().map(|&j| hits[j].print.level_db).collect();
        cents_dev.push(sd(&f));
        t60_dev.push(sd(&t) * 100.0);
        centroid_dev.push(sd(&c) * 100.0);
        level_dev.push(sd(&l));
    }
    println!("repeated metal sounds (3+ hits, same track): {groups} groups");
    if groups > 0 {
        println!(
            "  between repeats (SD): lowest partial p50 {:.1} / p90 {:.1} cents; its T60 p50 {:.0} / p90 {:.0} %; centroid p50 {:.1} / p90 {:.1} %; level p50 {:.1} / p90 {:.1} dB",
            percentile(&cents_dev, 0.5),
            percentile(&cents_dev, 0.9),
            percentile(&t60_dev, 0.5),
            percentile(&t60_dev, 0.9),
            percentile(&centroid_dev, 0.5),
            percentile(&centroid_dev, 0.9),
            percentile(&level_dev, 0.5),
            percentile(&level_dev, 0.9)
        );
    }
    let _ = hits.iter().map(|h| h.time).sum::<f64>();
}

/// Null controls for the `stats` figures: each against what onsets unrelated to the
/// grid, or bars unrelated to each other, would give under the same definitions.
fn nulls(data: &Path) {
    use nxs_analysis::rhythm::{grid_fits, grid_residuals_within};
    let corpus = fs::read_to_string(data.join("corpus.txt")).unwrap();
    let mut land_all = Vec::new();
    let mut gap_units = Vec::new();
    let mut gaps_ms = Vec::new();
    for id in corpus.split_whitespace() {
        let (times, prints) = load_onsets(&data.join("onsets").join(format!("{id}.csv")));
        let beats = fs::read_to_string(data.join("beats").join(format!("{id}.csv"))).unwrap();
        let downbeats: Vec<f64> = beats.lines().map(|l| l.trim().parse().unwrap()).collect();
        let fits = grid_fits(&times, &downbeats);
        let sixteenth = percentile(&fits.iter().map(|g| g.period).collect::<Vec<_>>(), 0.5);

        // 1. Residuals over the whole ±½ sixteenth: a peak at 0 above a flat floor?
        let placed = grid_residuals_within(&times, &downbeats, 0.5);
        let mut hist = [0.0f64; 20];
        for q in &placed {
            let x = (q.residual / sixteenth).clamp(-0.4999, 0.4999);
            hist[((x + 0.5) * 20.0) as usize] += 1.0;
        }
        let total: f64 = hist.iter().sum();
        let floor = (hist[..4].iter().sum::<f64>() + hist[16..].iter().sum::<f64>()) / 8.0;
        let peak = (hist[9] + hist[10]) / 2.0;
        // The excess over the floor within ±0.3: its share and its spread.
        let (mut mass, mut m2) = (0.0, 0.0);
        for (b, h) in hist.iter().enumerate().take(16).skip(4) {
            let x = ((b as f64 + 0.5) / 20.0 - 0.5) * sixteenth * 1e3;
            let e = (h - floor).max(0.0);
            mass += e;
            m2 += e * x * x;
        }
        let sd = if mass > 0.0 {
            (m2 / mass).sqrt()
        } else {
            f64::NAN
        };

        // 2. Roll endings against the fitted grid (chance: 20 % within ±0.1, 50 % within ±0.25).
        let found = rolls(&times, &prints, sixteenth);
        let mut land = Vec::new();
        for r in &found {
            let t = times[*r.hits.last().unwrap()];
            if let Some(g) = fits.iter().find(|g| t >= g.start && t < g.end) {
                let x = (t - g.offset) / g.period;
                land.push(x - x.round());
            }
            for w in r.hits.windows(2) {
                let gap = times[w[1]] - times[w[0]];
                gaps_ms.push(gap * 1e3);
                gap_units.push(gap / sixteenth);
            }
        }
        land_all.extend(land.iter().copied());
        let share = |v: &[f64], w: f64| {
            v.iter().filter(|x| x.abs() <= w).count() as f64 * 100.0 / v.len().max(1) as f64
        };

        // 3. Bar change against a distant bar (half the track away).
        let bars = downbeats.len().saturating_sub(1);
        let classes: Vec<usize> = prints
            .iter()
            .map(|p| match p.loudest {
                0..=2 => 0,
                3..=6 => 1,
                _ => 2,
            })
            .collect();
        let patterns: Vec<Vec<(usize, usize)>> = (0..bars)
            .map(|b| bar_pattern(&times, &classes, downbeats[b], downbeats[b + 1]))
            .collect();
        let (mut d1, mut dn) = (Vec::new(), Vec::new());
        for b in 1..bars {
            let far = (b + bars / 2) % bars;
            if patterns[b].is_empty() || patterns[far].is_empty() || far.abs_diff(b) < 8 {
                continue;
            }
            d1.push(bar_distance(&patterns[b], &patterns[b - 1]));
            dn.push(bar_distance(&patterns[b], &patterns[far]));
        }
        println!(
            "{id}: residuals peak/floor {:.1} (flat = 1), excess {:.0} % of onsets, excess SD {:.1} ms | roll ends ±0.1: {:.0} % (chance 20), ±0.25: {:.0} % (chance 50), n {} | bar d1 median {:.2} vs distant {:.2}",
            peak / floor.max(1e-9),
            100.0 * (mass / total),
            sd,
            share(&land, 0.1),
            share(&land, 0.25),
            land.len(),
            percentile(&d1, 0.5),
            percentile(&dn, 0.5)
        );
    }
    let share = |v: &[f64], w: f64| {
        v.iter().filter(|x| x.abs() <= w).count() as f64 * 100.0 / v.len().max(1) as f64
    };
    println!(
        "all roll ends ±0.1: {:.0} % (chance 20), ±0.25: {:.0} % (chance 50)",
        share(&land_all, 0.1),
        share(&land_all, 0.25)
    );

    // 4. Roll gaps on note values of the track's tempo, against the same set shifted
    //    to the geometric midpoints between them (where nothing should cluster).
    let notes: [f64; 7] = [
        1.0 / 2.0,
        1.0 / 3.0,
        1.0 / 4.0,
        1.0 / 6.0,
        1.0 / 8.0,
        1.0 / 12.0,
        1.0 / 16.0,
    ];
    let near = |set: &[f64]| {
        gap_units
            .iter()
            .filter(|u| set.iter().any(|n| (*u / n).ln().abs() <= 0.05))
            .count() as f64
            * 100.0
            / gap_units.len() as f64
    };
    let mids: Vec<f64> = notes.windows(2).map(|w| (w[0] * w[1]).sqrt()).collect();
    println!(
        "roll gaps on note values (±5 %): {:.0} % on 1/32..1/256 (7 values), {:.0} % on the 6 midpoints between them",
        near(&notes),
        near(&mids)
    );
    for (n, label) in notes
        .iter()
        .zip(["1/32", "1/48", "1/64", "1/96", "1/128", "1/192", "1/256"])
    {
        println!(
            "  {label}: {:.1} %",
            gap_units
                .iter()
                .filter(|u| (*u / n).ln().abs() <= 0.05)
                .count() as f64
                * 100.0
                / gap_units.len() as f64
        );
    }
    println!(
        "roll gaps under 10 ms (not validated): {:.0} %",
        gaps_ms.iter().filter(|g| **g < 10.0).count() as f64 * 100.0 / gaps_ms.len() as f64
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let cmd = args.next().expect("screen | stats");
    let data = PathBuf::from(args.next().expect("<data dir>"));
    match cmd.as_str() {
        "screen" => screen(&data),
        "stats" => stats(&data),
        "metal" => metal(&data),
        "nulls" => nulls(&data),
        _ => panic!("screen | stats"),
    }
}
