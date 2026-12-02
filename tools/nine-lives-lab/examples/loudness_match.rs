//! Prototype of the per-echo loudness match (`docs/nine-lives.md`, Q7): each tap's
//! life is trimmed so its output is as loud as its input, adaptively, because static
//! trims miss by up to 13 dB from one signal to the next.
//!
//! The match, per tap, every CHUNK samples:
//!
//! ```text
//!   in, out  K-weighted power of the life's input and output (mono sums), averaged
//!            over TAU seconds, tails and gaps included
//!   target   10·log10(in / out), held inside start ± RANGE dB
//!   trim     starts at the life's static (pink) trim; moves toward the target at
//!            DOWN dB/s when it has to turn down and UP dB/s when it may turn up,
//!            and only while the input is above FLOOR
//! ```
//!
//! Fast down, slow up: a life that suddenly rings (a sine landing on a whisker mode)
//! is pulled down within tens of milliseconds, while gaps and decays never make it
//! climb quickly.
//!
//! Scored like the architecture renders: per-echo loudness of each tap against the
//! target curve (dry − 3n dB) over the whole render, the threshold ±1.5 LU (median
//! ≤ 1). Also: the trim's wobble on dense signals (pumping) and the worst peak of a
//! sine switched on at the whisker's pitch.
//!
//! cargo run -p nine-lives-lab --release --example loudness_match -- <drum loop.wav> <vocal.wav>

mod common;

use common::*;
use nxs_analysis::echoes::window_loudness;
use nxs_analysis::read_wav_stereo;
use nxs_analysis::synth::pink;
use nxs_dsp::KWeighting;
use nxs_dsp::materials::Material;
use nxs_dsp::vocal::phonemes::Row;

const RATE: f32 = 48_000.0;
const T: usize = 18_000;
const G_DB: f64 = -3.0;
const SECONDS: f64 = 12.0;
const CHUNK: usize = 64;

#[derive(Clone, Copy, Debug)]
struct Settings {
    tau: f64,
    range: f64,
    range_down: f64,
    down: f64,
    up: f64,
    floor_db: f64,
}

/// One tap's match.
struct Match {
    s: Settings,
    k_in: [KWeighting; 2],
    k_out: [KWeighting; 2],
    p_in: f64,
    p_out: f64,
    avg_in: f64,
    avg_out: f64,
    start: f64,
    trim_db: f64,
    n: usize,
}

impl Match {
    fn new(s: Settings, start: f64) -> Self {
        Self {
            s,
            k_in: [KWeighting::new(RATE as f64), KWeighting::new(RATE as f64)],
            k_out: [KWeighting::new(RATE as f64), KWeighting::new(RATE as f64)],
            p_in: 0.0,
            p_out: 0.0,
            avg_in: 0.0,
            avg_out: 0.0,
            start,
            trim_db: start,
            n: 0,
        }
    }

    /// Feeds one stereo sample of the life's input and output; returns the trim (dB)
    /// to apply to this output sample. Power is summed over the channels, as
    /// loudness is: a mono sum would read a decorrelated stereo output (the ghost's)
    /// 3 dB low.
    fn tick(&mut self, input: [f32; 2], output: [f32; 2]) -> f64 {
        for c in 0..2 {
            let a = self.k_in[c].tick(input[c] as f64);
            let b = self.k_out[c].tick(output[c] as f64);
            self.p_in += a * a;
            self.p_out += b * b;
        }
        self.n += 1;
        if self.n == CHUNK {
            let (pi, po) = (self.p_in / CHUNK as f64, self.p_out / CHUNK as f64);
            self.p_in = 0.0;
            self.p_out = 0.0;
            self.n = 0;
            let k = 1.0 - (-(CHUNK as f64) / (self.s.tau * RATE as f64)).exp();
            self.avg_in += k * (pi - self.avg_in);
            self.avg_out += k * (po - self.avg_out);
            let floor = 10f64.powf(self.s.floor_db / 10.0);
            if pi > floor && self.avg_out > 1e-15 {
                let target = (10.0 * (self.avg_in / self.avg_out).log10())
                    .clamp(self.start - self.s.range_down, self.start + self.s.range);
                let dt = CHUNK as f64 / RATE as f64;
                let step = target - self.trim_db;
                self.trim_db += step.clamp(-self.s.down * dt, self.s.up * dt);
            }
        }
        self.trim_db
    }
}

fn journey() -> Vec<(Make, f64)> {
    vec![
        (Box::new(|| Box::new(Clean)), 0.0),
        (Box::new(|| Box::new(CaticomCrush::new(6, 3))), 0.0),
        (
            Box::new(|| Box::new(Vowel::new(Row::AA, 130.81, RATE))),
            -10.3,
        ),
        (
            Box::new(|| Box::new(Whisker::new(Material::String, 220.0, 1.2, RATE))),
            -2.4,
        ),
        (
            Box::new(|| Box::new(ThinPhone::new(500.0, 2500.0, RATE))),
            7.6,
        ),
        (Box::new(|| Box::new(Saturate::new(24.0))), 7.4),
        (Box::new(|| Box::new(Dark::new(1500.0, 2.0, RATE))), 14.5),
        (Box::new(|| Box::new(Wobble::new(RATE))), 0.6),
        (Box::new(|| Box::new(Ghost::new(1.5, 4000.0, RATE))), 5.0),
    ]
}

type Stereo = (Vec<f32>, Vec<f32>);

fn whole(s: &Stereo) -> f64 {
    window_loudness(&s.0, &s.1, RATE as f64, 0, s.0.len(), 1)[0]
}

/// Tap n: life n on the dry delayed by n·T, matched, scaled by gⁿ. Returns the echo
/// and the trim's track (dB per chunk).
fn tap(x: &Stereo, n: usize, make: &Make, start: f64, s: Settings) -> (Stereo, Vec<f64>) {
    let d = n * T;
    let delay = |v: &[f32]| {
        let mut o = vec![0.0; v.len()];
        o[d.min(v.len())..].copy_from_slice(&v[..v.len() - d.min(v.len())]);
        o
    };
    let (il, ir) = (delay(&x.0), delay(&x.1));
    let mut life = make();
    let (mut l, mut r) = run(life.as_mut(), &il, &ir);
    let mut m = Match::new(s, start);
    let g = 10f64.powf(G_DB * n as f64 / 20.0);
    let mut track = Vec::new();
    for i in 0..l.len() {
        let trim = m.tick([il[i], ir[i]], [l[i], r[i]]);
        let k = (g * 10f64.powf(trim / 20.0)) as f32;
        l[i] *= k;
        r[i] *= k;
        if i % CHUNK == 0 {
            track.push(trim);
        }
    }
    ((l, r), track)
}

fn score(name: &str, x: &Stereo, s: Settings) -> (f64, f64, f64) {
    let dry = whole(x);
    let mut errors = Vec::new();
    let mut wobble: f64 = 0.0;
    for (i, (make, start)) in journey().iter().enumerate() {
        let n = i + 1;
        let (e, track) = tap(x, n, make, *start, s);
        errors.push(whole(&e) - dry - G_DB * n as f64);
        // Pumping: the trim's spread (5th to 95th percentile) once the tap has had
        // 3 s of signal.
        let from = (n * T + 3 * RATE as usize) / CHUNK;
        if from < track.len() {
            let mut t = track[from..].to_vec();
            t.sort_by(f64::total_cmp);
            wobble = wobble.max(t[t.len() * 95 / 100] - t[t.len() * 5 / 100]);
        }
    }
    let worst = errors
        .iter()
        .fold(0.0f64, |w, e| if e.abs() > w.abs() { *e } else { w });
    let mut abs: Vec<f64> = errors.iter().map(|e| e.abs()).collect();
    abs.sort_by(f64::total_cmp);
    println!(
        "  {name:<9} errors [{}] LU; worst {worst:+.1}, median |e| {:.1}; trim spread {wobble:.1} dB",
        errors
            .iter()
            .map(|e| format!("{e:+.1}"))
            .collect::<Vec<_>>()
            .join(" "),
        abs[abs.len() / 2]
    );
    (worst.abs(), abs[abs.len() / 2], wobble)
}

/// A 220 Hz sine (the whisker's note, so on its first mode) switched on at 1 s:
/// the whisker tap's peak over the sine's own peak, in the first 50 ms and after.
fn sine_on_mode(s: Settings) -> (f64, f64) {
    let n = (4.0 * RATE) as usize;
    let on = RATE as usize;
    let x: Vec<f32> = (0..n)
        .map(|i| {
            if i < on {
                0.0
            } else {
                0.25 * (std::f32::consts::TAU * 220.0 * i as f32 / RATE).sin()
            }
        })
        .collect();
    // Before the sine, pink at −30 dBFS so the trim has been at work.
    let noise = pink(9, n, 0.03);
    let x: Vec<f32> = x
        .iter()
        .zip(&noise)
        .map(|(a, b)| if (a.abs()) > 0.0 { *a } else { *b })
        .collect();
    let journey = journey();
    let (e, _) = tap(&(x.clone(), x), 0, &journey[3].0, journey[3].1, s);
    let peak = |a: usize, b: usize| e.0[a..b].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let db = |p: f32| 20.0 * (p as f64 / 0.25).log10();
    (db(peak(on, on + 2400)), db(peak(on + 2400, n)))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() >= 3,
        "usage: loudness_match <drum loop.wav> <vocal.wav>"
    );
    let len = (SECONDS * RATE as f64) as usize;
    let load = |p: &str| {
        let (l, r, _) = read_wav_stereo(p).unwrap();
        let n = len.min(l.len());
        let mut o = (l[..n].to_vec(), r[..n].to_vec());
        o.0.resize(len, 0.0);
        o.1.resize(len, 0.0);
        o
    };
    let mut impulse = vec![0.0f32; len];
    impulse[0] = 0.5;
    let mut burst = vec![0.0f32; len];
    burst[..2400].copy_from_slice(&pink(5, 2400, 0.1));
    let signals: Vec<(&str, Stereo)> = vec![
        ("impulse", (impulse.clone(), impulse)),
        ("burst", (burst.clone(), burst)),
        ("drums", load(&args[1])),
        ("vocal", load(&args[2])),
    ];
    let candidates = [
        Settings {
            tau: 1.0,
            range: 18.0,
            range_down: 48.0,
            down: 240.0,
            up: 6.0,
            floor_db: -60.0,
        },
        Settings {
            tau: 2.0,
            range: 18.0,
            range_down: 48.0,
            down: 240.0,
            up: 6.0,
            floor_db: -60.0,
        },
        Settings {
            tau: 3.0,
            range: 18.0,
            range_down: 48.0,
            down: 240.0,
            up: 6.0,
            floor_db: -60.0,
        },
        Settings {
            tau: 3.0,
            range: 18.0,
            range_down: 48.0,
            down: 480.0,
            up: 3.0,
            floor_db: -60.0,
        },
    ];
    for s in candidates {
        println!("== {s:?}");
        for (name, x) in &signals {
            score(name, x, s);
        }
        let (first, after) = sine_on_mode(s);
        println!(
            "  sine on the whisker's mode: peak {first:+.1} dB in the first 50 ms, {after:+.1} dB after"
        );
    }
}
