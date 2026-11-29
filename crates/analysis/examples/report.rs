//! Measures a directory of test-script renders (see plugins/nyan-vocalist/bench) and
//! prints one line per measurement, tab-separated, for both Nyan Vocalist versions.
//!
//!   cargo run --release -p nxs-analysis --example report -- <dir>

use nxs_analysis::clicks::{click_excess, high_band_frames, steady_level, transient_excess};
use nxs_analysis::{FormantSettings, aliasing, harmonic_formants, read_wav};
use std::path::Path;

const NOTES: [(&str, f64); 4] = [
    ("C3", 130.81),
    ("C4", 261.63),
    ("C5", 523.25),
    ("C6", 1046.5),
];

fn main() {
    let dir = std::env::args().nth(1).expect("usage: report <dir>");
    let dir = Path::new(&dir);
    let load = |name: &str| {
        let (x, rate) =
            read_wav(dir.join(format!("{name}.wav"))).unwrap_or_else(|e| panic!("{name}: {e}"));
        (x, rate as f64)
    };
    let steady = |x: &[f32], rate: f64| x[(0.4 * rate) as usize..(1.45 * rate) as usize].to_vec();

    println!("# formants (DAP on harmonics, 0.4-1.45 s): F1..F4 Hz / bandwidth Hz");
    for vowel in ["AA", "EE", "OO"] {
        for (note, f0) in NOTES {
            let (x, rate) = load(&format!("sustain_{vowel}_{note}"));
            let found = harmonic_formants(&steady(&x, rate), rate, f0, FormantSettings::default());
            let list: Vec<String> = found
                .iter()
                .take(4)
                .map(|f| format!("{:.0}/{:.0}", f.frequency, f.bandwidth))
                .collect();
            println!("formants\t{vowel}\t{note}\t{}", list.join("\t"));
        }
    }

    println!(
        "# aliasing: off-harmonic power re harmonic power (dB), worst single component re loudest harmonic (dB)"
    );
    for vowel in ["AA", "EE", "OO"] {
        for (note, f0) in NOTES {
            let (x, rate) = load(&format!("sustain_{vowel}_{note}"));
            let a = aliasing(&steady(&x, rate), rate, f0);
            println!(
                "aliasing\t{vowel}\t{note}\toff-harmonic {:.1}\tworst {:.1}\tfolded {:.1}\tfolded-worst {:.1}",
                a.total_db, a.worst_db, a.folded_db, a.folded_worst_db
            );
        }
    }

    println!(
        "# clicks (dB, high band > 8 kHz, 1 ms frames): over-steady = loudest frame in a switch re the steady sound's 99th percentile; transient = frame re its own 3-15 ms neighbourhood"
    );
    {
        // Baseline: the brightest of the three vowels held at C4.
        let baseline = ["AA", "EE", "OO"]
            .iter()
            .map(|v| {
                let (x, rate) = load(&format!("sustain_{v}_C4"));
                steady_level(&high_band_frames(&x, rate), (0.4, 1.45))
            })
            .fold(0.0, f64::max);
        let (x, rate) = load("fast_switch");
        let frames = high_band_frames(&x, rate);
        let switches: Vec<(f64, f64)> = (0..20)
            .map(|i| 0.5 + 0.06 * i as f64)
            .map(|t| (t - 0.002, t + 0.04))
            .collect();
        let c = click_excess(&frames, &switches, baseline);
        let t = transient_excess(&frames, &switches);
        println!(
            "clicks\tfast_switch\tover-steady {:.1} at {:.3} s\ttransient {:.1} at {:.3} s",
            c.excess_db, c.at, t.excess_db, t.at
        );

        // The meter's floor: the same transient measure on steady held vowels, where
        // nothing switches. Anything within this of it is not a click.
        let floor = ["AA", "EE", "OO"]
            .iter()
            .map(|v| {
                let (x, rate) = load(&format!("sustain_{v}_C4"));
                transient_excess(&high_band_frames(&x, rate), &[(0.4, 1.45)]).excess_db
            })
            .fold(f64::MIN, f64::max);
        println!("clicks\tfloor (steady C4 vowels)\ttransient {floor:.1}");

        let (x, rate) = load("legato_phrase");
        let frames = high_band_frames(&x, rate);
        let starts = [0.0, 0.4, 0.8, 1.2, 1.6];
        let switches: Vec<(f64, f64)> =
            starts[1..].iter().map(|&t| (t - 0.002, t + 0.15)).collect();
        let baseline = starts
            .iter()
            .map(|&t| steady_level(&frames, (t + 0.2, t + 0.38)))
            .fold(0.0, f64::max);
        let c = click_excess(&frames, &switches, baseline);
        let t = transient_excess(&frames, &switches);
        println!(
            "clicks\tlegato_phrase\tover-steady {:.1} at {:.3} s\ttransient {:.1} at {:.3} s",
            c.excess_db, c.at, t.excess_db, t.at
        );
    }
}
