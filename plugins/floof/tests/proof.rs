//! Floof's proof (design §14): each claim, its threshold, its number.

#[macro_use]
mod common;
use common::*;
use nxs::Plugin;
use nxs_floof::{Floof, params};

/// N: with every effect at zero and Mix 100 %, the output is the input delayed by
/// 2560 samples: residual ≤ −100 dB re input RMS and peak ≤ −90 dBFS, whole corpus.
#[test]
fn n_null() {
    let mut report = Report::new("n_null");
    let p = null_params();
    let mut worst: (f64, f64) = (f64::MIN, f64::MIN);
    let mut cases: Vec<(&str, Vec<f32>, Vec<f32>)> = mono_corpus()
        .into_iter()
        .map(|(n, x)| (n, x.clone(), x))
        .collect();
    cases.extend(stereo_corpus());
    for (name, l, r) in &cases {
        let (yl, yr) = render(&p, l, r, 512);
        for (x, y) in [(l, &yl), (r, &yr)] {
            let res = residual(x, y, LATENCY, 0);
            let peak = res.iter().fold(0.0f64, |m, &v| m.max(v.abs() as f64));
            if rms(x) == 0.0 {
                say!(
                    report,
                    "N {name:20} silent in, peak out {:8.1} dBFS",
                    db(peak)
                );
                worst.1 = worst.1.max(db(peak));
                continue;
            }
            let rel = db(rms(&res)) - db(rms(x));
            say!(
                report,
                "N {name:20} residual {rel:8.1} dB re input, peak {:8.1} dBFS",
                db(peak)
            );
            worst = (worst.0.max(rel), worst.1.max(db(peak)));
        }
    }
    say!(
        report,
        "N worst: {:.1} dB re input, peak {:.1} dBFS",
        worst.0,
        worst.1
    );
    assert!(worst.0 <= -100.0 && worst.1 <= -90.0, "{worst:?}");
}

/// B: bypassed, the output is the input delayed by the latency, bit for bit, once
/// the crossfade has ended.
#[test]
fn b_bypass_is_the_delayed_input() {
    let mut p = null_params();
    p[params::SMEAR as usize] = 10.0;
    p[params::SHATTER as usize] = 1.0;
    p[params::BYPASS as usize] = 1.0;
    let x = pad(2.0, 0.5);
    let (yl, _) = render(&p, &x, &x, 333);
    for i in LATENCY..x.len() {
        assert_eq!(yl[i], x[i - LATENCY], "sample {i}");
    }
}

/// B: switching Bypass on and off, with the effect clearly audible (Smear 10 s,
/// Shatter 100 %), is click-free: the click analyser reads ≤ 3 dB over the steady
/// stretches, on the sustained pad and on noise.
#[test]
fn b_bypass_switches_without_clicks() {
    use nxs_analysis::clicks::clicks;
    let mut report = Report::new("b_bypass_clicks");
    let mut p = null_params();
    p[params::SMEAR as usize] = 10.0;
    p[params::SHATTER as usize] = 1.0;
    let mut worst = f64::MIN;
    for (name, x) in [("pad", pad(8.0, 0.5)), ("noise", noise(8.0, 0.3, 4))] {
        let (y, _) = render_with(&p, &x, &x, 512, |at, q| {
            q[params::BYPASS as usize] = (at >= samples(4.0) && at < samples(6.0)) as u8 as f32;
        });
        // The switches sound at once (the dry path and the wet share the latency;
        // the crossfade happens at the output), so the windows are at 4 and 6 s.
        let c = clicks(
            &y,
            RATE as f64,
            &[(3.95, 4.1), (5.95, 6.1)],
            &[(2.5, 3.8), (4.3, 5.8), (6.3, 7.8)],
        );
        say!(
            report,
            "B {name:5} bypass switches: click excess {:.2} dB (≤ 3)",
            c.excess_db
        );
        worst = worst.max(c.excess_db);
    }
    assert!(worst <= 3.0, "B clicks: {worst}");
}

/// D: reset() returns to a fresh instance, and any block sizes give the same output.
#[test]
fn d_determinism() {
    let mut p = null_params();
    p[params::SMEAR as usize] = 4.0;
    p[params::BLUR as usize] = 0.3;
    p[params::SHATTER as usize] = 0.6;
    let x = add(&melody(0.4), &noise(2.0, 0.02, 9)[..samples(2.0)]);
    let (a, _) = render(&p, &x, &x, 4096);
    // Random block sizes from 1 to 4096.
    let mut seed = 12345u32;
    let mut sizes = Vec::new();
    let mut total = 0;
    while total < x.len() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = 1 + (seed >> 8) as usize % 4096;
        let n = if seed & 3 == 0 { 1 + n % 7 } else { n };
        sizes.push(n);
        total += n;
    }
    let host_p = p.clone();
    let mut plugin = Floof::new(RATE, &nxs::Host::from_values(&host_p, transport()));
    let mut b = vec![0.0; x.len()];
    let mut scratch = vec![0.0; x.len()];
    let run = |plugin: &mut Floof, out: &mut [f32], scratch: &mut [f32]| {
        let host = nxs::Host::from_values(&host_p, transport());
        let mut at = 0;
        for &n in &sizes {
            let n = n.min(x.len() - at);
            if n == 0 {
                break;
            }
            plugin.process(
                &host,
                nxs::Audio {
                    in_left: &x[at..at + n],
                    in_right: &x[at..at + n],
                    out_left: &mut out[at..at + n],
                    out_right: &mut scratch[at..at + n],
                },
            );
            at += n;
        }
    };
    run(&mut plugin, &mut b, &mut scratch);
    assert!(a == b, "block sizes change the output");
    // Reset after playing, then play again: the same as fresh.
    plugin.reset();
    let mut c = vec![0.0; x.len()];
    run(&mut plugin, &mut c, &mut scratch);
    assert!(a == c, "reset() differs from a fresh instance");
}
