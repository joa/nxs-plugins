//! How far LPC formants (Praat's method) land on broadband input through a known
//! cascade: pink and white noise, several seeds. Prints the error of each formant.
use nxs_analysis::formants::{FormantSettings, formants};
use nxs_analysis::synth::{Resonance, pink, resonate};

fn main() {
    let rate = 48_000.0;
    let known = [
        (700.0, 60.0),
        (1220.0, 90.0),
        (2600.0, 120.0),
        (3300.0, 150.0),
        (4200.0, 200.0),
    ];
    for kind in ["pink", "white"] {
        for seed in [11, 12, 13, 14] {
            let src: Vec<f32> = if kind == "pink" {
                pink(seed, 2 * 48_000, 0.1)
            } else {
                nxs_analysis::noise_signal(seed, 2 * 48_000)
            };
            let mut x: Vec<f64> = src.iter().map(|&v| v as f64).collect();
            for (f, b) in known {
                resonate(&mut x, Resonance::new(f, b), rate);
            }
            let x: Vec<f32> = x.iter().map(|&v| v as f32).collect();
            let found = formants(&x[9600..], rate, FormantSettings::default());
            let errors: Vec<String> = known
                .iter()
                .enumerate()
                .map(|(k, (f, _))| {
                    format!(
                        "{:+.2}%",
                        (found.get(k).map(|v| v.frequency).unwrap_or(0.0) / f - 1.0) * 100.0
                    )
                })
                .collect();
            println!("{kind} seed {seed}: {}", errors.join(" "));
        }
    }
}
