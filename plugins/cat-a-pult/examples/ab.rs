//! A blind, loudness-matched ABX test of the five types, to run with other producers.
//!
//! ```text
//! cargo run --release -p nxs-cat-a-pult --example ab -- <stems> <out> [options]
//!
//!   <stems>       a folder of WAV files (16/24/32-bit PCM or 32-bit float, any rate)
//!   <out>         a new folder for the test: index.html and audio/ (keep it outside
//!                 the repository; nothing in it may be committed)
//!   --drive DB    drive for every band (default 30)
//!   --seconds S   length of each excerpt (default 8)
//!   --trials N    ABX trials per listener (default 30: three per pair of types)
//! ```
//!
//! Every stem goes through every type: all three bands on that type at the same
//! drive, Tone 0, Mix 100 %. Each render is cut to the same excerpt (taken from 30 %
//! into the stem, after the plugin has played everything before it, so the level
//! match has settled) and scaled to −23 LUFS (BS.1770, as `nxs-analysis` measures
//! it), so loudness can't give a type away. Files get random names.
//!
//! Open `<out>/index.html` in a browser. Each trial plays A, B and X, where X is A or
//! B at random; the listener says which. Playback switches at the same position. The
//! page reveals the types only at the end, with each pair's score and its one-sided
//! binomial p-value (chance is 50 %), and saves the answers as JSON. Pool several
//! listeners' files to judge a pair: if a pair can't be told apart, those two types
//! may be one type too many.

use nxs::{Audio, Host, Plugin, Transport};
use nxs_analysis::loudness::integrated;
use nxs_analysis::read_wav_channels;
use nxs_cat_a_pult::{CatAPult, params};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const TYPES: [&str; 5] = ["Exciter", "Warmth", "Drive", "Bite", "Crush"];
const TARGET_LUFS: f64 = -23.0;

struct Options {
    stems: PathBuf,
    out: PathBuf,
    drive: f32,
    seconds: f32,
    trials: usize,
}

fn options() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: ab <stems folder> <out folder> [--drive DB] [--seconds S] [--trials N]";
    let mut positional = vec![];
    let (mut drive, mut seconds, mut trials) = (30.0, 8.0, 30);
    let mut i = 0;
    while i < args.len() {
        let value = || args.get(i + 1).expect(usage);
        match args[i].as_str() {
            "--drive" => drive = value().parse().expect(usage),
            "--seconds" => seconds = value().parse().expect(usage),
            "--trials" => trials = value().parse().expect(usage),
            other => {
                positional.push(other.to_string());
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    if positional.len() != 2 {
        eprintln!("{usage}");
        std::process::exit(2);
    }
    Options {
        stems: positional[0].clone().into(),
        out: positional[1].clone().into(),
        drive,
        seconds,
        trials,
    }
}

/// A tiny xorshift generator, seeded from the clock: the order and names differ on
/// every run, which is the point.
struct Random(u64);

impl Random {
    fn new() -> Self {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Self(t | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn name(&mut self) -> String {
        format!("{:012x}", self.next() & 0xffff_ffff_ffff)
    }
}

/// The plugin's params with every band on `kind` at `drive`.
fn values(kind: usize, drive: f32) -> Vec<f32> {
    let mut v = vec![0.0; CatAPult::NUM_PARAMS as usize];
    v[params::LOW_SPLIT as usize] = 160.0;
    v[params::HIGH_SPLIT as usize] = 2500.0;
    for base in params::BANDS {
        v[(base + params::TYPE) as usize] = kind as f32;
        v[(base + params::DRIVE) as usize] = drive;
    }
    v[params::MIX as usize] = 1.0;
    v
}

fn render(kind: usize, drive: f32, rate: f32, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let values = values(kind, drive);
    let transport = Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: rate as f64 / 2.0,
        position_quarters: None,
    };
    let mut plugin = CatAPult::new(rate, &Host::from_values(&values, transport));
    let (mut l, mut r) = (vec![0.0; left.len()], vec![0.0; left.len()]);
    for start in (0..left.len()).step_by(512) {
        let end = (start + 512).min(left.len());
        plugin.process(
            &Host::from_values(&values, transport),
            Audio {
                in_left: &left[start..end],
                in_right: &right[start..end],
                out_left: &mut l[start..end],
                out_right: &mut r[start..end],
            },
        );
    }
    (l, r)
}

/// 16-bit PCM with TPDF dither: every browser plays it.
fn write_pcm16(path: &Path, left: &[f32], right: &[f32], rate: u32, random: &mut Random) {
    let mut out = Vec::with_capacity(44 + left.len() * 4);
    let data = (left.len() * 4) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    let mut uniform = || (random.next() >> 11) as f32 / (1u64 << 53) as f32 - 0.5;
    for (&a, &b) in left.iter().zip(right) {
        for v in [a, b] {
            let dither = uniform() + uniform();
            let q = (v * 32767.0 + dither).round().clamp(-32768.0, 32767.0) as i16;
            out.extend_from_slice(&q.to_le_bytes());
        }
    }
    std::fs::write(path, out).expect("write a WAV file");
}

fn main() {
    let o = options();
    let mut stems: Vec<PathBuf> = std::fs::read_dir(&o.stems)
        .expect("read the stems folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")))
        .collect();
    stems.sort();
    assert!(!stems.is_empty(), "no .wav files in the stems folder");
    let audio = o.out.join("audio");
    std::fs::create_dir_all(&audio).expect("create the output folder");
    let mut random = Random::new();

    // clips[stem][type] = file name
    let mut clips: Vec<Vec<String>> = vec![];
    for (s, path) in stems.iter().enumerate() {
        let (channels, rate) = read_wav_channels(path).expect("read a WAV file");
        let left = channels[0].clone();
        let right = channels.get(1).cloned().unwrap_or_else(|| left.clone());
        let rate_f = rate as f32;
        let length = (o.seconds * rate_f) as usize;
        let start = (left.len() * 3 / 10).min(left.len().saturating_sub(length));
        let end = (start + length).min(left.len());
        println!("stem {} ({:.1} s)", s + 1, left.len() as f32 / rate_f);
        let mut row = vec![];
        for (k, name) in TYPES.iter().enumerate() {
            let (l, r) = render(k, o.drive, rate_f, &left[..end], &right[..end]);
            let (l, r) = (&l[start..], &r[start..]);
            let gain = 10f32.powf((TARGET_LUFS - integrated(l, r, rate_f)) as f32 / 20.0);
            let (l, r): (Vec<f32>, Vec<f32>) =
                l.iter().zip(r).map(|(a, b)| (a * gain, b * gain)).unzip();
            let file = format!("{}.wav", random.name());
            write_pcm16(&audio.join(&file), &l, &r, rate, &mut random);
            println!("  {name:8} gain {:+.1} dB", 20.0 * gain.log10());
            row.push(file);
        }
        clips.push(row);
    }

    // Trials: every pair of types equally often, stems and X at random, then shuffled.
    let pairs: Vec<(usize, usize)> = (0..5)
        .flat_map(|a| (a + 1..5).map(move |b| (a, b)))
        .collect();
    let mut trials = vec![];
    for t in 0..o.trials {
        let (a, b) = pairs[t % pairs.len()];
        let (a, b) = if random.below(2) == 0 { (a, b) } else { (b, a) };
        trials.push((random.below(clips.len()), a, b, random.below(2)));
    }
    for i in (1..trials.len()).rev() {
        trials.swap(i, random.below(i + 1));
    }
    let mut json = String::from("[");
    for (i, (s, a, b, x)) in trials.iter().enumerate() {
        let _ = write!(
            json,
            "{}{{\"a\":\"{}\",\"b\":\"{}\",\"x\":{},\"types\":[{},{}]}}",
            if i > 0 { "," } else { "" },
            clips[*s][*a],
            clips[*s][*b],
            x,
            a,
            b
        );
    }
    json.push(']');
    let page = PAGE
        .replace("/*TRIALS*/[]", &json)
        .replace("/*DRIVE*/0", &format!("{}", o.drive));
    std::fs::write(o.out.join("index.html"), page).expect("write index.html");
    println!("\nopen {} in a browser", o.out.join("index.html").display());
}

const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Cat-a-pult ABX</title>
<style>
  body { background:#0b0a0c; color:#f4eee8; font:16px/1.5 system-ui, sans-serif; max-width:640px; margin:40px auto; padding:0 16px }
  h1 { font-size:22px; letter-spacing:.06em; text-transform:uppercase; color:#ff7a1a }
  button { font:inherit; padding:10px 18px; margin:4px; border-radius:999px; border:2px solid #333; background:#1b181d; color:inherit; cursor:pointer }
  button.on { border-color:#ff7a1a; color:#ff7a1a }
  .answer button { background:#2a1d14 }
  table { border-collapse:collapse; width:100% } td, th { padding:6px 8px; border-bottom:1px solid #2a252b; text-align:left }
  .dim { color:#93898f }
</style></head><body>
<h1>Cat-a-pult: which is X?</h1>
<p class="dim">Every clip is matched to the same loudness. Listen to A, B and X as often as you like (switching keeps the position), then say whether X is A or B. Use headphones or monitors, at one comfortable level for the whole test.</p>
<p>Your name: <input id="who" style="font:inherit"></p>
<div id="test">
  <p id="progress"></p>
  <div><button data-k="a">A</button><button data-k="b">B</button><button data-k="x">X</button><button id="stop">Stop</button></div>
  <p class="answer"><button id="isA">X is A</button><button id="isB">X is B</button></p>
</div>
<div id="result" hidden></div>
<audio id="player" preload="auto"></audio>
<script>
const TYPES = ["Exciter", "Warmth", "Drive", "Bite", "Crush"]
const DRIVE = /*DRIVE*/0
const trials = /*TRIALS*/[]
const answers = []
let at = 0, playing = null
const player = document.getElementById("player")
const src = (t, k) => "audio/" + (k === "a" ? t.a : k === "b" ? t.b : (t.x === 0 ? t.a : t.b))
function play(k) {
  const t = trials[at], time = player.src ? player.currentTime : 0
  player.src = src(t, k); player.currentTime = time; player.play()
  playing = k
  document.querySelectorAll("[data-k]").forEach((b) => b.classList.toggle("on", b.dataset.k === k))
}
document.querySelectorAll("[data-k]").forEach((b) => b.onclick = () => play(b.dataset.k))
document.getElementById("stop").onclick = () => { player.pause(); playing = null; document.querySelectorAll("[data-k]").forEach((b) => b.classList.remove("on")) }
function show() {
  player.pause(); player.removeAttribute("src"); playing = null
  document.querySelectorAll("[data-k]").forEach((b) => b.classList.remove("on"))
  document.getElementById("progress").textContent = `Trial ${at + 1} of ${trials.length}`
}
function answer(sayA) {
  const t = trials[at]
  answers.push({ types: t.types, correct: (t.x === 0) === sayA })
  if (++at < trials.length) show(); else finish()
}
document.getElementById("isA").onclick = () => answer(true)
document.getElementById("isB").onclick = () => answer(false)
// One-sided binomial: the chance of k or more right out of n by guessing.
function pValue(k, n) {
  let p = 0, c = 1
  for (let i = 0; i <= n; i++) { if (i > 0) c = c * (n - i + 1) / i; if (i >= k) p += c }
  return p / 2 ** n
}
function finish() {
  player.pause()
  document.getElementById("test").hidden = true
  const score = new Map()
  for (const a of answers) {
    const key = [...a.types].sort().map((i) => TYPES[i]).join(" vs ")
    const s = score.get(key) ?? { right: 0, n: 0 }; s.n++; if (a.correct) s.right++; score.set(key, s)
  }
  let rows = ""
  for (const [key, s] of [...score].sort()) {
    const p = pValue(s.right, s.n)
    rows += `<tr><td>${key}</td><td>${s.right} / ${s.n}</td><td>${p.toFixed(3)}</td><td>${p < 0.05 ? "told apart" : "not shown (pool more listeners)"}</td></tr>`
  }
  const who = document.getElementById("who").value || "anonymous"
  const blob = new Blob([JSON.stringify({ who, drive: DRIVE, answers: answers.map((a) => ({ pair: a.types.map((i) => TYPES[i]), correct: a.correct })) }, null, 1)], { type: "application/json" })
  const r = document.getElementById("result")
  r.innerHTML = `<h1>Results</h1><table><tr><th>Pair</th><th>Right</th><th>p</th><th></th></tr>${rows}</table>
    <p class="dim">p is the chance of scoring this well by guessing. With three trials a pair, one listener can't reach p &lt; 0.05; pool the saved files of several listeners (add the rights and the totals per pair).</p>
    <p><a download="cat-a-pult-abx-${who}.json" href="${URL.createObjectURL(blob)}" style="color:#ff7a1a">Save my answers</a></p>`
  r.hidden = false
}
show()
</script></body></html>
"#;
