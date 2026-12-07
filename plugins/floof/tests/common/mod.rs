//! Shared by Floof's native tests: the synthetic corpus (design §14, committed) and a
//! renderer that drives the plugin as the host does.
#![allow(dead_code)]

use nxs::{Audio, Host, Plugin, Transport};
use nxs_dsp::Noise;
use nxs_floof::{Floof, params};
use std::f64::consts::PI;
use std::path::PathBuf;

/// Measured values, printed and kept in target/budgets/floof-<name>.txt, so
/// `make check` shows them although cargo hides the output of passing tests. Written
/// when dropped, so a failing test's numbers are kept too.
pub struct Report {
    name: &'static str,
    lines: Vec<String>,
}

impl Report {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            lines: Vec::new(),
        }
    }
    pub fn line(&mut self, text: String) {
        println!("{text}");
        self.lines.push(text);
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/budgets");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join(format!("floof-{}.txt", self.name)),
            self.lines.join(
                "
",
            ) + "
",
        );
    }
}

/// `say!(report, "...", args)`: a line of the report.
macro_rules! say {
    ($r:expr, $($t:tt)*) => {
        $r.line(format!($($t)*))
    };
}

pub const RATE: f32 = 48_000.0;
pub const LATENCY: usize = 2560;

/// The defaults of plugin.json, with every effect at zero: Floof's null setting.
pub fn null_params() -> Vec<f32> {
    let mut p = vec![0.0; Floof::NUM_PARAMS as usize];
    p[params::SMEAR as usize] = 0.0;
    p[params::SMEAR_NOTE as usize] = 14.0;
    p[params::TILT as usize] = -0.3;
    p[params::MIX as usize] = 1.0;
    p
}

pub fn transport() -> Transport {
    Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24_000.0,
        position_quarters: Some(0.0),
    }
}

/// Renders `input` (stereo) through a fresh instance in blocks of `block`. `change`
/// may edit the params before each block (given the block's start sample).
pub fn render_with(
    params: &[f32],
    left: &[f32],
    right: &[f32],
    block: usize,
    mut change: impl FnMut(usize, &mut Vec<f32>),
) -> (Vec<f32>, Vec<f32>) {
    let mut p = params.to_vec();
    let mut plugin = Floof::new(RATE, &Host::from_values(&p, transport()));
    let (mut out_l, mut out_r) = (vec![0.0; left.len()], vec![0.0; left.len()]);
    let mut at = 0;
    while at < left.len() {
        let n = block.min(left.len() - at);
        change(at, &mut p);
        let host = Host::from_values(&p, transport());
        plugin.process(
            &host,
            Audio {
                in_left: &left[at..at + n],
                in_right: &right[at..at + n],
                out_left: &mut out_l[at..at + n],
                out_right: &mut out_r[at..at + n],
            },
        );
        at += n;
    }
    (out_l, out_r)
}

pub fn render(params: &[f32], left: &[f32], right: &[f32], block: usize) -> (Vec<f32>, Vec<f32>) {
    render_with(params, left, right, block, |_, _| {})
}

pub fn samples(seconds: f64) -> usize {
    (seconds * RATE as f64).round() as usize
}

pub fn sine(hz: f64, seconds: f64, amp: f32) -> Vec<f32> {
    (0..samples(seconds))
        .map(|i| amp * (2.0 * PI * hz * i as f64 / RATE as f64).sin() as f32)
        .collect()
}

/// A harmonic tone (1/h amplitudes, 12 harmonics) with a gentle 5 ms attack.
pub fn harmonic(f0: f64, seconds: f64, amp: f32) -> Vec<f32> {
    let n = samples(seconds);
    (0..n)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            let mut v = 0.0;
            for h in 1..=12 {
                let f = f0 * h as f64;
                if f < 0.45 * RATE as f64 {
                    v += (2.0 * PI * f * t).sin() / h as f64;
                }
            }
            let attack = (t / 0.005).min(1.0);
            let release = ((n - i) as f64 / (0.005 * RATE as f64)).min(1.0);
            (amp as f64 * 0.5 * v * attack * release) as f32
        })
        .collect()
}

/// The corpus's synthetic melody: 8 notes of a harmonic tone, 0.25 s each.
pub fn melody(amp: f32) -> Vec<f32> {
    let notes = [60, 62, 64, 67, 69, 67, 64, 62];
    notes
        .iter()
        .flat_map(|&m| harmonic(440.0 * 2f64.powf((m as f64 - 69.0) / 12.0), 0.25, amp))
        .collect()
}

/// A harmonic pad: a minor chord of harmonic tones, held.
pub fn pad(seconds: f64, amp: f32) -> Vec<f32> {
    let mut x = vec![0.0f32; samples(seconds)];
    for m in [57, 60, 64, 69] {
        let f = 440.0 * 2f64.powf((m as f64 - 69.0) / 12.0);
        for (a, b) in x.iter_mut().zip(harmonic(f, seconds, amp / 3.0)) {
            *a += b;
        }
    }
    x
}

pub fn chirp(f0: f64, f1: f64, seconds: f64, amp: f32) -> Vec<f32> {
    let n = samples(seconds);
    let k = (f1 / f0).ln() / seconds;
    (0..n)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            let phase = 2.0 * PI * f0 * ((k * t).exp() - 1.0) / k;
            amp * phase.sin() as f32
        })
        .collect()
}

pub fn noise(seconds: f64, amp: f32, seed: u32) -> Vec<f32> {
    let mut g = Noise::new(seed);
    (0..samples(seconds)).map(|_| amp * g.white()).collect()
}

/// Gaussian white noise with RMS `rms`.
pub fn gaussian(seconds: f64, rms: f32, seed: u32) -> Vec<f32> {
    let mut g = Noise::new(seed);
    (0..samples(seconds)).map(|_| rms * g.gaussian()).collect()
}

pub fn impulse(seconds: f64, at: f64) -> Vec<f32> {
    let mut x = vec![0.0; samples(seconds)];
    x[samples(at)] = 1.0;
    x
}

pub fn click_train(seconds: f64, hz: f64, amp: f32) -> Vec<f32> {
    let mut x = vec![0.0; samples(seconds)];
    let period = RATE as f64 / hz;
    let mut t = 0.0;
    while (t as usize) < x.len() {
        x[t as usize] = amp;
        t += period;
    }
    x
}

pub fn add(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

/// The mono corpus, named: (name, signal).
pub fn mono_corpus() -> Vec<(&'static str, Vec<f32>)> {
    let bin = RATE as f64 / 2048.0;
    vec![
        ("sine on bin", sine(40.0 * bin, 3.0, 0.5)),
        ("sine off bin", sine(440.0, 3.0, 0.5)),
        (
            "sines 1 Hz apart",
            add(&sine(440.0, 3.0, 0.25), &sine(441.0, 3.0, 0.25)),
        ),
        (
            "minor third",
            add(&sine(220.0, 3.0, 0.25), &sine(261.63, 3.0, 0.25)),
        ),
        ("chirp", chirp(50.0, 15_000.0, 3.0, 0.5)),
        ("impulse", impulse(3.0, 1.0)),
        ("click train", click_train(3.0, 8.0, 0.8)),
        ("white noise", noise(3.0, 0.3, 1)),
        ("silence", vec![0.0; samples(3.0)]),
        ("melody", melody(0.5)),
        ("pad", pad(3.0, 0.5)),
    ]
}

/// The stereo corpus: (name, left, right).
pub fn stereo_corpus() -> Vec<(&'static str, Vec<f32>, Vec<f32>)> {
    let s = sine(440.0, 3.0, 0.5);
    vec![
        ("hard-left sine", s.clone(), vec![0.0; s.len()]),
        ("anti-phase sine", s.clone(), s.iter().map(|v| -v).collect()),
        ("decorrelated noise", noise(3.0, 0.3, 2), noise(3.0, 0.3, 3)),
    ]
}

pub fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-30).log10()
}

/// `y` against `x` delayed by `delay`: the residual, from `from` on.
pub fn residual(x: &[f32], y: &[f32], delay: usize, from: usize) -> Vec<f32> {
    (from.max(delay)..y.len())
        .map(|i| y[i] - x[i - delay])
        .collect()
}
