//! Drives Whiskers natively, the way the host does: params as plain values from
//! plugin.json, stereo input, blocks of any size. Plus the test signals.

#![allow(dead_code)]

use nxs::{Audio, Host, Instrument, Plugin, Transport};
use nxs_whiskers::Whiskers;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const RATE: f32 = 48000.0;

/// Just enough JSON for plugin.json.
#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Object(map) => map.get(key).unwrap_or(&Json::Null),
            _ => &Json::Null,
        }
    }
    pub fn number(&self) -> f64 {
        match self {
            Json::Number(n) => *n,
            Json::Bool(b) => *b as u8 as f64,
            other => panic!("not a number: {other:?}"),
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Json::Text(s) => s,
            other => panic!("not a string: {other:?}"),
        }
    }
    pub fn list(&self) -> &[Json] {
        match self {
            Json::List(items) => items,
            _ => &[],
        }
    }
    pub fn entries(&self) -> Vec<(&String, &Json)> {
        match self {
            Json::Object(map) => map.iter().collect(),
            _ => Vec::new(),
        }
    }
}

pub fn parse(text: &str) -> Json {
    let bytes = text.as_bytes();
    let mut pos = 0;
    parse_value(bytes, &mut pos)
}

fn skip(b: &[u8], pos: &mut usize) {
    while *pos < b.len() && b[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
}

fn parse_value(b: &[u8], pos: &mut usize) -> Json {
    skip(b, pos);
    match b[*pos] {
        b'{' => {
            *pos += 1;
            let mut map = BTreeMap::new();
            loop {
                skip(b, pos);
                if b[*pos] == b'}' {
                    *pos += 1;
                    return Json::Object(map);
                }
                let Json::Text(key) = parse_value(b, pos) else {
                    panic!("object key")
                };
                skip(b, pos);
                assert_eq!(b[*pos], b':');
                *pos += 1;
                let value = parse_value(b, pos);
                assert!(
                    map.insert(key.clone(), value).is_none(),
                    "duplicate key {key}"
                );
                skip(b, pos);
                if b[*pos] == b',' {
                    *pos += 1;
                }
            }
        }
        b'[' => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                skip(b, pos);
                if b[*pos] == b']' {
                    *pos += 1;
                    return Json::List(items);
                }
                items.push(parse_value(b, pos));
                skip(b, pos);
                if b[*pos] == b',' {
                    *pos += 1;
                }
            }
        }
        b'"' => {
            *pos += 1;
            let start = *pos;
            while b[*pos] != b'"' {
                *pos += 1;
            }
            *pos += 1;
            Json::Text(String::from_utf8(b[start..*pos - 1].to_vec()).unwrap())
        }
        b't' => {
            *pos += 4;
            Json::Bool(true)
        }
        b'f' => {
            *pos += 5;
            Json::Bool(false)
        }
        b'n' => {
            *pos += 4;
            Json::Null
        }
        _ => {
            let start = *pos;
            while *pos < b.len()
                && matches!(b[*pos], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            {
                *pos += 1;
            }
            Json::Number(
                std::str::from_utf8(&b[start..*pos])
                    .unwrap()
                    .parse()
                    .unwrap(),
            )
        }
    }
}

pub fn manifest() -> Json {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugin.json");
    parse(&std::fs::read_to_string(path).unwrap())
}

/// Every param at its default, indexed by id.
pub fn defaults() -> Vec<f32> {
    let params = manifest();
    let list = params.get("params").list();
    let mut v = vec![0.0; list.len()];
    for p in list {
        v[p.get("id").number() as usize] = p.get("default").number() as f32;
    }
    v
}

pub fn id_of(name: &str) -> u32 {
    manifest()
        .get("params")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .unwrap_or_else(|| panic!("no param {name}"))
        .get("id")
        .number() as u32
}

/// The index of `choice` in param `name`'s choices.
pub fn choice(name: &str, choice: &str) -> f32 {
    let m = manifest();
    let p = m
        .get("params")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .unwrap();
    p.get("choices")
        .list()
        .iter()
        .position(|c| c.text() == choice)
        .unwrap_or_else(|| panic!("{name}: no {choice}")) as f32
}

pub const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

pub struct Rig {
    pub plugin: Whiskers,
    pub values: Vec<f32>,
    pub block: usize,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        let plugin = Whiskers::new(RATE, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            block: 256,
        }
    }

    /// Defaults with these changes (choices by name, numbers as plain values).
    pub fn with(changes: &[(&str, Value)]) -> Self {
        let mut v = defaults();
        for (name, value) in changes {
            v[id_of(name) as usize] = value.plain(name);
        }
        Self::new(v)
    }

    pub fn set(&mut self, name: &str, value: Value) {
        self.values[id_of(name) as usize] = value.plain(name);
    }

    pub fn note_on(&mut self, key: u8) {
        self.plugin.note_on(key, 100);
    }

    pub fn note_off(&mut self, key: u8) {
        self.plugin.note_off(key);
    }

    /// Runs `left`/`right` through the plugin in blocks of `self.block`.
    pub fn run(&mut self, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let frames = left.len();
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        let mut pos = 0;
        while pos < frames {
            let n = self.block.min(frames - pos).clamp(1, 4096);
            let host = Host::from_values(&self.values, STOPPED);
            self.plugin.process(
                &host,
                Audio {
                    in_left: &left[pos..pos + n],
                    in_right: &right[pos..pos + n],
                    out_left: &mut l[pos..pos + n],
                    out_right: &mut r[pos..pos + n],
                },
            );
            pos += n;
        }
        assert!(
            l.iter().chain(&r).all(|s| s.is_finite()),
            "non-finite output"
        );
        (l, r)
    }

    /// A mono signal into both channels; returns the mid (L+R)/2.
    pub fn mono(&mut self, x: &[f32]) -> Vec<f32> {
        let (l, r) = self.run(x, x);
        l.iter().zip(&r).map(|(a, b)| 0.5 * (a + b)).collect()
    }
}

/// A param value: a number, or a choice by name.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    N(f32),
    C(&'static str),
}

impl Value {
    fn plain(&self, name: &str) -> f32 {
        match *self {
            Value::N(v) => v,
            Value::C(c) => choice(name, c),
        }
    }
}

/// Deterministic Gaussian-ish noise (sum of four LCG uniforms), unit variance.
pub fn noise(seed: u32, len: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(2654435761).wrapping_add(1);
    let mut uniform = move || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / (1 << 24) as f32 - 0.5
    };
    (0..len)
        .map(|_| (uniform() + uniform() + uniform() + uniform()) * 1.732)
        .collect()
}

/// A hat loop: a burst of high-passed noise (8 ms decay) every `every` seconds, with
/// an accent on every fourth. Peaks near `peak`. Returns the signal and the hit times.
pub fn hats(every: f64, seconds: f64, peak: f32, seed: u32) -> (Vec<f32>, Vec<f64>) {
    let n = (seconds * RATE as f64) as usize;
    let per = (every * RATE as f64).round() as usize;
    let white = noise(seed, n);
    // High-pass: first difference twice (+12 dB/oct), the hiss of a hat.
    let mut y = vec![0.0f32; n];
    let mut hits = Vec::new();
    for i in 0..n {
        let k = i % per;
        if k == 0 {
            hits.push(i as f64 / RATE as f64);
        }
        let accent = if (i / per).is_multiple_of(4) {
            1.0
        } else {
            0.6
        };
        let env = accent * (-(k as f32) / (0.008 * RATE)).exp();
        let hp = white[i] - 2.0 * white[i.saturating_sub(1)] + white[i.saturating_sub(2)];
        y[i] = hp * env;
    }
    let p = nxs_analysis::peak(&y);
    (y.iter().map(|v| v * peak / p).collect(), hits)
}

/// A synthetic drum loop at 120 BPM: a pitched kick on every beat, a noise snare on 2
/// and 4, a hat on every eighth. Peaks near `peak`.
pub fn drums(seconds: f32, peak: f32) -> Vec<f32> {
    let n = (seconds * RATE) as usize;
    let beat = (RATE * 0.5) as usize;
    let hiss = noise(7, n);
    let mut y = vec![0.0f32; n];
    for (i, v) in y.iter_mut().enumerate() {
        let in_beat = i % beat;
        let t = in_beat as f32 / RATE;
        let beat_no = i / beat;
        let kick =
            (2.0 * std::f32::consts::PI * (50.0 * t + 60.0 * (1.0 - (-t * 30.0).exp()) / 30.0))
                .sin()
                * (-t * 8.0).exp();
        let snare = if beat_no % 2 == 1 {
            hiss[i] * 0.5 * (-t * 18.0).exp()
        } else {
            0.0
        };
        let eighth = i % (beat / 2);
        let hat = hiss[(i * 7) % n] * 0.15 * (-(eighth as f32 / RATE) * 60.0).exp();
        *v = kick + snare + hat;
    }
    let p = nxs_analysis::peak(&y);
    y.iter().map(|v| v * peak / p).collect()
}

/// One click (a single sample) at `at` seconds in `seconds` of silence.
pub fn click(at: f64, seconds: f64, peak: f32) -> Vec<f32> {
    let mut x = vec![0.0; (seconds * RATE as f64) as usize];
    x[(at * RATE as f64) as usize] = peak;
    x
}

/// The frequency of MIDI key `key`.
pub fn hz(key: f64) -> f64 {
    440.0 * 2f64.powf((key - 69.0) / 12.0)
}

pub fn target_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// Prints a budget line and keeps it in target/budgets/, so `make check` shows the
/// measured values even though cargo hides the output of passing tests.
pub fn report(budget: &str, lines: &[String]) {
    let text = lines.join("\n");
    println!("{text}");
    let dir = target_dir().join("budgets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("whiskers-{budget}.txt")), text + "\n").unwrap();
}
