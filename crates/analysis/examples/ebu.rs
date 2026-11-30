//! Prints the measured value of every synthesisable EBU Tech 3341/3342 case next to
//! its expectation (the tests in `src/loudness.rs` assert the tolerances).
//!
//!   cargo run --release -p nxs-analysis --example ebu

use nxs_analysis::loudness::loudness;
use std::f64::consts::PI;

const RATE: f32 = 48000.0;

fn tones(segments: &[(f64, f64)]) -> Vec<f32> {
    let mut out = Vec::new();
    let mut n = 0usize;
    for &(seconds, db) in segments {
        for _ in 0..(seconds * RATE as f64).round() as usize {
            let a = 10f64.powf(db / 20.0);
            out.push((a * (2.0 * PI * 1000.0 * n as f64 / RATE as f64).sin()) as f32);
            n += 1;
        }
    }
    out
}

fn sine(divisor: f64, amplitude: f64, phase_deg: f64) -> Vec<f32> {
    let len = RATE as usize;
    let fade = (0.01 * RATE) as usize;
    (0..len)
        .map(|n| {
            let taper = (n.min(len - 1 - n) as f64 / fade as f64).min(1.0);
            (taper * amplitude * (2.0 * PI * n as f64 / divisor + phase_deg.to_radians()).sin())
                as f32
        })
        .collect()
}

fn main() {
    let integrated = |segments: &[(f64, f64)]| {
        let x = tones(segments);
        loudness(&x, &x, RATE)
    };
    println!("Tech 3341 (expected ±0.1 LU unless noted)");
    for (case, segments, expected) in [
        (1, vec![(20.0, -23.0)], -23.0),
        (2, vec![(20.0, -33.0)], -33.0),
        (3, vec![(10.0, -36.0), (60.0, -23.0), (10.0, -36.0)], -23.0),
        (
            4,
            vec![
                (10.0, -72.0),
                (10.0, -36.0),
                (60.0, -23.0),
                (10.0, -36.0),
                (10.0, -72.0),
            ],
            -23.0,
        ),
        (5, vec![(20.0, -26.0), (20.1, -20.0), (20.0, -26.0)], -23.0),
    ] {
        let r = integrated(&segments);
        println!(
            "  case {case}: I = {:.2} LUFS (expected {expected})",
            r.integrated
        );
    }
    let mut segments = Vec::new();
    for _ in 0..5 {
        segments.push((1.34, -20.0));
        segments.push((1.66, -30.0));
    }
    let r = integrated(&segments);
    let inside = &r.short_term[..r.short_term.len() - 15];
    let (lo, hi) = inside
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    println!("  case 9: S from {lo:.2} to {hi:.2} LUFS after 3 s (expected -23.0)");
    println!("Tech 3341 true peak (expected +0.2/-0.4 dB)");
    for (case, d, a, p, expected) in [
        (15, 4.0, 0.5, 0.0, -6.0),
        (16, 4.0, 0.5, 45.0, -6.0),
        (17, 6.0, 0.5, 60.0, -6.0),
        (18, 8.0, 0.5, 67.5, -6.0),
        (19, 4.0, 1.41, 45.0, 3.0),
    ] {
        let x = sine(d, a, p);
        println!(
            "  case {case}: {:.2} dBTP (expected {expected})",
            loudness(&x, &x, RATE).true_peak
        );
    }
    println!("Tech 3342 (expected ±1 LU)");
    for (case, levels, expected) in [
        (1, vec![-20.0, -30.0], 10.0),
        (2, vec![-20.0, -15.0], 5.0),
        (3, vec![-40.0, -20.0], 20.0),
        (4, vec![-50.0, -35.0, -20.0, -35.0, -50.0], 15.0),
    ] {
        let segments: Vec<(f64, f64)> = levels.iter().map(|&l| (20.0, l)).collect();
        println!(
            "  case {case}: LRA = {:.2} LU (expected {expected})",
            integrated(&segments).range
        );
    }
}
