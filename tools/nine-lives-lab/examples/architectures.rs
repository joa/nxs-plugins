//! The three candidate architectures (A multi-tap, B cascade, C single loop), rendered
//! and measured as the render protocol in `docs/nine-lives.md` fixes them, plus the
//! blind ABX set.
//!
//! cargo run -p nine-lives-lab --release --example architectures -- <out dir> <drum loop.wav> <vocal.wav>
//!
//! The stems come from the producer's own collection; their paths are arguments only.
//! Everything written goes under <out dir>, which must be outside the repository.

mod common;

use common::*;
use nxs_analysis::echoes::{null_depth_db, window_loudness};
use nxs_analysis::loudness::integrated;
use nxs_analysis::stereo::mono_loss_db;
use nxs_analysis::synth::pink;
use nxs_analysis::{read_wav_stereo, write_wav_stereo};
use nxs_nyan_vocalist::phonemes::Row;
use nxs_whiskers::materials::Material;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const RATE: f32 = 48_000.0;
const T: usize = 18_000; // 375 ms
const G_DB: f64 = -3.0;
const ECHOES: usize = 9;
const SECONDS: f64 = 12.0;
const FADE: usize = 480; // C's 10 ms crossfade

type Stereo = (Vec<f32>, Vec<f32>);

/// The journey of the protocol: (life, static trim in dB).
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

fn gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

fn delayed(x: &[f32], d: usize) -> Vec<f32> {
    let mut y = vec![0.0; x.len()];
    if d < x.len() {
        y[d..].copy_from_slice(&x[..x.len() - d]);
    }
    y
}

fn scale(x: &mut [f32], g: f32) {
    for v in x {
        *v *= g;
    }
}

/// A: echo n = gⁿ · trim_n · life_n(x(t − nT)). `trims` overrides the static ones.
fn render_a(x: &Stereo, trims: Option<&[f64]>) -> Vec<Stereo> {
    journey()
        .into_iter()
        .enumerate()
        .map(|(i, (make, trim))| {
            let trim = trims.map_or(trim, |t| t[i]);
            let n = i + 1;
            let mut life = make();
            let (mut l, mut r) = run(life.as_mut(), &delayed(&x.0, n * T), &delayed(&x.1, n * T));
            let g = gain(G_DB * n as f64 + trim);
            scale(&mut l, g);
            scale(&mut r, g);
            (l, r)
        })
        .collect()
}

/// B: stage_n = g · trim_n · life_n(stage_{n−1}(t − T)). With `oracle`, each
/// stage's trim is instead chosen after the fact so that the stage lands exactly on
/// the target curve (dry − 3n dB, ungated K-weighted, whole render); the next stage
/// then hears it at that level. Returns the echoes and the trims used.
fn render_b(x: &Stereo, oracle: bool) -> (Vec<Stereo>, Vec<f64>) {
    let dry = whole(x);
    let mut stage = x.clone();
    let mut echoes = Vec::new();
    let mut trims = Vec::new();
    for (i, (make, trim)) in journey().into_iter().enumerate() {
        let mut life = make();
        let (mut l, mut r) = run(life.as_mut(), &delayed(&stage.0, T), &delayed(&stage.1, T));
        let trim = if oracle {
            let out = whole(&(l.clone(), r.clone()));
            let target = dry + G_DB * (i + 1) as f64;
            target - out - G_DB
        } else {
            trim
        };
        let g = gain(G_DB + trim);
        scale(&mut l, g);
        scale(&mut r, g);
        stage = (l, r);
        echoes.push(stage.clone());
        trims.push(trim);
    }
    (echoes, trims)
}

/// A's oracle trims: each tap scaled onto the target curve (its life's input level is
/// fixed, so scaling the output afterwards is exact).
fn oracle_a(x: &Stereo) -> Vec<f64> {
    let dry = whole(x);
    let zero = vec![0.0; ECHOES];
    render_a(x, Some(&zero))
        .iter()
        .enumerate()
        .map(|(i, e)| dry + G_DB * (i + 1) as f64 - whole(e))
        .collect()
}

/// C's hit detector: fast envelope (instant rise, 8 ms fall) against a 25 ms mean.
struct Hits {
    fast: f32,
    slow: f32,
    fall: f32,
    mean: f32,
    since: usize,
}

impl Hits {
    fn new() -> Self {
        Self {
            fast: 0.0,
            slow: 0.0,
            fall: (-1.0 / (0.008 * RATE)).exp(),
            mean: 1.0 - (-1.0 / (0.025 * RATE)).exp(),
            since: usize::MAX / 2,
        }
    }

    fn tick(&mut self, x: f32) -> bool {
        let a = x.abs();
        self.fast = a.max(self.fast * self.fall);
        self.slow += self.mean * (a - self.slow);
        self.since += 1;
        let hit = self.fast > 4.0 * self.slow
            && self.fast > gain(-50.0)
            && self.since > (0.05 * RATE) as usize;
        if hit {
            self.since = 0;
        }
        hit
    }
}

/// C: one line, the life switched by passes since the last hit. Echo n leaves the
/// line n·T after its hit, so the pass is max(1, ⌊(t − hit + fade)/T⌋): the switch's
/// crossfade ends as the echo lands (see the protocol's corrections).
fn render_c(x: &Stereo, trims: Option<&[f64]>) -> (Vec<Stereo>, usize) {
    let len = x.0.len();
    let mut lives: Vec<(Box<dyn Life>, Make, f32)> = journey()
        .into_iter()
        .enumerate()
        .map(|(i, (make, trim))| (make(), make, gain(G_DB + trims.map_or(trim, |t| t[i]))))
        .collect();
    let mut echoes: Vec<Stereo> = (0..ECHOES)
        .map(|_| (vec![0.0; len], vec![0.0; len]))
        .collect();
    let (mut zl, mut zr) = (vec![0.0f32; len], vec![0.0f32; len]);
    let mut hits = Hits::new();
    let mut last_hit: Option<usize> = None;
    let mut hit_count = 0;
    let mut current = 0usize; // 0 = none, 1..=9 a life
    let mut previous = 0usize;
    let mut fade = 0usize;
    for t in 0..len {
        if hits.tick(0.5 * (x.0[t] + x.1[t])) {
            last_hit = Some(t);
            hit_count += 1;
        }
        let k = match last_hit {
            Some(h) => {
                // The switch ends as the echo arrives, so the outgoing life never
                // hears the start of the next echo.
                let pass = ((t - h + FADE) / T).max(1);
                if pass <= ECHOES { pass } else { 0 }
            }
            None => 0,
        };
        if k != current {
            previous = current;
            current = k;
            fade = FADE;
            if current > 0 {
                let fresh = (lives[current - 1].1)();
                lives[current - 1].0 = fresh;
            }
        }
        let (il, ir) = if t >= T {
            (zl[t - T], zr[t - T])
        } else {
            (0.0, 0.0)
        };
        let mut run_one = |which: usize| -> (f32, f32) {
            let (life, _, g) = &mut lives[which - 1];
            let (mut l, mut r) = ([il], [ir]);
            life.process(&mut l, &mut r);
            (l[0] * *g, r[0] * *g)
        };
        let w = fade as f32 / FADE as f32;
        let (mut el, mut er) = (0.0, 0.0);
        if current > 0 {
            let (l, r) = run_one(current);
            let k = 1.0 - w;
            echoes[current - 1].0[t] += k * l;
            echoes[current - 1].1[t] += k * r;
            el += k * l;
            er += k * r;
        }
        if fade > 0 {
            if previous > 0 {
                let (l, r) = run_one(previous);
                echoes[previous - 1].0[t] += w * l;
                echoes[previous - 1].1[t] += w * r;
                el += w * l;
                er += w * r;
            }
            fade -= 1;
        }
        zl[t] = x.0[t] + el;
        zr[t] = x.1[t] + er;
    }
    (echoes, hit_count)
}

fn fmt(v: &[f64]) -> String {
    v.iter()
        .map(|e| format!("{e:+.1}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn mix(x: &Stereo, echoes: &[Stereo]) -> Stereo {
    let (mut l, mut r) = x.clone();
    for (el, er) in echoes {
        for i in 0..l.len() {
            l[i] += el[i];
            r[i] += er[i];
        }
    }
    (l, r)
}

fn peak(s: &Stereo) -> f32 {
    s.0.iter().chain(&s.1).fold(0.0f32, |m, v| m.max(v.abs()))
}

fn db(x: f64) -> f64 {
    20.0 * x.abs().max(1e-12).log10()
}

/// Whole-render K-weighted loudness, ungated.
fn whole(s: &Stereo) -> f64 {
    window_loudness(&s.0, &s.1, RATE as f64, 0, s.0.len(), 1)[0]
}

fn report(name: &str, x: &Stereo, echoes: &[Stereo], out: &mut String) -> Stereo {
    let m = mix(x, echoes);
    let dry = whole(x);
    let errors: Vec<f64> = echoes
        .iter()
        .enumerate()
        .map(|(i, e)| whole(e) - dry - G_DB * (i + 1) as f64)
        .collect();
    let worst = errors
        .iter()
        .fold(0.0f64, |w, e| if e.abs() > w.abs() { *e } else { w });
    let mut sorted: Vec<f64> = errors.iter().map(|e| e.abs()).collect();
    sorted.sort_by(f64::total_cmp);
    let dc = m.0.iter().chain(&m.1).map(|&v| v as f64).sum::<f64>() / (2 * m.0.len()) as f64;
    let _ = writeln!(
        out,
        "{name}: echo errors vs −3n dB [{}] LU; worst {worst:+.1}, median |e| {:.1}; peak {:+.1} dBFS; DC {:.0} dBFS; mono loss {:.2} dB",
        errors
            .iter()
            .map(|e| format!("{e:+.1}"))
            .collect::<Vec<_>>()
            .join(" "),
        sorted[sorted.len() / 2],
        db(peak(&m) as f64),
        db(dc),
        mono_loss_db(&m.0, &m.1),
    );
    m
}

/// A small, seeded generator for the ABX draw (an LCG; the seed is in the key).
struct Draw(u64);

impl Draw {
    fn bit(&mut self) -> bool {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) & 1 == 1
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert!(
        args.len() == 4,
        "usage: architectures <out dir> <drum loop.wav> <vocal.wav>"
    );
    let out_dir = PathBuf::from(&args[1]);
    let renders = out_dir.join("renders");
    std::fs::create_dir_all(&renders).unwrap();
    let len = (SECONDS * RATE as f64) as usize;
    let start = (0.1 * RATE) as usize;

    let place = |l: &[f32], r: &[f32]| -> Stereo {
        let (mut a, mut b) = (vec![0.0f32; len], vec![0.0f32; len]);
        let n = l.len().min(len - start);
        a[start..start + n].copy_from_slice(&l[..n]);
        b[start..start + n].copy_from_slice(&r[..n]);
        (a, b)
    };
    let stem = |path: &str| -> Stereo {
        let (l, r, rate) = read_wav_stereo(path).unwrap();
        assert_eq!(rate, 48_000, "stems are expected at 48 kHz");
        let n = (8.0 * RATE) as usize;
        place(&l[..n.min(l.len())], &r[..n.min(r.len())])
    };
    let mut impulse = vec![0.0f32; 1];
    impulse[0] = 0.5;
    let burst = pink(31, (0.1 * RATE) as usize, gain(-12.0));
    let signals: Vec<(&str, Stereo)> = vec![
        ("impulse", place(&impulse, &impulse)),
        ("burst", place(&burst, &burst)),
        ("drums", stem(&args[2])),
        ("vocal", stem(&args[3])),
    ];

    let mut text = String::new();
    let mut mixes: Vec<(String, [Stereo; 3])> = Vec::new();
    for (name, x) in &signals {
        let _ = writeln!(text, "\n== {name}");
        let _ = writeln!(text, "static trims (the protocol's):");
        report("A multi-tap", x, &render_a(x, None), &mut text);
        report("B cascade  ", x, &render_b(x, false).0, &mut text);
        report("C one loop ", x, &render_c(x, None).0, &mut text);
        let trims_a = oracle_a(x);
        let (b_echoes, trims_b) = render_b(x, true);
        let _ = writeln!(
            text,
            "oracle trims (each echo put on the curve): A [{}] dB; B and C [{}] dB",
            fmt(&trims_a),
            fmt(&trims_b)
        );
        let a = report("A multi-tap", x, &render_a(x, Some(&trims_a)), &mut text);
        let b = report("B cascade  ", x, &b_echoes, &mut text);
        let (c_echoes, hits) = render_c(x, Some(&trims_b));
        let c = report("C one loop ", x, &c_echoes, &mut text);
        let _ = writeln!(text, "C saw {hits} hits");
        let null = |p: &Stereo, q: &Stereo| {
            let pl: Vec<f32> = p.0.iter().chain(&p.1).copied().collect();
            let ql: Vec<f32> = q.0.iter().chain(&q.1).copied().collect();
            null_depth_db(&pl, &ql)
        };
        let _ = writeln!(
            text,
            "null B−C {:.1} dB, A−B {:.1} dB, A−C {:.1} dB",
            null(&b, &c),
            null(&a, &b),
            null(&a, &c)
        );
        for (tag, m) in [("A", &a), ("B", &b), ("C", &c)] {
            write_wav_stereo(
                renders.join(format!("{name}-{tag}.wav")),
                &m.0,
                &m.1,
                48_000,
            )
            .unwrap();
        }
        mixes.push((name.to_string(), [a, b, c]));
    }
    print!("{text}");
    std::fs::write(out_dir.join("measurements.txt"), &text).unwrap();

    abx(&out_dir, &mixes);
}

/// The ABX set: A–B and B–C on the drum loop and the vocal, and B–C on the burst, 16
/// trials each.
fn abx(out_dir: &Path, mixes: &[(String, [Stereo; 3])]) {
    let dir = out_dir.join("abx");
    std::fs::create_dir_all(&dir).unwrap();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    let mut draw = Draw(seed);
    let mut key = format!("Nine Lives ABX key. Written before listening. seed {seed}\n");
    let mut pairs_js = String::new();
    // B–C on the burst joins because its null (−27.7 dB) missed the −30 dB that would
    // have settled it (see the protocol).
    let pairs = [
        ("drums", 0, 1),
        ("vocal", 0, 1),
        ("drums", 1, 2),
        ("vocal", 1, 2),
        ("burst", 1, 2),
    ];
    for (p, (signal, first, second)) in pairs.iter().enumerate() {
        let m = &mixes.iter().find(|(n, _)| n == signal).unwrap().1;
        let (mut one, mut two) = (m[*first].clone(), m[*second].clone());
        // Loudness match: the louder comes down to the quieter.
        let (l1, l2) = (
            integrated(&one.0, &one.1, RATE),
            integrated(&two.0, &two.1, RATE),
        );
        let target = l1.min(l2);
        for (s, l) in [(&mut one, l1), (&mut two, l2)] {
            let g = gain(target - l);
            scale(&mut s.0, g);
            scale(&mut s.1, g);
        }
        let top = peak(&one).max(peak(&two));
        if top > gain(-0.3) {
            let g = gain(-0.3) / top;
            for s in [&mut one, &mut two] {
                scale(&mut s.0, g);
                scale(&mut s.1, g);
            }
        }
        let (m1, m2) = (
            integrated(&one.0, &one.1, RATE),
            integrated(&two.0, &two.1, RATE),
        );
        assert!((m1 - m2).abs() <= 0.5, "pair {p}: {m1} vs {m2} LUFS");
        let swap = draw.bit();
        let (a, b, a_is, b_is) = if swap {
            (&two, &one, *second, *first)
        } else {
            (&one, &two, *first, *second)
        };
        let label = |i: usize| ["A multi-tap", "B cascade", "C one loop"][i];
        let _ = writeln!(
            key,
            "pair {}: {signal}; a = {}, b = {}; matched {m1:.2} / {m2:.2} LUFS",
            p + 1,
            label(a_is),
            label(b_is)
        );
        write_wav_stereo(dir.join(format!("p{}-a.wav", p + 1)), &a.0, &a.1, 48_000).unwrap();
        write_wav_stereo(dir.join(format!("p{}-b.wav", p + 1)), &b.0, &b.1, 48_000).unwrap();
        let mut xs = String::new();
        for trial in 1..=16 {
            let x_is_a = draw.bit();
            xs.push(if x_is_a { 'a' } else { 'b' });
            let x = if x_is_a { a } else { b };
            write_wav_stereo(
                dir.join(format!("p{}-x{trial:02}.wav", p + 1)),
                &x.0,
                &x.1,
                48_000,
            )
            .unwrap();
        }
        let _ = writeln!(key, "pair {} X by trial: {xs}", p + 1);
        let _ = write!(pairs_js, "{},", p + 1);
    }
    // The key goes beside the set, outside the repository; only its hash is committed.
    std::fs::write(out_dir.join("abx-key.txt"), &key).unwrap();
    std::fs::write(
        dir.join("index.html"),
        PLAYER.replace("__PAIRS__", pairs_js.trim_end_matches(',')),
    )
    .unwrap();
    println!("\nABX set written; key beside it (hash it before listening).");
}

/// A plain local ABX player. It doesn't know the answers: X is its own file per trial.
const PLAYER: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>Nine Lives ABX</title>
<style>
body{font:18px system-ui,sans-serif;max-width:720px;margin:40px auto;color:#222}
button{font:inherit;padding:10px 18px;margin:4px;border-radius:8px;border:1px solid #888;background:#f4f4f4;cursor:pointer}
button.pick{background:#dde8ff}
#log{white-space:pre-wrap;font-family:ui-monospace,monospace;font-size:14px;background:#f6f6f6;padding:12px;border-radius:8px}
</style></head><body>
<h1>Nine Lives: blind ABX</h1>
<p>Each pair has 16 trials. Listen to A, B and X as often as you like, then say whether X is A or B. After a pair's 16 trials, say which of A and B you prefer. At the end, copy the results block and paste it back.</p>
<h2 id="where"></h2>
<div>
<button id="pa">▶ A</button><button id="pb">▶ B</button><button id="px">▶ X</button><button id="stop">■ Stop</button>
</div>
<p id="ask">X is: <button id="xa" class="pick">A</button><button id="xb" class="pick">B</button></p>
<p id="pref" hidden>Pair done. Which do you prefer? <button id="fa" class="pick">A</button><button id="fb" class="pick">B</button><button id="fn" class="pick">No preference</button></p>
<h3>Results</h3><div id="log"></div>
<script>
const pairs=[__PAIRS__];let p=0,t=1;const answers={};const prefs={};
const audio=new Audio();
const play=f=>{audio.pause();audio.src=f;audio.currentTime=0;audio.play()};
const name=k=>`p${pairs[p]}-${k}.wav`;
const show=()=>{
  if(p>=pairs.length){document.getElementById("where").textContent="Done. Thank you.";document.getElementById("ask").hidden=true;document.getElementById("pref").hidden=true;return}
  document.getElementById("where").textContent=`Pair ${p+1} of ${pairs.length}, trial ${Math.min(t,16)} of 16`;
  const log=pairs.map(q=>`pair ${q}: ${(answers[q]||"")} pref ${prefs[q]||"-"}`).join("\n");
  document.getElementById("log").textContent=log;
};
document.getElementById("pa").onclick=()=>play(name("a"));
document.getElementById("pb").onclick=()=>play(name("b"));
document.getElementById("px").onclick=()=>play(name("x"+String(t).padStart(2,"0")));
document.getElementById("stop").onclick=()=>audio.pause();
const answer=v=>{const q=pairs[p];answers[q]=(answers[q]||"")+v;audio.pause();
  if(t<16){t++}else{document.getElementById("ask").hidden=true;document.getElementById("pref").hidden=false}show()};
document.getElementById("xa").onclick=()=>answer("a");
document.getElementById("xb").onclick=()=>answer("b");
const prefer=v=>{prefs[pairs[p]]=v;p++;t=1;document.getElementById("ask").hidden=false;document.getElementById("pref").hidden=true;show()};
document.getElementById("fa").onclick=()=>prefer("a");
document.getElementById("fb").onclick=()=>prefer("b");
document.getElementById("fn").onclick=()=>prefer("none");
show();
</script></body></html>
"#;
