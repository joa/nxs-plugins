//! Fingerprints of the candidate static curves, before any band or oversampling code:
//! each curve driven by a sine (and a two-tone) at 384 kHz, so the measurement itself
//! doesn't alias. `cargo run --release -p nxs-cat-a-pult --example curves`

use nxs_analysis::distortion::{Harmonics, crest_db, harmonics, intermodulation, profile_distance};
use nxs_cat_a_pult::curves;
use nxs_dsp::shaper::{Curve, Fold, Rail, Table};
use std::f64::consts::PI;

const RATE: f64 = 384000.0;
const LEN: usize = 1 << 17;

fn render(curve: &dyn Fn(f64) -> f64, peak: f64, tones: &[(f64, f64)]) -> Vec<f32> {
    (0..LEN)
        .map(|i| {
            let t = i as f64 / RATE;
            let x: f64 = tones
                .iter()
                .map(|&(f, a)| a * (2.0 * PI * f * t).sin())
                .sum();
            curve(peak * x) as f32
        })
        .collect()
}

fn main() {
    let triode: Table = curves::warmth_table();
    let drive: Table = curves::drive_table();
    let fold = Fold::new(curves::FOLD_BIAS);
    let rail = Rail {
        high: 1.0,
        low: 0.8,
        knee: 0.15,
    };
    type Shaper<'a> = Box<dyn Fn(f64) -> f64 + 'a>;
    let candidates: Vec<(&str, Shaper)> = vec![
        ("warmth (triode)", Box::new(|u| triode.value(u))),
        ("drive (diode)", Box::new(|u| drive.value(u))),
        ("bite (fold)", Box::new(move |u| fold.value(u))),
        ("rail clip", Box::new(move |u| rail.value(u))),
    ];
    let f0 = 375.0;
    let mut table: Vec<(String, f64, Harmonics)> = Vec::new();
    for (name, curve) in &candidates {
        println!("\n{name}");
        println!(
            "  peak u   H2    H3    H4    H5    H6    H7    H9   H15  even/odd slope dens crest  DC     IMD2   IMD3"
        );
        for peak in [0.5, 2.0, 8.0, 32.0] {
            let y = render(curve.as_ref(), peak, &[(f0, 1.0)]);
            let h = harmonics(&y, RATE, f0, 31);
            let two = render(curve.as_ref(), peak, &[(1000.0, 0.5), (1370.0, 0.5)]);
            let imd = intermodulation(&two, RATE, 1000.0, 1370.0, 5);
            let r = |k| h.relative_db(k).max(-99.0);
            println!(
                "  {peak:5.1} {:5.0} {:5.0} {:5.0} {:5.0} {:5.0} {:5.0} {:5.0} {:5.0}   {:6.1} {:6.1} {:3} {:5.2} {:+.3} {:6.1} {:6.1}",
                r(2),
                r(3),
                r(4),
                r(5),
                r(6),
                r(7),
                r(9),
                r(15),
                h.even_over_odd_db().clamp(-99.0, 99.0),
                h.slope_db_per_octave(-90.0),
                h.density(-60.0),
                crest_db(&y),
                h.dc,
                imd.second_db.max(-99.0),
                imd.third_db.max(-99.0),
            );
            table.push((name.to_string(), peak, h));
        }
    }
    println!("\nprofile distance H2..H9 (dB RMS, floor −40) at each peak:");
    for peak in [2.0, 8.0, 32.0] {
        let at: Vec<&(String, f64, Harmonics)> = table.iter().filter(|t| t.1 == peak).collect();
        for i in 0..at.len() {
            for j in i + 1..at.len() {
                println!(
                    "  u {peak:4.0}  {:16} vs {:16} {:5.1}",
                    at[i].0,
                    at[j].0,
                    profile_distance(&at[i].2, &at[j].2, 2, 9, -40.0)
                );
            }
        }
    }
}
