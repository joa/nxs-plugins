//! Drives Cat-a-pult natively, the way the host does: params as plain values from
//! plugin.json, stereo input, blocks of any size. Plus the test signals.

#![allow(dead_code)]

use nxs::{Audio, Host, Plugin, Transport};
use nxs_cat_a_pult::CatAPult;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const RATE: f32 = 48000.0;

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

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
    let mut v = vec![0.0; 17];
    for p in manifest().get("params").list() {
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

pub const TYPES: [&str; 5] = ["Exciter", "Warmth", "Drive", "Bite", "Crush"];
pub const BANDS: [&str; 3] = ["Low", "Mid", "High"];

/// Defaults with every band set to `kind` at `drive` dB and Tone 0.
pub fn all_bands(kind: usize, drive: f32) -> Vec<f32> {
    let mut v = defaults();
    for b in BANDS {
        v[id_of(&format!("{b} Type")) as usize] = kind as f32;
        v[id_of(&format!("{b} Drive")) as usize] = drive;
        v[id_of(&format!("{b} Tone")) as usize] = 0.0;
        v[id_of(&format!("{b} Gain")) as usize] = 0.0;
    }
    v
}

pub struct Rig {
    pub plugin: CatAPult,
    pub values: Vec<f32>,
    pub block: usize,
    pub transport: Transport,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        Self::at_rate(values, RATE)
    }

    pub fn at_rate(values: Vec<f32>, rate: f32) -> Self {
        let plugin = CatAPult::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            block: 256,
            transport: STOPPED,
        }
    }

    pub fn set(&mut self, name: &str, value: f32) {
        self.values[id_of(name) as usize] = value;
    }

    /// Runs `left`/`right` through the plugin in blocks of `self.block`.
    pub fn run(&mut self, left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let frames = left.len();
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        let mut pos = 0;
        while pos < frames {
            let n = self.block.min(frames - pos).clamp(1, 4096);
            let host = Host::from_values(&self.values, self.transport);
            self.plugin.process(
                &host,
                Audio {
                    in_left: &left[pos..pos + n],
                    in_right: &right[pos..pos + n],
                    out_left: &mut l[pos..pos + n],
                    out_right: &mut r[pos..pos + n],
                },
            );
            if let Some(q) = self.transport.position_quarters.as_mut() {
                *q += n as f64 / self.transport.samples_per_quarter;
            }
            pos += n;
        }
        assert!(
            l.iter().chain(&r).all(|s| s.is_finite()),
            "non-finite output"
        );
        (l, r)
    }

    /// Runs a mono signal into both channels and returns the left output.
    pub fn mono(&mut self, x: &[f32]) -> Vec<f32> {
        self.run(x, x).0
    }
}

pub fn sine(hz: f64, peak: f32, seconds: f32) -> Vec<f32> {
    let n = (seconds * RATE) as usize;
    (0..n)
        .map(|i| peak * (2.0 * std::f64::consts::PI * hz * i as f64 / RATE as f64).sin() as f32)
        .collect()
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

/// Pink-ish noise (−3 dB/octave, by summing octave-spaced one-poles) at `rms`.
pub fn pink(seed: u32, len: usize, rms: f32) -> Vec<f32> {
    let white = noise(seed, len);
    let mut states = [0.0f32; 10];
    let y: Vec<f32> = white
        .iter()
        .map(|&w| {
            let mut sum = 0.0;
            for (k, s) in states.iter_mut().enumerate() {
                let hz = 20.0 * 2f32.powi(k as i32);
                let a = 1.0 - (-2.0 * std::f32::consts::PI * hz / RATE).exp();
                *s += a * (w - *s);
                sum += *s * 2f32.powf(k as f32 / 2.0);
            }
            sum
        })
        .collect();
    let now = nxs_analysis::rms(&y);
    y.iter().map(|v| v * rms / now).collect()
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

pub fn target_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// Prints a budget line and keeps it in target/budgets/, so `make check` shows the
/// measured values even though cargo hides the output of passing tests.
pub fn report(budget: &str, lines: &[String]) {
    let text = lines.join(
        "
",
    );
    println!("{text}");
    let dir = target_dir().join("budgets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("cat-a-pult-{budget}.txt")),
        text + "
",
    )
    .unwrap();
}
