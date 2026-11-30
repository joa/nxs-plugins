//! The plugin's own fit, for tools: reads corrections (31 dB values per line, one
//! line per curve) on stdin and prints, per line, the response of the four fitted
//! filters at the band centres, exactly as the plugin computes them (matched digital
//! filters at 48 kHz, the plugin's band weights, its ±6 dB gain limit per filter).
//! The per-band clamp and the dead zone are not applied: this is the fit alone.
//!
//!   echo "<31 values>" | cargo run --release -p nxs-final-cat-pro --example fit

use nxs_dsp::spectrum::BANDS;
use nxs_final_cat_pro::matching::{fit, fit_weights, response};
use std::io::BufRead;

fn main() {
    let weights = fit_weights();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        let values: Vec<f32> = line
            .split_whitespace()
            .map(|v| v.parse().expect("a number"))
            .collect();
        assert_eq!(values.len(), BANDS, "31 values per line");
        let mut target = [0.0; BANDS];
        target.copy_from_slice(&values);
        let gains = fit(&target, &weights, 48000.0);
        let mut out = [0.0; BANDS];
        response(&gains, 48000.0, &mut out);
        let text: Vec<String> = out.iter().map(|v| format!("{v:.4}")).collect();
        println!("{}", text.join(" "));
    }
}
