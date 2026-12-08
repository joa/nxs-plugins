//! Drives Hot Tin Roof natively, the way the host does: params as plain values from
//! plugin.json (the envelope block expanded as the packer does), blocks of any size,
//! a transport that plays or stands still.

#![allow(dead_code)]

use nxs::{Audio, Host, Instrument, Plugin, Transport};
use nxs_hot_tin_roof::HotTinRoof;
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

/// The shared envelope's params, as `scripts/envelope.mjs` lays them out.
const ENVELOPE: [&str; 8] = [
    "Attack",
    "Decay",
    "Sustain",
    "Release",
    "Sync",
    "Attack (sync)",
    "Decay (sync)",
    "Release (sync)",
];

/// Every param at its default, indexed by id (the envelope's syncs left at 0: they
/// only count with Sync on).
pub fn defaults() -> Vec<f32> {
    let m = manifest();
    let mut v = vec![0.0; HotTinRoof::NUM_PARAMS as usize];
    for p in m.get("params").list() {
        v[p.get("id").number() as usize] = p.get("default").number() as f32;
    }
    let env = m.get("envelope");
    let base = env.get("base").number() as usize;
    for (i, key) in ["attack", "decay", "sustain", "release"].iter().enumerate() {
        v[base + i] = env.get(key).number() as f32;
    }
    v
}

pub fn id_of(name: &str) -> u32 {
    if let Some(i) = ENVELOPE.iter().position(|&e| e == name) {
        return manifest().get("envelope").get("base").number() as u32 + i as u32;
    }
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

/// The plugin with its params and a transport.
pub struct Rig {
    pub plugin: HotTinRoof,
    pub values: Vec<f32>,
    pub tempo: f64,
    /// Song position (quarters) while playing.
    pub position: Option<f64>,
    pub block: usize,
}

impl Rig {
    /// Defaults with these changes (choices by name, numbers as plain values).
    pub fn with(changes: &[(&str, Value)]) -> Self {
        let mut values = defaults();
        for (name, value) in changes {
            values[id_of(name) as usize] = value.plain(name);
        }
        let plugin = HotTinRoof::new(RATE, &Host::from_values(&values, transport(120.0, None)));
        Self {
            plugin,
            values,
            tempo: 120.0,
            position: None,
            block: 128,
        }
    }

    pub fn play(&mut self, at: f64) {
        self.position = Some(at);
    }

    pub fn note_on(&mut self, key: u8, velocity: u8) {
        self.plugin.note_on(key, velocity);
    }

    /// Renders `frames` samples (left channel; the plugin is mono in both).
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let silence = vec![0.0; 4096];
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        let mut pos = 0;
        while pos < frames {
            let n = self.block.min(frames - pos).clamp(1, 4096);
            let t = transport(self.tempo, self.position);
            let host = Host::from_values(&self.values, t);
            self.plugin.process(
                &host,
                Audio {
                    in_left: &silence[..n],
                    in_right: &silence[..n],
                    out_left: &mut l[pos..pos + n],
                    out_right: &mut r[pos..pos + n],
                },
            );
            if let Some(p) = &mut self.position {
                *p += n as f64 / t.samples_per_quarter;
            }
            pos += n;
        }
        assert!(l.iter().all(|s| s.is_finite()), "non-finite output");
        assert_eq!(l, r);
        l
    }
}

pub fn transport(tempo: f64, position: Option<f64>) -> Transport {
    Transport {
        tempo_bpm: tempo,
        samples_per_quarter: RATE as f64 * 60.0 / tempo,
        position_quarters: position,
    }
}

pub fn target_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// Prints a budget and keeps it in target/budgets/, so `make check` shows the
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
        dir.join(format!("hot-tin-roof-{budget}.txt")),
        text + "
",
    )
    .unwrap();
}
