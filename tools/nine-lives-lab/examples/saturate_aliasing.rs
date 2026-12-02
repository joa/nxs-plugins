//! Saturate's aliasing: tanh with ADAA at 1×, and inside the 2× halfband pair, at a
//! few drives. A −12 dBFS sine at 2.5, 5 and 10 kHz; the loudest folded partial
//! against the loudest harmonic (Cat-a-pult's thresholds: −55, −55, −50 dB).
use nxs_analysis::aliasing::aliasing;
use nxs_dsp::halfband::{Decimator, Interpolator};
use nxs_dsp::oversample::{Down, Up, halfband};
use nxs_dsp::saturate::TanhAdaa;
use nxs_dsp::shaper::{Adaa, Table};

const RATE: f32 = 48_000.0;

fn render(f0: f32, drive_db: f32, twice: bool) -> Vec<f32> {
    let g = nxs_dsp::db_to_gain(drive_db);
    let (mut up, mut down) = (Interpolator::new(), Decimator::new());
    let mut s = TanhAdaa::default();
    (0..RATE as usize)
        .map(|i| {
            let x = 0.251 * (core::f32::consts::TAU * f0 * i as f32 / RATE).sin();
            if twice {
                let (a, b) = up.process(x * g);
                down.process(s.tick(a), s.tick(b)) / g
            } else {
                s.tick(x * g) / g
            }
        })
        .collect()
}

/// 2× through the short 27-tap pair, designed for `attenuation` dB.
fn render_short(f0: f32, drive_db: f32, attenuation: f64) -> Vec<f32> {
    let g = nxs_dsp::db_to_gain(drive_db) as f64;
    let taps = halfband(27, attenuation);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    let mut s = TanhAdaa::default();
    (0..RATE as usize)
        .map(|i| {
            let x = 0.251 * (core::f64::consts::TAU * f0 as f64 * i as f64 / RATE as f64).sin();
            let (a, b) = up.process(x * g);
            let y = down.process(s.tick(a as f32) as f64, s.tick(b as f32) as f64);
            (y / g) as f32
        })
        .collect()
}

/// Gain of the short pair at `f` Hz, dB (a linear sine through up and down).
fn response(f: f64, attenuation: f64) -> f64 {
    let taps = halfband(27, attenuation);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    let mut peak: f64 = 0.0;
    for i in 0..9600 {
        let (a, b) = up.process((core::f64::consts::TAU * f * i as f64 / RATE as f64).sin());
        let y = down.process(a, b);
        if i > 4800 {
            peak = peak.max(y.abs());
        }
    }
    20.0 * peak.log10()
}

/// 2× through the short pair, tanh tabulated (no transcendentals per sample).
fn render_table(f0: f32, drive_db: f32) -> Vec<f32> {
    let g = nxs_dsp::db_to_gain(drive_db) as f64;
    let taps = halfband(27, 60.0);
    let table = Table::new(f64::tanh, 4.0, 1.0 / 64.0, 16.0, 1.0 / 8.0);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    let mut s = Adaa::default();
    (0..RATE as usize)
        .map(|i| {
            let x = 0.251 * (core::f32::consts::TAU * f0 * i as f32 / RATE).sin();
            let (a, b) = up.process(x as f64 * g);
            ((down.process(s.tick(&table, a), s.tick(&table, b))) / g) as f32
        })
        .collect()
}

/// 2× through the short pair with plain tanh (no ADAA).
fn render_plain(f0: f32, drive_db: f32, attenuation: f64) -> Vec<f32> {
    let g = nxs_dsp::db_to_gain(drive_db) as f64;
    let taps = halfband(27, attenuation);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    (0..RATE as usize)
        .map(|i| {
            let x = 0.251 * (core::f32::consts::TAU * f0 * i as f32 / RATE).sin();
            let (a, b) = up.process(x as f64 * g);
            let t = |v: f64| (v as f32).tanh() as f64;
            ((down.process(t(a), t(b))) / g) as f32
        })
        .collect()
}

/// 2× through the short pair with a cheap curve: the cubic soft clip with ADAA
/// (`Saturator`, ±2/3, scaled to ±1), or x/√(1 + x²).
fn render_cheap(f0: f32, drive_db: f32, cubic: bool) -> Vec<f32> {
    let g = nxs_dsp::db_to_gain(drive_db) as f64;
    let taps = halfband(27, 60.0);
    let (mut up, mut down) = (Up::new(&taps), Down::new(&taps));
    let mut sat = nxs_dsp::Saturator::default();
    (0..RATE as usize)
        .map(|i| {
            let x = 0.251 * (core::f32::consts::TAU * f0 * i as f32 / RATE).sin();
            let (a, b) = up.process(x as f64 * g);
            let mut f = |v: f64| {
                let v = v as f32;
                (if cubic {
                    sat.tick(v / 1.5) * 1.5
                } else {
                    v / (1.0 + v * v).sqrt()
                }) as f64
            };
            let (fa, fb) = (f(a), f(b));
            ((down.process(fa, fb)) / g) as f32
        })
        .collect()
}

fn main() {
    for cubic in [true, false] {
        for drive in [24.0, 18.0, 15.0, 12.0] {
            let figures: Vec<String> = [2500.0, 5000.0, 10_000.0]
                .iter()
                .map(|&f0| {
                    format!(
                        "{:6.1}",
                        aliasing(
                            &render_cheap(f0, drive, cubic)[24_000..],
                            RATE as f64,
                            f0 as f64
                        )
                        .folded_worst_db
                    )
                })
                .collect();
            println!(
                "{} 2× drive {drive} dB: {}",
                if cubic { "cubic ADAA" } else { "x/sqrt(1+x²)" },
                figures.join(" ")
            );
        }
    }
    for (drive, attenuation) in [(24.0, 60.0), (24.0, 80.0), (18.0, 60.0), (12.0, 60.0)] {
        let figures: Vec<String> = [2500.0, 5000.0, 10_000.0]
            .iter()
            .map(|&f0| {
                format!(
                    "{:6.1}",
                    aliasing(
                        &render_plain(f0, drive, attenuation)[24_000..],
                        RATE as f64,
                        f0 as f64
                    )
                    .folded_worst_db
                )
            })
            .collect();
        println!(
            "plain tanh 2× drive {drive} dB ({attenuation} dB pair): {}",
            figures.join(" ")
        );
    }
    let figures: Vec<String> = [2500.0, 5000.0, 10_000.0]
        .iter()
        .map(|&f0| {
            format!(
                "{:6.1}",
                aliasing(&render_table(f0, 24.0)[24_000..], RATE as f64, f0 as f64).folded_worst_db
            )
        })
        .collect();
    println!("table 2× (60 dB pair): {}", figures.join(" "));
    for attenuation in [60.0, 70.0, 80.0] {
        let figures: Vec<String> = [2500.0, 5000.0, 10_000.0]
            .iter()
            .map(|&f0| {
                let y = render_short(f0, 24.0, attenuation);
                let a = aliasing(&y[24_000..], RATE as f64, f0 as f64);
                format!("{:6.1}", a.folded_worst_db)
            })
            .collect();
        let pass: Vec<String> = [10_000.0, 15_000.0, 17_000.0, 19_000.0, 20_000.0]
            .iter()
            .map(|&f| format!("{:.1}", response(f, attenuation)))
            .collect();
        println!(
            "short 2× ({attenuation} dB): {}   response at 10/15/17/19/20 kHz: {}",
            figures.join(" "),
            pass.join(" ")
        );
    }
    for twice in [false, true] {
        for drive in [24.0, 18.0, 12.0, 6.0] {
            let figures: Vec<String> = [2500.0, 5000.0, 10_000.0]
                .iter()
                .map(|&f0| {
                    let y = render(f0, drive, twice);
                    let a = aliasing(&y[24_000..], RATE as f64, f0 as f64);
                    format!("{:6.1}", a.folded_worst_db)
                })
                .collect();
            println!(
                "{} drive {drive:4} dB: {}",
                if twice { "2×" } else { "1×" },
                figures.join(" ")
            );
        }
    }
}
