//! Where Saturate's time goes, natively: the 2× halfband pair, and tanh ADAA.
use nxs_dsp::TanhAdaa;
use nxs_dsp::oversample::{Down, Up, halfband};
use nxs_dsp::shaper::{Adaa, Table};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let n = 4_800_000;
    let x: Vec<f32> = (0..n)
        .map(|i| 4.0 * (i as f32 * 0.01).sin() * (-((i % 3000) as f32) / 1440.0).exp())
        .collect();
    let taps = halfband(27, 60.0);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        let (a, b) = up.process(v as f64);
        acc += down.process(a, b);
    }
    black_box(acc);
    let filters = t.elapsed().as_secs_f64();
    let mut s = TanhAdaa::default();
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        acc += s.tick(v) + s.tick(v * 0.9);
    }
    black_box(acc);
    let adaa = t.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        acc += v.tanh() + (v * 0.9).tanh();
    }
    black_box(acc);
    let tanh = t.elapsed().as_secs_f64();
    let table = Table::new(f64::tanh, 4.0, 1.0 / 64.0, 16.0, 1.0 / 8.0);
    let mut a = Adaa::default();
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        acc += a.tick(&table, v as f64) + a.tick(&table, v as f64 * 0.9);
    }
    black_box(acc);
    println!(
        "two table ADAA ticks {:.1} ns",
        t.elapsed().as_secs_f64() / n as f64 * 1e9
    );
    let mut c = nxs_dsp::Saturator::default();
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        acc += c.tick(v) + c.tick(v * 0.9);
    }
    black_box(acc);
    println!(
        "two cubic ADAA ticks {:.1} ns",
        t.elapsed().as_secs_f64() / n as f64 * 1e9
    );
    let t = Instant::now();
    let mut acc = 0.0;
    for &v in &x {
        let w = v * 0.9;
        acc += v / (1.0 + v * v).sqrt() + w / (1.0 + w * w).sqrt();
    }
    black_box(acc);
    println!(
        "two x/sqrt(1+x²) {:.1} ns",
        t.elapsed().as_secs_f64() / n as f64 * 1e9
    );
    println!(
        "per sample: filters {:.1} ns, two ADAA ticks {:.1} ns, two tanh {:.1} ns",
        filters / n as f64 * 1e9,
        adaa / n as f64 * 1e9,
        tanh / n as f64 * 1e9
    );
}
