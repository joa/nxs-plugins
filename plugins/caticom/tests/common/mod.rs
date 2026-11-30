//! Drives the engine natively, the way the host does: params as plain values, note
//! events before a block, blocks of any size. Params, defaults and presets all come
//! from `plugin.json`, the same file the packer and the UI read.

#![allow(dead_code)]

use nxs::{Audio, Host, Instrument, Plugin, State, Transport};
use nxs_caticom::Caticom;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const RATE: f32 = 48000.0;

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

// ---------- plugin.json ----------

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
    parse(include_str!("../../plugin.json"))
}

/// Every param as the host sees it: plugin.json's own plus the envelope block, by id,
/// as (name, min, max, default).
pub fn param_specs() -> BTreeMap<u32, (String, f64, f64, f64)> {
    let m = manifest();
    let mut specs = BTreeMap::new();
    for p in m.get("params").list() {
        specs.insert(
            p.get("id").number() as u32,
            (
                p.get("name").text().to_string(),
                p.get("min").number(),
                p.get("max").number(),
                p.get("default").number(),
            ),
        );
    }
    // The envelope blocks, as scripts/envelope.mjs expands them (every field is given
    // in plugin.json, so nothing falls back to the packer's defaults).
    for env in m.get("envelopes").list() {
        let base = env.get("base").number() as u32;
        let prefix = match env.get("prefix") {
            Json::Text(p) => p.clone(),
            _ => String::new(),
        };
        let division = |label: &str| {
            let list = [
                "0", "1/64", "1/32", "1/16T", "1/16", "1/16D", "1/8T", "1/8", "1/8D", "1/4T",
                "1/4", "1/4D", "1/2", "1/2D", "1/1", "2/1", "4/1",
            ];
            list.iter().position(|l| *l == label).unwrap() as f64
        };
        let entries = [
            ("Attack", 0.001, 10.0, env.get("attack").number()),
            ("Decay", 0.001, 10.0, env.get("decay").number()),
            ("Sustain", 0.0, 1.0, env.get("sustain").number()),
            ("Release", 0.001, 20.0, env.get("release").number()),
            ("Sync", 0.0, 1.0, 0.0),
            (
                "Attack (sync)",
                0.0,
                16.0,
                division(env.get("attackSync").text()),
            ),
            (
                "Decay (sync)",
                0.0,
                16.0,
                division(env.get("decaySync").text()),
            ),
            (
                "Release (sync)",
                0.0,
                16.0,
                division(env.get("releaseSync").text()),
            ),
        ];
        for (i, (name, min, max, default)) in entries.into_iter().enumerate() {
            specs.insert(
                base + i as u32,
                (format!("{prefix}{name}"), min, max, default),
            );
        }
        if matches!(env.get("loop"), Json::Bool(true)) {
            specs.insert(base + 8, (format!("{prefix}Loop"), 0.0, 1.0, 0.0));
        }
    }
    // The LFO blocks, as scripts/lfo.mjs expands them (Rate (sync) defaults to "1/4",
    // index 7 of its note lengths).
    for lfo in m.get("lfos").list() {
        let base = lfo.get("base").number() as u32;
        let prefix = match lfo.get("prefix") {
            Json::Text(p) => p.clone(),
            _ => "LFO ".to_string(),
        };
        // Defaults as scripts/lfo.mjs fills them in.
        let shapes = ["triangle", "sine", "square", "sawup", "sawdown", "sh"];
        let plain = |t: &str| {
            t.to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase())
                .collect::<String>()
        };
        let shape = match lfo.get("shape") {
            Json::Text(t) => shapes.iter().position(|s| *s == plain(t)).unwrap() as f64,
            _ => 0.0,
        };
        let divisions = [
            "8/1", "4/1", "2/1", "1/1", "1/2D", "1/2", "1/4D", "1/4", "1/4T", "1/8D", "1/8",
            "1/8T", "1/16D", "1/16", "1/16T", "1/32",
        ];
        let sync = match lfo.get("rateSync") {
            Json::Text(t) => divisions.iter().position(|d| d == t).unwrap() as f64,
            _ => 7.0,
        };
        let or = |key: &str, fallback: f64| match lfo.get(key) {
            Json::Null => fallback,
            v => v.number(),
        };
        let entries = [
            (
                "Rate",
                lfo.get("min").number(),
                lfo.get("max").number(),
                lfo.get("rate").number(),
            ),
            ("Sync", 0.0, 1.0, 0.0),
            ("Rate (sync)", 0.0, 15.0, sync),
            ("Retrigger", 0.0, 1.0, or("retrigger", 0.0)),
            ("Shape", 0.0, 5.0, shape),
            ("Delay", 0.0, 10.0, or("delay", 0.0)),
            ("Fade In", 0.0, 10.0, or("fade", 0.0)),
            ("Phase", 0.0, 360.0, or("phase", 0.0)),
            ("Smooth", 0.0, 1.0, or("smooth", 0.0)),
            ("Polarity", 0.0, 1.0, or("unipolar", 0.0)),
        ];
        for (i, (name, min, max, default)) in entries.into_iter().enumerate() {
            specs.insert(
                base + i as u32,
                (format!("{prefix}{name}"), min, max, default),
            );
        }
    }
    specs
}

/// The defaults from plugin.json, as plain values by id.
pub fn defaults() -> Vec<f32> {
    let specs = param_specs();
    let mut values = vec![0.0; Caticom::NUM_PARAMS as usize];
    for (id, (_, _, _, default)) in specs {
        values[id as usize] = default as f32;
    }
    values
}

pub fn id_of(name: &str) -> u32 {
    *param_specs()
        .iter()
        .find(|(_, s)| s.0 == name)
        .unwrap_or_else(|| panic!("no param {name}"))
        .0
}

/// A preset from plugin.json: the defaults with the preset's values on top, exactly as
/// the UI applies it.
pub fn preset(name: &str) -> Vec<f32> {
    let m = manifest();
    let p = m
        .get("presets")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .unwrap_or_else(|| panic!("no preset {name}"));
    let mut values = defaults();
    for (param, value) in p.get("values").entries() {
        values[id_of(param) as usize] = value.number() as f32;
    }
    values
}

/// A preset's macro texts (vol, arp, pitch, duty).
pub fn preset_macros(name: &str) -> [String; 4] {
    let m = manifest();
    let p = m
        .get("presets")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .unwrap_or_else(|| panic!("no preset {name}"))
        .get("macros")
        .clone();
    ["vol", "arp", "pitch", "duty"].map(|k| p.get(k).text().to_string())
}

pub fn preset_names() -> Vec<String> {
    manifest()
        .get("presets")
        .list()
        .iter()
        .map(|p| p.get("name").text().to_string())
        .collect()
}

// ---------- The rig ----------

pub struct Rig {
    pub plugin: Caticom,
    pub values: Vec<f32>,
    /// Block size for rendering.
    pub block: usize,
    rate: f32,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        Self::at_rate(values, RATE)
    }

    pub fn at_rate(values: Vec<f32>, rate: f32) -> Self {
        let plugin = Caticom::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            block: 128,
            rate,
        }
    }

    pub fn set(&mut self, name: &str, value: f32) {
        self.values[id_of(name) as usize] = value;
    }

    pub fn on(&mut self, key: u8, velocity: u8) {
        self.plugin.note_on(key, velocity);
    }

    pub fn off(&mut self, key: u8) {
        self.plugin.note_off(key);
    }

    pub fn reset(&mut self) {
        self.plugin.reset();
    }

    /// Delivers custom state, as the host does between blocks.
    pub fn state(&mut self, values: &[(&str, &str)]) {
        self.plugin.state_changed(&State::from_values(values));
    }

    pub fn render(&mut self, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        self.render_frames((seconds * self.rate).round() as usize)
    }

    pub fn render_frames(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let silence = vec![0.0; 4096];
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        let mut pos = 0;
        while pos < frames {
            let n = self.block.min(frames - pos).clamp(1, 4096);
            let host = Host::from_values(&self.values, STOPPED);
            self.plugin.process(
                &host,
                Audio {
                    in_left: &silence[..n],
                    in_right: &silence[..n],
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
}

pub fn hz(key: u8) -> f64 {
    440.0 * 2f64.powf((key as f64 - 69.0) / 12.0)
}

/// Writes a WAV for listening, under target/caticom/.
pub fn save(name: &str, left: &[f32], right: &[f32]) {
    let path = target_dir().join("caticom").join(format!("{name}.wav"));
    nxs_analysis::write_wav_stereo(path, left, right, RATE as u32).unwrap();
}

pub fn target_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target")
}

/// Prints a budget line and keeps it in target/budgets/, so `make check` can show the
/// measured values even though cargo hides the output of passing tests.
pub fn report(budget: &str, lines: &[String]) {
    let text = lines.join("\n");
    println!("{text}");
    let dir = target_dir().join("budgets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("caticom-{budget}.txt")), text + "\n").unwrap();
}
