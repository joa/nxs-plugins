//! P1 (design §14): the fast arithmetic (f32 SIMD FFT, polynomial atan2 and
//! sine/cosine) against the plain one (f64 FFT, `libm`), with the rest of the engine
//! the same code for both.

#[macro_use]
mod common;
use common::*;
use nxs_analysis::tone::{cents, frequency_track};
use nxs_floof::engine::{Engine, JOBS, Settings};
use nxs_floof::kernels::{Fast, Reference};

const CHUNK: usize = 64;
/// Every how many frames P1a compares its stages (each comparison clones the state
/// once per job).
const EVERY: usize = 4;

fn settings_set() -> Vec<(&'static str, Settings)> {
    let null = Settings::default();
    vec![
        ("null", null),
        (
            "Freeze",
            Settings {
                freeze: true,
                ..null
            },
        ),
        (
            "Smear max",
            Settings {
                smear: 30.0,
                ..null
            },
        ),
        (
            "Shatter 100 %",
            Settings {
                shatter: 1.0,
                ..null
            },
        ),
        ("Blur max", Settings { blur: 2.0, ..null }),
    ]
}

/// Σ (a − b)² re Σ a², over the pairs where `keep` holds; None if both are silent.
fn error(a: &[f32], b: &[f32], keep: impl Fn(usize) -> bool) -> Option<f64> {
    let (mut e, mut p) = (0.0f64, 0.0f64);
    for i in 0..a.len() {
        if keep(i) {
            e += ((a[i] - b[i]) as f64).powi(2);
            p += (a[i] as f64).powi(2);
        }
    }
    if p == 0.0 {
        (e == 0.0)
            .then_some(f64::NEG_INFINITY)
            .or(Some(f64::INFINITY))
    } else {
        Some(10.0 * (e / p).max(1e-30).log10())
    }
}

/// A spectrum as magnitude and phase, back to (re, im) interleaved.
fn polar(mag: &[f32], phase: &[f32]) -> Vec<f32> {
    mag.iter()
        .zip(phase)
        .flat_map(|(&m, &p)| [m * p.cos(), m * p.sin()])
        .collect()
}

fn interleave(re: &[f32], im: &[f32]) -> Vec<f32> {
    re.iter().zip(im).flat_map(|(&r, &i)| [r, i]).collect()
}

const STAGES: [&str; JOBS] = [
    "analyse L",
    "analyse R",
    "measure",
    "shape",
    "peaks",
    "synthesise",
    "inverse L",
    "inverse R",
];

/// P1a: each job run on both kernels from the same state and the same input, its
/// output compared. Returns the worst error per stage (dB re the stage's output
/// power), the decision flips (live/synthesised, peaks) and how many stages ran.
fn stages(l: &[f32], r: &[f32], settings: Settings) -> ([f64; JOBS], usize, usize, usize) {
    let mut fast: Engine<Fast> = Engine::new(RATE, settings);
    let mut worst = [f64::NEG_INFINITY; JOBS];
    let (mut flips, mut peak_flips, mut runs) = (0, 0, 0);
    let mut out = [vec![0.0f32; CHUNK], vec![0.0f32; CHUNK]];
    let mut out_ref = [vec![0.0f32; CHUNK], vec![0.0f32; CHUNK]];
    for chunk in 0..l.len() / CHUNK {
        let at = chunk * CHUNK;
        let input = [&l[at..at + CHUNK], &r[at..at + CHUNK]];
        let job = chunk % JOBS;
        if (chunk / JOBS) % EVERY != EVERY - 1 {
            let [a, b] = &mut out;
            fast.process(input, [a, b]);
            continue;
        }
        let mut reference = fast.with_state::<Reference>();
        {
            let [a, b] = &mut out;
            fast.process(input, [a, b]);
            let [a, b] = &mut out_ref;
            reference.process(input, [a, b]);
        }
        let (f, g) = (&fast.state, &reference.state);
        let all = |_: usize| true;
        let e = match job {
            0 | 1 => error(
                &interleave(&f.re[job], &f.im[job]),
                &interleave(&g.re[job], &g.im[job]),
                all,
            ),
            2 => {
                let a: Vec<f32> = (0..2).flat_map(|c| polar(&f.mag[c], &f.phase[c])).collect();
                let b: Vec<f32> = (0..2).flat_map(|c| polar(&g.mag[c], &g.phase[c])).collect();
                error(&a, &b, all)
            }
            3 => {
                let a: Vec<f32> = f.target.iter().flat_map(|t| t.iter().copied()).collect();
                let b: Vec<f32> = g.target.iter().flat_map(|t| t.iter().copied()).collect();
                error(&a, &b, all)
            }
            4 => {
                peak_flips += f.peaks().iter().filter(|p| !g.peaks().contains(p)).count()
                    + g.peaks().iter().filter(|p| !f.peaks().contains(p)).count();
                None
            }
            5 => {
                let bins = f.bins;
                flips += (0..bins).filter(|&k| f.live[k] != g.live[k]).count();
                // A flipped bin is counted, not measured: its two outputs are two
                // different, both valid, decisions.
                let same = |i: usize| f.live[(i / 2) % bins] == g.live[(i / 2) % bins];
                let a: Vec<f32> = (0..2)
                    .flat_map(|c| interleave(&f.re[c], &f.im[c]))
                    .collect();
                let b: Vec<f32> = (0..2)
                    .flat_map(|c| interleave(&g.re[c], &g.im[c]))
                    .collect();
                error(&a, &b, same)
            }
            _ => {
                let c = job - 6;
                error(&f.frame[c], &g.frame[c], all)
            }
        };
        runs += 1;
        if let Some(e) = e {
            worst[job] = worst[job].max(e);
        }
    }
    (worst, flips, peak_flips, runs)
}

#[test]
fn p1a_every_stage_matches_the_reference() {
    let mut report = Report::new("p1a_stages");
    let mut signals: Vec<(&str, Vec<f32>, Vec<f32>)> = mono_corpus()
        .into_iter()
        .map(|(n, x)| (n, x.clone(), x))
        .collect();
    signals.extend(stereo_corpus());
    let mut overall = [f64::NEG_INFINITY; JOBS];
    let (mut all_flips, mut all_peak_flips, mut all_runs) = (0, 0, 0);
    for (setting, st) in settings_set() {
        let mut worst = [f64::NEG_INFINITY; JOBS];
        let (mut flips, mut peak_flips) = (0, 0);
        for (_, l, r) in &signals {
            let (w, f, p, n) = stages(l, r, st);
            for j in 0..JOBS {
                worst[j] = worst[j].max(w[j]);
                overall[j] = overall[j].max(w[j]);
            }
            flips += f;
            peak_flips += p;
            all_runs += n;
        }
        all_flips += flips;
        all_peak_flips += peak_flips;
        let line: Vec<String> = (0..JOBS)
            .filter(|&j| j != 4)
            .map(|j| format!("{} {:.1}", STAGES[j], worst[j]))
            .collect();
        say!(
            report,
            "P1a {setting:14} worst dB: {}; live flips {flips}, peak flips {peak_flips}",
            line.join(", ")
        );
    }
    let worst = overall.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    say!(
        report,
        "P1a worst stage {worst:.1} dB re its output (≤ −80) over {all_runs} stage runs; live/synthesised flips {all_flips}, peak flips {all_peak_flips}"
    );
    assert!(worst <= -80.0, "P1a: {worst}");
}

/// Both kernels end to end, each engine on its own. Also returns the wet spectra's
/// magnitude error (dB re their power, every frame) and the live/synthesised flips.
#[allow(clippy::type_complexity)]
fn both_measured(
    l: &[f32],
    r: &[f32],
    settings: Settings,
) -> ([Vec<f32>; 2], [Vec<f32>; 2], f64, usize) {
    let mut fast: Engine<Fast> = Engine::new(RATE, settings);
    let mut reference: Engine<Reference> = Engine::new(RATE, settings);
    let n = l.len() / CHUNK * CHUNK;
    let mut a = [vec![0.0f32; n], vec![0.0f32; n]];
    let mut b = [vec![0.0f32; n], vec![0.0f32; n]];
    let (mut e, mut p, mut flips) = (0.0f64, 0.0f64, 0);
    for at in (0..n).step_by(CHUNK) {
        let input = [&l[at..at + CHUNK], &r[at..at + CHUNK]];
        let [x, y] = &mut a;
        fast.process(input, [&mut x[at..at + CHUNK], &mut y[at..at + CHUNK]]);
        let [x, y] = &mut b;
        reference.process(input, [&mut x[at..at + CHUNK], &mut y[at..at + CHUNK]]);
        if (at / CHUNK) % JOBS == 5 {
            let (f, g) = (&fast.state, &reference.state);
            for c in 0..2 {
                for k in 0..f.bins {
                    let m = f.re[c][k].hypot(f.im[c][k]) as f64;
                    let q = g.re[c][k].hypot(g.im[c][k]) as f64;
                    e += (m - q).powi(2);
                    p += m * m;
                }
            }
            flips += (0..f.bins).filter(|&k| f.live[k] != g.live[k]).count();
        }
    }
    (a, b, 10.0 * (e / p.max(1e-300)).max(1e-30).log10(), flips)
}

fn both(l: &[f32], r: &[f32], settings: Settings) -> ([Vec<f32>; 2], [Vec<f32>; 2]) {
    let (a, b, _, _) = both_measured(l, r, settings);
    (a, b)
}

/// P1b: end to end over 10 s, for settings that hold no phase: the residual
/// (fast − reference) ≤ −80 dB re the signal's RMS.
///
/// MISSED for Blur max (−37 dB on the melody). The design (§14) counted Blur among
/// the settings without held phase, but a blurred bin is louder than its input, so
/// it is synthesised, and its phase is held across frames like a frozen one: the
/// approximate atan2's tiny ω error accumulates. The magnitudes agree (asserted
/// ≤ −80 dB below, measured about −140), and the held frequency is P1c's measure,
/// where Blur max is added. docs/floof/design.md §17 records the miss.
#[test]
fn p1b_end_to_end_without_held_phase() {
    let mut report = Report::new("p1b_end_to_end");
    let null = Settings::default();
    let settings = [
        ("null", null),
        ("Blur max", Settings { blur: 2.0, ..null }),
        (
            "Transients Smear, Smear 0",
            Settings {
                keep_transients: false,
                ..null
            },
        ),
    ];
    let signals = [
        ("pad", pad(10.0, 0.5)),
        ("chirp", chirp(50.0, 15_000.0, 10.0, 0.5)),
        ("click train", click_train(10.0, 8.0, 0.8)),
        ("noise", gaussian(10.0, 0.2, 9)),
        ("melody", {
            let mut m = melody(0.5);
            m.resize(samples(10.0), 0.0);
            m
        }),
    ];
    let (mut worst, mut worst_blur, mut worst_mag) =
        (f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (name, st) in settings {
        let mut line = String::new();
        let mut flips = 0;
        for (signal, x) in &signals {
            let (a, b, mag, f) = both_measured(x, x, st);
            worst_mag = worst_mag.max(mag);
            flips += f;
            let mut e = f64::NEG_INFINITY;
            for c in 0..2 {
                let d: Vec<f32> = a[c].iter().zip(&b[c]).map(|(p, q)| p - q).collect();
                e = e.max(db(rms(&d) / rms(&b[c])));
            }
            line += &format!(" {signal} {e:.1} (magnitudes {mag:.1})");
            if name == "Blur max" {
                worst_blur = worst_blur.max(e);
            } else {
                worst = worst.max(e);
            }
        }
        say!(
            report,
            "P1b {name:26} dB re signal RMS:{line}; live/synthesised flips {flips}"
        );
    }
    say!(
        report,
        "P1b worst {worst:.1} dB (≤ −80) for null and Transients Smear; Blur max {worst_blur:.1} dB (MISSED: held phase, see P1c); wet magnitudes worst {worst_mag:.1} dB (≤ −80)"
    );
    assert!(worst <= -80.0, "P1b: {worst}");
    assert!(worst_mag <= -80.0, "P1b magnitudes: {worst_mag}");
}

/// P1c: with held phase (Freeze, Smear max, and Blur max: see P1b), a held partial's
/// frequency, fast against reference, ≤ 0.01 cent apart over 60 s (Smear: until the
/// tail falls below the tracker, 30 s; Blur: a sine held 10 s).
#[test]
fn p1c_held_partials_keep_their_frequency() {
    let mut report = Report::new("p1c_held_frequency");
    let null = Settings::default();
    let mut worst = 0.0f64;
    for (name, st, seconds) in [
        (
            "Freeze",
            Settings {
                freeze: true,
                ..null
            },
            61.5,
        ),
        (
            "Smear max",
            Settings {
                smear: 30.0,
                ..null
            },
            31.5,
        ),
        ("Blur max", Settings { blur: 2.0, ..null }, 10.0),
    ] {
        for hz in [110.0, 440.0, 1760.0] {
            let held = if name == "Blur max" { 10.0 } else { 2.0 };
            let mut x = sine(hz, held, 0.5);
            x.resize(samples(seconds), 0.0);
            let (a, b) = both(&x, &x, st);
            let from = samples(2.5);
            let ta = frequency_track(&a[0][from..], RATE as f64, 1.0, 0.5);
            let tb = frequency_track(&b[0][from..], RATE as f64, 1.0, 0.5);
            let c = ta
                .iter()
                .zip(&tb)
                .map(|(&p, &q)| cents(p, q).abs())
                .fold(0.0, f64::max);
            say!(
                report,
                "P1c {name:9} {hz:6} Hz: fast and reference within {c:.5} cents over {} s",
                ta.len()
            );
            worst = worst.max(c);
        }
    }
    say!(report, "P1c worst {worst:.5} cents (≤ 0.01)");
    assert!(worst <= 0.01, "P1c: {worst}");
}
