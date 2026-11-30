//! Native budgets (design §9 C): no aliasing across the keyboard at 44.1 and 48 kHz.
//!
//! A model with 128 flat harmonics (up to 12.8 kHz at its 100 Hz root) is played from
//! key 24 to 108. Partials above 0.45 fs are dropped, so nothing should fold back;
//! what remains between the harmonics is the oscillators' own error.

use nxs::{Audio, Host, Instrument, Plugin, State, Transport};
use nxs_analysis::aliasing::aliasing;
use nxs_cathulhu::Cathulhu;

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

/// Plain values of all 37 params: plugin.json's defaults, Volume 0 dB, Hold off.
fn params() -> Vec<f32> {
    let mut p = vec![
        0.0, 0.0, 0.0, 0.9, 0.0, 0.0, 0.0, 100.0, 0.0, 14.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
        0.0, // 0..=17
        0.001, 0.3, 1.0, 0.3, 0.0, 0.0, 7.0, 7.0, 0.0, // envelope 18..=26
        5.0, 0.0, 7.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, // LFO 27..=36
    ];
    p.truncate(Cathulhu::NUM_PARAMS as usize);
    p
}

/// The bitstream of an H model: one source, K harmonics at `db`, no noise, two
/// breakpoints 10 s apart (see src/model.rs for the format).
fn flat_model(k: usize, db: f32) -> Vec<u8> {
    let quarter_cents =
        |hz: f64| (4.0 * 1200.0 * (hz / 8.175_798_915_643_707).log2()).round() as u16;
    let mut b = vec![b'C', b'T', b'H', 1, 0, 1, 0, 20];
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&quarter_cents(100.0).to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&[100, 1]);
    b.extend_from_slice(&10000u16.to_le_bytes());
    b.resize(32, 0);
    b.extend_from_slice(&[k as u8, 0, 0, 0]);
    b.extend_from_slice(&quarter_cents(100.0).to_le_bytes());
    b.extend_from_slice(&[0, 255]); // Δt: 0 ms, then 255 ms
    let gain = ((db + 120.0) * 2.0).round() as u8;
    for _ in 0..2 {
        b.push(gain);
        b.extend_from_slice(&0i16.to_le_bytes());
        b.extend(std::iter::repeat_n(0u8, k));
        b.extend(std::iter::repeat_n(255u8, 20));
    }
    b
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= chunk.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    s
}

#[test]
fn no_aliasing_from_key_24_to_108_at_44_1_and_48_khz() {
    let text = base64(&flat_model(128, -30.0));
    let values = [("model", text.as_str())];
    let mut worst = f64::NEG_INFINITY;
    let mut report = Vec::new();
    for rate in [44100.0_f32, 48000.0] {
        for key in (24..=108).step_by(12) {
            let params = params();
            let host = Host::from_values(&params, STOPPED);
            let mut plugin = Cathulhu::new(rate, &host);
            plugin.state_changed(&State::from_values(&values));
            plugin.note_on(key as u8, 100);
            let frames = rate as usize; // 1 s; the steady half is measured
            let input = vec![0.0; 512];
            let mut out = Vec::with_capacity(frames);
            while out.len() < frames {
                let (mut l, mut r) = (vec![0.0; 512], vec![0.0; 512]);
                plugin.process(
                    &host,
                    Audio {
                        in_left: &input,
                        in_right: &input,
                        out_left: &mut l,
                        out_right: &mut r,
                    },
                );
                out.extend_from_slice(&l);
            }
            let f0 = 440.0 * 2f64.powf((key as f64 - 69.0) / 12.0);
            let a = aliasing(&out[frames / 2..], rate as f64, f0);
            report.push(format!(
                "{rate} Hz, key {key}: folded worst {:.1} dB",
                a.folded_worst_db
            ));
            worst = worst.max(a.folded_worst_db);
        }
    }
    println!("{}", report.join("\n"));
    assert!(
        worst <= -90.0,
        "worst folded partial {worst:.1} dB:\n{}",
        report.join("\n")
    );
}
