//! What a tempo step does to an echo, and which way to follow it: jump, glide or
//! crossfade (`docs/nine-lives.md`, Q4).
//!
//! The one host behaviour known so far, read from the test host's source
//! (`worklet.js`), not recorded: a tempo change lands whole at a block boundary. So
//! the echo time steps from a dotted eighth at 120 BPM (375 ms) to one at 140 BPM
//! (321.4 ms) at t = 3 s, and the echo alone (no dry) is measured with `clicks.rs`:
//! the loudest 1 ms high band (above 8 kHz) frame in the change, against its
//! neighbours 3–15 ms either side, with a −90 dBFS floor.
//!
//! cargo run -p nine-lives-lab --release --example time_change -- <out dir> [drum loop.wav]

use nxs_analysis::clicks::{high_band_frames, transient_excess_above};
use nxs_analysis::synth::pink;
use nxs_analysis::{read_wav_stereo, write_wav};
use nxs_dsp::delay::DelayLine;
use std::path::PathBuf;

const RATE: f64 = 48_000.0;
const FROM: f64 = 18_000.0;
const TO: f64 = 48_000.0 * 0.375 * 120.0 / 140.0;
const AT: f64 = 3.0;

#[derive(Clone, Copy)]
enum Follow {
    Jump,
    /// The read position moves linearly to the new time over this many seconds.
    Glide(f64),
    /// Two read heads; the new one fades in over this many seconds. `true`: equal
    /// power (sin/cos), else equal gain (linear).
    Crossfade(f64, bool),
}

fn name(f: Follow) -> String {
    match f {
        Follow::Jump => "jump".into(),
        Follow::Glide(s) => format!("glide {:.0} ms", s * 1000.0),
        Follow::Crossfade(s, p) => format!(
            "crossfade {:.0} ms {}",
            s * 1000.0,
            if p { "equal power" } else { "linear" }
        ),
    }
}

fn echo(x: &[f32], follow: Follow) -> Vec<f32> {
    let mut line = DelayLine::new(FROM as usize + 8);
    let at = (AT * RATE) as usize;
    x.iter()
        .enumerate()
        .map(|(i, &v)| {
            line.push(v);
            let after = i as f64 - at as f64;
            match follow {
                Follow::Jump => line.read(if after >= 0.0 { TO } else { FROM } as f32),
                Follow::Glide(s) => {
                    let t = (after / (s * RATE)).clamp(0.0, 1.0);
                    line.read((FROM + (TO - FROM) * t) as f32)
                }
                Follow::Crossfade(s, power) => {
                    let t = (after / (s * RATE)).clamp(0.0, 1.0);
                    let (old, new) = if power {
                        let a = t * std::f64::consts::FRAC_PI_2;
                        (a.cos(), a.sin())
                    } else {
                        (1.0 - t, t)
                    };
                    (old as f32) * line.read(FROM as f32) + (new as f32) * line.read(TO as f32)
                }
            }
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() >= 2,
        "usage: time_change <out dir> [drum loop.wav]"
    );
    let out = PathBuf::from(&args[1]).join("time-change");
    std::fs::create_dir_all(&out).unwrap();
    let n = (6.0 * RATE) as usize;
    let mut signals: Vec<(&str, Vec<f32>)> = vec![
        (
            "sine 1 kHz",
            (0..n)
                .map(|i| (0.25 * (std::f64::consts::TAU * 1000.0 * i as f64 / RATE).sin()) as f32)
                .collect(),
        ),
        ("pink", pink(41, n, 0.1)),
    ];
    if let Some(path) = args.get(2) {
        let (l, _, _) = read_wav_stereo(path).unwrap();
        signals.push(("drum loop", l[..n.min(l.len())].to_vec()));
    }
    let follows = [
        Follow::Jump,
        Follow::Glide(0.05),
        Follow::Glide(0.2),
        Follow::Crossfade(0.02, false),
        Follow::Crossfade(0.05, false),
        Follow::Crossfade(0.05, true),
    ];
    for (signal, x) in &signals {
        println!("== {signal}");
        for f in follows {
            let y = echo(x, f);
            let frames = high_band_frames(&y, RATE);
            // The change and the 250 ms after it (a glide lasts up to 200 ms).
            let c = transient_excess_above(&frames, &[(AT - 0.005, AT + 0.25)], -90.0);
            println!("  {:<28} {:+6.1} dB at {:.3} s", name(f), c.excess_db, c.at);
            let file = format!(
                "{}-{}.wav",
                signal.replace(' ', "-"),
                name(f).replace(' ', "-")
            );
            write_wav(out.join(file), &y, 48_000).unwrap();
        }
    }
}
