//! Marjaryasana's proofs that run natively (docs/marjaryasana.md, "Proof"):
//!
//! 1. Null: the output minus the input shifted by N samples is exactly 0.0, for every
//!    block size from 1 to 4096, at 44.1, 48 and 96 kHz.
//! 2. Lag: the cross-correlation peak sits at the set delay (the analyser, `nxs_analysis::lag`,
//!    is validated on known shifts in its own tests first).
//! 3. Changes: a change of delay crossfades without a click; a hard jump, measured the
//!    same way, shows the analyser would see one.
//!
//! The nulls against the real plugins run on the packed files, in test.mjs.

use nxs::{Audio, Host, Plugin, Transport};
use nxs_analysis::clicks::clicks;
use nxs_analysis::lag::lag;
use nxs_dsp::Noise;
use nxs_marjaryasana::{MAX_SAMPLES, Marjaryasana, Match, params};
use std::path::PathBuf;

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24_000.0,
    position_quarters: None,
};

/// Measured values, kept in target/budgets/marjaryasana-<name>.txt for `make check`.
fn report(name: &str, lines: &[String]) {
    for l in lines {
        println!("{l}");
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/budgets");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        dir.join(format!("marjaryasana-{name}.txt")),
        lines.join("\n") + "\n",
    );
}

/// Params: Unit Time, Time `ms`; or Unit Samples, Samples `n`; or a Match.
#[derive(Clone, Copy, Debug)]
enum Setting {
    Ms(f32),
    Samples(f32),
    Match(Match),
}

fn values(setting: Setting) -> Vec<f32> {
    let mut v = vec![0.0; Marjaryasana::NUM_PARAMS as usize];
    match setting {
        Setting::Ms(ms) => v[params::TIME as usize] = ms,
        Setting::Samples(n) => {
            v[params::UNIT as usize] = 1.0;
            v[params::SAMPLES as usize] = n;
        }
        Setting::Match(m) => v[params::MATCH as usize] = m as u8 as f32,
    }
    v
}

fn noise(n: usize, seed: u32) -> Vec<f32> {
    let mut g = Noise::new(seed);
    (0..n).map(|_| 0.8 * g.white()).collect()
}

/// Renders through a fresh instance with the given block sizes in turn. `change`
/// may edit the params before each block (given its start sample).
fn render(
    rate: f32,
    v: &[f32],
    left: &[f32],
    right: &[f32],
    blocks: impl Iterator<Item = usize>,
    mut change: impl FnMut(usize, &mut Vec<f32>),
) -> (Vec<f32>, Vec<f32>) {
    let mut p = v.to_vec();
    let mut plugin = Marjaryasana::new(rate, &Host::from_values(&p, STOPPED));
    let (mut out_l, mut out_r) = (vec![f32::NAN; left.len()], vec![f32::NAN; left.len()]);
    let mut at = 0;
    for block in blocks {
        if at == left.len() {
            break;
        }
        let n = block.min(left.len() - at);
        change(at, &mut p);
        plugin.process(
            &Host::from_values(&p, STOPPED),
            Audio {
                in_left: &left[at..at + n],
                in_right: &right[at..at + n],
                out_left: &mut out_l[at..at + n],
                out_right: &mut out_r[at..at + n],
            },
        );
        at += n;
    }
    assert_eq!(at, left.len(), "blocks ran out");
    (out_l, out_r)
}

/// Every block size from 1 to 4096 once, in a shuffled order (fixed seed).
fn every_block_size() -> Vec<usize> {
    let mut sizes: Vec<usize> = (1..=4096).collect();
    let mut s: u32 = 12345;
    for i in (1..sizes.len()).rev() {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sizes.swap(i, (s >> 8) as usize % (i + 1));
    }
    sizes
}

/// The sample `n` should be, for a delay of `d`.
fn shifted(x: &[f32], n: usize, d: usize) -> f32 {
    if n >= d { x[n - d] } else { 0.0 }
}

#[test]
fn null_for_every_block_size_at_three_rates() {
    let sizes = every_block_size();
    let total: usize = sizes.iter().sum(); // 8 390 656 samples
    let (left, right) = (noise(total, 1), noise(total, 2));
    let mut lines = Vec::new();
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for setting in [
            Setting::Samples(0.0),
            Setting::Ms(54.0),
            Setting::Samples(2400.0),
            Setting::Match(Match::Floof),
            Setting::Match(Match::FinalCatPro),
            Setting::Match(Match::CatAPult),
        ] {
            let d = match setting {
                Setting::Ms(ms) => (ms as f64 * rate as f64 / 1000.0).round() as usize,
                Setting::Samples(n) => n as usize,
                Setting::Match(m) => m.latency(rate),
            };
            let v = values(setting);
            let (a, b) = render(rate, &v, &left, &right, sizes.iter().copied(), |_, _| {});
            let mut nonzero = 0usize;
            for n in 0..total {
                let (ea, eb) = (shifted(&left, n, d), shifted(&right, n, d));
                // Bit for bit (so even the sign of a zero), and the difference is 0.0.
                if a[n].to_bits() != ea.to_bits() || b[n].to_bits() != eb.to_bits() {
                    nonzero += 1;
                }
                assert_eq!(a[n] - ea, 0.0);
                assert_eq!(b[n] - eb, 0.0);
            }
            assert_eq!(nonzero, 0, "{rate} Hz, {setting:?}");
            lines.push(format!(
                "null: {rate} Hz, {setting:?} = {d} samples, blocks 1..=4096 ({total} samples): \
                 every output sample equals the input {d} samples back, bit for bit"
            ));
        }
    }
    report("null", &lines);
}

#[test]
fn the_cross_correlation_peak_sits_at_the_set_lag() {
    let rate = 48_000.0;
    let x = noise(96_000, 9);
    let mut lines = Vec::new();
    for (setting, d) in [
        (Setting::Ms(54.0), 2592),
        (Setting::Samples(46.0), 46),
        (Setting::Samples(12_345.0), 12_345),
        (Setting::Match(Match::Floof), 2560),
    ] {
        let (y, _) = render(
            rate,
            &values(setting),
            &x,
            &x,
            std::iter::repeat(128),
            |_, _| {},
        );
        let l = lag(&x, &y, 20_000);
        lines.push(format!(
            "lag: {setting:?}: peak at {} samples (refined {:.3}), coefficient {:.6}; set {d}",
            l.samples, l.refined, l.coefficient
        ));
        assert_eq!(l.samples, d as i64, "{setting:?}");
        assert!(
            (l.refined - d as f64).abs() < 0.05,
            "{setting:?}: {}",
            l.refined
        );
        // The output is the input itself, less the last d samples that haven't come
        // out yet: an exact copy correlates by √((len − d)/len). Budget: within 0.1 %.
        let ideal = ((x.len() - d) as f64 / x.len() as f64).sqrt();
        assert!(
            l.coefficient > 0.999 * ideal,
            "{setting:?}: {}",
            l.coefficient
        );
    }
    report("lag", &lines);
}

/// A chord over quiet hiss: tonal, with a steady high band to measure clicks against.
fn music(n: usize, rate: f32) -> Vec<f32> {
    let hiss = noise(n, 4);
    (0..n)
        .map(|i| {
            let t = i as f64 / rate as f64;
            let chord: f64 = [220.0, 277.18, 329.63]
                .iter()
                .map(|f| 0.2 * (2.0 * std::f64::consts::PI * f * t).sin())
                .sum();
            chord as f32 + 0.01 * hiss[i]
        })
        .collect()
}

#[test]
fn changing_the_delay_crossfades_without_a_click() {
    // Budget, set before measuring: a change's loudest 1 ms of high band (above 8 kHz)
    // stays within 3 dB of the steady sound; a hard jump between the same two read
    // points (one block, no fade) must stand out by 10 dB or more, so the measurement
    // would see a click if there were one.
    let rate = 48_000.0;
    let x = music(4 * 48_000, rate);
    let switches = [48_000, 96_000, 144_000];
    let delays = [480.0, 1700.0, 3.0]; // 10 ms → 35.4 ms → 3 samples
    let change = |at: usize, p: &mut Vec<f32>| {
        p[params::UNIT as usize] = 1.0;
        if let Some(k) = switches.iter().position(|&s| s == at) {
            p[params::SAMPLES as usize] = delays[k];
        }
    };
    let mut start = values(Setting::Samples(100.0));
    start[params::SAMPLES as usize] = 100.0;
    let (y, _) = render(rate, &start, &x, &x, std::iter::repeat(64), change);

    // The hard jump, for reference: the input read at the same delays without a fade.
    let mut d = 100usize;
    let hard: Vec<f32> = (0..x.len())
        .map(|n| {
            if let Some(k) = switches.iter().position(|&s| s == n) {
                d = delays[k] as usize;
            }
            shifted(&x, n, d)
        })
        .collect();

    let seconds = |s: usize| s as f64 / rate as f64;
    let windows: Vec<(f64, f64)> = switches
        .iter()
        .map(|&s| (seconds(s) - 0.002, seconds(s) + 0.03))
        .collect();
    let steady: Vec<(f64, f64)> = switches
        .iter()
        .map(|&s| (seconds(s) + 0.2, seconds(s) + 0.9))
        .collect();
    let faded = clicks(&y, rate as f64, &windows, &steady);
    let jumped = clicks(&hard, rate as f64, &windows, &steady);
    report(
        "clicks",
        &[format!(
            "clicks: crossfaded changes {:+.1} dB over the steady high band (budget ≤ 3), \
             hard jumps {:+.1} dB (must be ≥ 10 to show the measurement sees clicks)",
            faded.excess_db, jumped.excess_db
        )],
    );
    assert!(jumped.excess_db >= 10.0, "{}", jumped.excess_db);
    assert!(
        faded.excess_db <= 3.0,
        "{} at {}",
        faded.excess_db,
        faded.at
    );

    // And after each fade, exact again.
    let fade = (0.02 * rate) as usize;
    for (k, &s) in switches.iter().enumerate() {
        let end = switches.get(k + 1).copied().unwrap_or(x.len());
        // A change lands at the block that starts at `s`, and fades for `fade` samples.
        for (n, &out) in y.iter().enumerate().take(end).skip(s + fade) {
            assert_eq!(out, shifted(&x, n, delays[k] as usize), "{n}");
        }
    }
}

#[test]
fn reset_plays_like_a_fresh_instance() {
    let rate = 48_000.0;
    let x = noise(20_000, 5);
    let v = values(Setting::Samples(700.0));
    let mut a = Marjaryasana::new(rate, &Host::from_values(&v, STOPPED));
    let mut out = (vec![0.0; 4000], vec![0.0; 4000]);
    a.process(
        &Host::from_values(&v, STOPPED),
        Audio {
            in_left: &x[..4000],
            in_right: &x[..4000],
            out_left: &mut out.0,
            out_right: &mut out.1,
        },
    );
    a.reset();
    let (fresh, _) = render(rate, &v, &x, &x, std::iter::repeat(256), |_, _| {});
    let mut after = (vec![0.0; x.len()], vec![0.0; x.len()]);
    for at in (0..x.len()).step_by(256) {
        let n = 256.min(x.len() - at);
        a.process(
            &Host::from_values(&v, STOPPED),
            Audio {
                in_left: &x[at..at + n],
                in_right: &x[at..at + n],
                out_left: &mut after.0[at..at + n],
                out_right: &mut after.1[at..at + n],
            },
        );
    }
    assert_eq!(after.0, fresh);
}

#[test]
fn the_longest_delay_fits_at_192_khz_and_is_held_everywhere() {
    // 2 s at 192 kHz is the Samples maximum and plays as stored at every rate.
    for rate in [44_100.0, 192_000.0] {
        let x = noise(MAX_SAMPLES + 1000, 6);
        let (y, _) = render(
            rate,
            &values(Setting::Samples(MAX_SAMPLES as f32)),
            &x,
            &x,
            std::iter::repeat(4096),
            |_, _| {},
        );
        assert!(y[..MAX_SAMPLES].iter().all(|&v| v == 0.0));
        assert_eq!(&y[MAX_SAMPLES..], &x[..1000]);
    }
    // 2000 ms at 192 kHz is exactly the line.
    let v = values(Setting::Ms(2000.0));
    assert_eq!(
        nxs_marjaryasana::delay_samples(&Host::from_values(&v, STOPPED), 192_000.0),
        MAX_SAMPLES
    );
}
