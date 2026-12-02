//! Each life on its own: the static trims match pink noise, nothing is non-finite,
//! every life dies away in silence, and none adds DC above −80 dBFS.

use nxs_analysis::echoes::window_loudness;
use nxs_analysis::synth::pink;
use nxs_nine_lives::lives::{self, Kind, Lives, VOWELS};

const RATE: f32 = 48_000.0;

fn run(kind: Kind, vowel: usize, x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let mut lives = Lives::new(RATE, vowel, 110.0);
    let (mut l, mut r) = (Vec::with_capacity(x.len()), Vec::with_capacity(x.len()));
    for block in x.chunks(128) {
        for &v in block {
            let [a, b] = lives.tick(kind, [v, v]);
            l.push(a);
            r.push(b);
        }
        lives.end_block(kind);
    }
    (l, r)
}

fn loudness(l: &[f32], r: &[f32]) -> f64 {
    window_loudness(l, r, RATE as f64, 0, l.len(), 1)[0]
}

/// The trim that puts the life's output at its input's loudness on pink noise at
/// −20 dBFS RMS, measured after the first second.
fn measured_trim(kind: Kind, vowel: usize) -> f64 {
    let x = pink(17, 6 * RATE as usize, 0.1);
    let (l, r) = run(kind, vowel, &x);
    let s = RATE as usize;
    loudness(&x[s..], &x[s..]) - loudness(&l[s..], &r[s..])
}

#[test]
fn static_trims_match_pink_noise_within_1_db() {
    let mut report = String::new();
    let mut bad = Vec::new();
    for kind in Kind::ALL {
        let vowels = if kind == Kind::Vowel {
            0..VOWELS.len()
        } else {
            0..1
        };
        for v in vowels {
            let measured = measured_trim(kind, v);
            let table = lives::static_trim_db(kind, v) as f64;
            report += &format!("{kind:?} {v}: measured {measured:+.1} dB, table {table:+.1}\n");
            if (measured - table).abs() > 1.0 {
                bad.push(format!("{kind:?} {v}"));
            }
        }
    }
    println!("{report}");
    assert!(bad.is_empty(), "off by more than 1 dB: {bad:?}\n{report}");
}

#[test]
fn every_life_is_finite_and_quiet_after_silence() {
    let n = 4 * RATE as usize;
    let mut x = pink(3, n, 0.3);
    // Two seconds of silence at the end.
    x[2 * RATE as usize..].fill(0.0);
    for kind in Kind::ALL {
        let (l, r) = run(kind, 0, &x);
        assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{kind:?}");
        // Everything has died away 1.9 s into the silence (Ghost's RT60 is 1.5 s).
        let tail = &l[(3.9 * RATE) as usize..];
        let peak = tail.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 1e-2, "{kind:?}: tail peak {peak}");
    }
}

#[test]
fn no_life_adds_dc() {
    // A zero-mean input (two sines, 8 s): any mean in the output is the life's own.
    let n = 8 * RATE as usize;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / RATE;
            0.4 * (core::f32::consts::TAU * 220.0 * t).sin()
                + 0.2 * (core::f32::consts::TAU * 1310.0 * t).sin()
        })
        .collect();
    for kind in Kind::ALL {
        let (l, r) = run(kind, 0, &x);
        let mean = l.iter().chain(&r).map(|&v| v as f64).sum::<f64>() / (2 * n) as f64;
        let db = 20.0 * mean.abs().max(1e-12).log10();
        println!("{kind:?}: DC {db:.0} dBFS");
        assert!(db < -80.0, "{kind:?}: DC {db:.0} dBFS");
    }
}

#[test]
fn saturate_aliases_less_than_cat_a_pult_allows() {
    // Full drive (fixed at 24 dB), a −12 dBFS sine; the loudest folded-back partial
    // against the loudest harmonic: ≤ −55 dB at 2.5 and 5 kHz, ≤ −50 dB at 10 kHz.
    use nxs_analysis::aliasing::aliasing;
    let mut worst = Vec::new();
    for (f0, limit) in [(2500.0, -55.0), (5000.0, -55.0), (10_000.0, -50.0)] {
        let x: Vec<f32> = (0..RATE as usize)
            .map(|i| 0.251 * (core::f32::consts::TAU * f0 * i as f32 / RATE).sin())
            .collect();
        let (l, _) = run(Kind::Saturate, 0, &x);
        let a = aliasing(&l[(RATE / 2.0) as usize..], RATE as f64, f0 as f64);
        println!(
            "Saturate at {f0} Hz: worst folded partial {:.1} dB",
            a.folded_worst_db
        );
        worst.push((f0, a.folded_worst_db, limit));
    }
    for (f0, db, limit) in worst {
        assert!(db <= limit, "{f0} Hz: {db:.1} dB");
    }
}

#[test]
fn thin_is_the_band_it_says() {
    // −3 dB corners within ±5 % of 500 and 2500 Hz; at least 12 dB down an octave
    // beyond each. Steady sines, RMS gain after a settling second.
    let gain = |f: f32| {
        let x: Vec<f32> = (0..(2.0 * RATE) as usize)
            .map(|i| (core::f32::consts::TAU * f * i as f32 / RATE).sin())
            .collect();
        let (l, _) = run(Kind::Thin, 0, &x);
        let rms = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        20.0 * (rms(&l[RATE as usize..]) / rms(&x[RATE as usize..])).log10()
    };
    // The corner: where the gain crosses −3 dB, by bisection on a log scale.
    let corner = |low: f32, high: f32, rising: bool| {
        let (mut a, mut b) = (low, high);
        for _ in 0..24 {
            let m = (a * b).sqrt();
            if (gain(m) > -3.0) == rising {
                b = m
            } else {
                a = m
            }
        }
        (a * b).sqrt()
    };
    let low = corner(250.0, 1000.0, true);
    let high = corner(1250.0, 5000.0, false);
    let (below, above) = (gain(low / 2.0), gain(high * 2.0));
    println!(
        "Thin: corners {low:.0} and {high:.0} Hz; an octave beyond, {below:.1} and {above:.1} dB"
    );
    assert!((low / 500.0 - 1.0).abs() <= 0.05 && (high / 2500.0 - 1.0).abs() <= 0.05);
    assert!(below <= -12.0 && above <= -12.0);
}
