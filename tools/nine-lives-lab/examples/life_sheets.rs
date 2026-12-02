//! Life sheets: every candidate life, measured as the repo's code stands
//! (`docs/nine-lives.md`, Phase 0 step 3).
//!
//! For each life and setting:
//! - exponential-sweep response at −30, −12 and 0 dBFS: gain at 100 Hz, 1, 5 and
//!   10 kHz, the peak of |H| from 20 Hz to 20 kHz, H2 and H3 at 100 Hz and 1 kHz;
//! - DC on a steady 100 Hz sine at −12 dBFS;
//! - latency: the first sample of an impulse's answer above −60 dB of its peak;
//! - broadband: pink noise at −20 dBFS RMS, loudness change (LU) and output peak;
//! - CPU: native ns per stereo sample (the wasm figure comes with the build);
//! - for the quantisers, the tail in a feedback loop.
//!
//! cargo run -p nine-lives-lab --release --example life_sheets

mod common;

use common::*;
use nxs_analysis::echoes::window_loudness;
use nxs_analysis::sweep::Sweep;
use nxs_analysis::synth::pink;
use nxs_nyan_vocalist::phonemes::Row;
use nxs_whiskers::materials::Material;
use std::fmt::Write as _;
use std::time::Instant;

const RATE: f32 = 48_000.0;

struct Line {
    name: String,
    text: String,
    peak_quiet_db: f64,
    peak_loud_db: f64,
}

fn db(x: f64) -> f64 {
    20.0 * x.abs().max(1e-12).log10()
}

fn measure(make: &dyn Fn() -> Box<dyn Life>, ir_seconds: f64, sweep: &Sweep) -> Line {
    let rate = RATE as f64;
    let name = make().name();
    let mut t = String::new();
    let mut peaks = [0.0; 3];
    for (i, level) in [-30.0, -12.0, 0.0].into_iter().enumerate() {
        let a = 10f64.powf(level / 20.0);
        let x = sweep.render(a, ir_seconds + 0.2);
        let mut life = make();
        let y = run_mono(life.as_mut(), &x);
        let r = sweep.analyse(&y, a, 3, ir_seconds);
        let (phz, pdb) = r.peak_db(20.0, 20_000.0);
        peaks[i] = pdb;
        let _ = writeln!(
            t,
            "  {level:>4} dBFS: gain 100 Hz {:+6.1}, 1k {:+6.1}, 5k {:+6.1}, 10k {:+6.1} dB; peak {pdb:+6.1} dB at {phz:>6.0} Hz; H2/H3 at 100 Hz {:>5.0}/{:>5.0}, at 1k {:>5.0}/{:>5.0} dB\n",
            r.gain_db(100.0),
            r.gain_db(1000.0),
            r.gain_db(5000.0),
            r.gain_db(10_000.0),
            r.harmonic_db(2, 100.0).max(-120.0),
            r.harmonic_db(3, 100.0).max(-120.0),
            r.harmonic_db(2, 1000.0).max(-120.0),
            r.harmonic_db(3, 1000.0).max(-120.0),
        );
    }

    // DC on a steady sine: the mean over whole periods of the last second.
    let sine: Vec<f32> = (0..(2.0 * rate) as usize)
        .map(|i| (0.25 * (std::f64::consts::TAU * 100.0 * i as f64 / rate).sin()) as f32)
        .collect();
    let mut life = make();
    let y = run_mono(life.as_mut(), &sine);
    let tail = &y[rate as usize..];
    let dc = tail.iter().map(|&v| v as f64).sum::<f64>() / tail.len() as f64;

    // Latency.
    let mut imp = vec![0.0f32; rate as usize];
    imp[0] = 0.5;
    let mut life = make();
    let y = run_mono(life.as_mut(), &imp);
    let top = y.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let latency = y
        .iter()
        .position(|v| v.abs() > 1e-3 * top)
        .unwrap_or(usize::MAX);

    // Broadband: pink at −20 dBFS RMS, loudness change over the last 5 s.
    let x = pink(21, (6.0 * rate) as usize, 0.1);
    let mut life = make();
    let (yl, yr) = run(life.as_mut(), &x, &x);
    let start = rate as usize;
    let span = x.len() - start;
    let lin = window_loudness(&x, &x, rate, start, span, 1)[0];
    let lout = window_loudness(&yl, &yr, rate, start, span, 1)[0];
    let out_peak = yl.iter().chain(&yr).fold(0.0f32, |m, v| m.max(v.abs()));

    // CPU: 10 s of stereo pink, best of three.
    let x = pink(22, (10.0 * rate) as usize, 0.1);
    let mut best = f64::MAX;
    for _ in 0..3 {
        let mut life = make();
        let (mut l, mut r) = (x.clone(), x.clone());
        let started = Instant::now();
        for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            life.process(a, b);
        }
        best = best.min(started.elapsed().as_secs_f64());
        std::hint::black_box(&l);
    }
    let ns = best * 1e9 / x.len() as f64;
    let _ = writeln!(
        t,
        "  DC {:>6.0} dBFS; latency {} samples; pink −20 dBFS: {:+5.1} LU, peak {:+5.1} dBFS; CPU {:.1} ns/sample = {:.3} % of real time at 48 kHz (native)",
        db(dc),
        latency,
        lout - lin,
        db(out_peak as f64),
        ns,
        ns * RATE as f64 * 1e-9 * 100.0,
    );
    Line {
        name,
        text: t,
        peak_quiet_db: peaks[0],
        peak_loud_db: peaks[0].max(peaks[1]).max(peaks[2]),
    }
}

/// A quantiser in a feedback loop: y[n] = life(x[n] + g·y[n − D]), D = 250 ms.
/// When (if ever) does the tail become exactly zero for good?
fn loop_tail(make: &dyn Fn() -> Box<dyn Life>, g: f32, amplitude: f32) -> String {
    let rate = RATE as usize;
    let d = rate / 4;
    let n = 20 * rate;
    let mut y = vec![0.0f32; n];
    let mut life = make();
    let mut pos = 0;
    while pos < n {
        let len = 64.min(n - pos);
        let mut l: Vec<f32> = (pos..pos + len)
            .map(|i| {
                (if i == 0 { amplitude } else { 0.0 }) + if i >= d { g * y[i - d] } else { 0.0 }
            })
            .collect();
        let mut r = l.clone();
        life.process(&mut l, &mut r);
        y[pos..pos + len].copy_from_slice(&l);
        pos += len;
    }
    let last_nonzero = y.iter().rposition(|&v| v != 0.0);
    let last_second_peak = y[n - rate..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    match last_nonzero {
        None => "silent throughout".into(),
        Some(i) if i < n - rate => format!("exactly 0 from {:.2} s", (i + 1) as f64 / rate as f64),
        Some(_) => format!(
            "never reaches 0 in 20 s: last-second peak {:+.1} dBFS",
            db(last_second_peak as f64)
        ),
    }
}

fn main() {
    let sweep = Sweep::new(10.0, 22_000.0, 4.0, RATE as f64);
    let mut out = String::new();
    let mut summary = String::new();
    let mut section = |title: &str, lives: Vec<(Make, f64)>| {
        let _ = writeln!(out, "\n== {title}");
        let (mut worst_quiet, mut worst_loud) = (f64::MIN, f64::MIN);
        for (make, ir) in lives {
            let line = measure(make.as_ref(), ir, &sweep);
            println!("{}\n{}", line.name, line.text);
            let _ = write!(out, "{}\n{}", line.name, line.text);
            worst_quiet = worst_quiet.max(line.peak_quiet_db);
            worst_loud = worst_loud.max(line.peak_loud_db);
        }
        let _ = writeln!(
            summary,
            "{title:<34} peak |H| over its grid: {worst_quiet:+6.1} dB at −30 dBFS, {worst_loud:+6.1} dB at any level"
        );
    };


    let boxed = |f: Make, ir: f64| (f, ir);

    section("Clean", vec![boxed(Box::new(|| Box::new(Clean)), 0.1)]);

    let mut v = Vec::new();
    for bits in [2u32, 4, 8, 12] {
        for factor in [1u32, 4, 16] {
            v.push(boxed(
                Box::new(move || Box::new(CaticomCrush::new(bits, factor))),
                0.1,
            ));
        }
    }
    section("Crush (Caticom)", v);

    let mut v = Vec::new();
    for drive in [0.0f32, 12.0, 24.0, 36.0, 48.0] {
        v.push(boxed(
            Box::new(move || Box::new(CatapultCrush::new(drive, RATE))),
            0.1,
        ));
    }
    section("Crush (Cat-a-pult)", v);

    let mut v = Vec::new();
    for row in [Row::AA, Row::EH, Row::EE, Row::OH, Row::OO] {
        v.push(boxed(
            Box::new(move || Box::new(Vowel::new(row, 130.81, RATE))),
            0.2,
        ));
    }
    section("Vowel (Nyan tract, C3 table)", v);

    let mut v = Vec::new();
    for material in Material::ALL {
        for decay in [0.3, 1.2, 4.0] {
            let ir = decay * 3.0 + 0.5;
            v.push(boxed(
                Box::new(move || Box::new(Whisker::new(material, 220.0, decay, RATE))),
                ir.min(14.0),
            ));
        }
    }
    section("Whisker (modal, A3)", v);

    let mut v = Vec::new();
    for (hz, q) in [
        (700.0f32, 0.7f32),
        (1200.0, 0.7),
        (1200.0, 2.0),
        (2500.0, 1.0),
    ] {
        v.push(boxed(
            Box::new(move || Box::new(ThinBand::new(hz, q, RATE))),
            0.1,
        ));
    }
    for (lo, hi) in [(300.0f64, 3400.0f32), (500.0, 2500.0)] {
        v.push(boxed(
            Box::new(move || Box::new(ThinPhone::new(lo, hi, RATE))),
            0.1,
        ));
    }
    section("Thin", v);

    let mut v = Vec::new();
    for drive in [0.0f32, 6.0, 12.0, 24.0, 36.0] {
        v.push(boxed(Box::new(move || Box::new(Saturate::new(drive))), 0.1));
    }
    section("Saturate (tanh ADAA)", v);

    let mut v = Vec::new();
    for cutoff in [400.0f32, 1500.0, 6000.0] {
        for k in [0.0f32, 2.0, 3.5] {
            v.push(boxed(
                Box::new(move || Box::new(Dark::new(cutoff, k, RATE))),
                0.3,
            ));
        }
    }
    section("Dark (ladder)", v);

    let mut v = Vec::new();
    for (rt60, damping) in [(0.5f32, 4000.0f32), (1.5, 4000.0), (3.0, 2500.0)] {
        v.push(boxed(
            Box::new(move || Box::new(Ghost::new(rt60, damping, RATE))),
            rt60 as f64 * 1.5 + 0.2,
        ));
    }
    section("Ghost (FDN)", v);

    section(
        "Wobble (BBD chorus)",
        vec![boxed(Box::new(|| Box::new(Wobble::new(RATE))), 0.1)],
    );

    // Exact whisker peaks (the sweep's window can't hold the longest decays whole).
    let _ = writeln!(out, "\n== Whisker: exact peak gain from the poles");
    for material in Material::ALL {
        for decay in [0.3, 1.2, 4.0, 8.0] {
            let w = Whisker::new(material, 220.0, decay, RATE);
            let (hz, pdb) = w.exact_peak_db(RATE as f64);
            let line = format!("{material:?} A3, decay {decay} s: {pdb:+.1} dB at {hz:.1} Hz");
            println!("{line}");
            let _ = writeln!(out, "{line}");
        }
    }

    // Quantisers in a loop.
    let _ = writeln!(out, "\n== Quantisers in a feedback loop (D = 250 ms)");
    let tails: Vec<(String, Make)> = vec![
        (
            "Caticom 4 bits".into(),
            Box::new(|| Box::new(CaticomCrush::new(4, 1))),
        ),
        (
            "Caticom 8 bits".into(),
            Box::new(|| Box::new(CaticomCrush::new(8, 1))),
        ),
        (
            "Caticom 8 bits, hold 4".into(),
            Box::new(|| Box::new(CaticomCrush::new(8, 4))),
        ),
        (
            "Cat-a-pult drive 24".into(),
            Box::new(|| Box::new(CatapultCrush::new(24.0, RATE))),
        ),
        (
            "Cat-a-pult drive 48".into(),
            Box::new(|| Box::new(CatapultCrush::new(48.0, RATE))),
        ),
    ];
    for (name, make) in &tails {
        for g in [0.5f32, 0.9] {
            for amplitude in [0.01f32, 0.5] {
                let line = format!(
                    "{name}, g {g}, impulse {amplitude}: {}",
                    loop_tail(make.as_ref(), g, amplitude)
                );
                println!("{line}");
                let _ = writeln!(out, "{line}");
            }
        }
    }

    let _ = writeln!(out, "\n== Summary\n{summary}");
    println!("\n{summary}");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/nine-lives");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("life-sheets.txt"), out).unwrap();
}
