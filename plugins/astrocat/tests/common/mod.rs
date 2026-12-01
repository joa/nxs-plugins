//! Drives the engine natively, the way the host does: params as plain values, note
//! events before a block, blocks of any size. Params, defaults and presets all come
//! from `plugin.json`, the same file the packer and the UI read.

#![allow(dead_code)]

use nxs::{Audio, Host, Instrument, Plugin, Transport};
use nxs_astrocat::Astrocat;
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
    // One "envelope" block or a list under "envelopes".
    let blocks: Vec<Json> = match m.get("envelope") {
        Json::Null => m.get("envelopes").list().to_vec(),
        one => vec![one.clone()],
    };
    for env in &blocks {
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
        // As scripts/lfo.mjs reads them.
        let divisions = [
            "8/1", "4/1", "2/1", "1/1", "1/2D", "1/2", "1/4D", "1/4", "1/4T", "1/8D", "1/8",
            "1/8T", "1/16D", "1/16", "1/16T", "1/32",
        ];
        let rate_sync = match lfo.get("rateSync") {
            Json::Text(t) => divisions.iter().position(|d| d == t).unwrap() as f64,
            _ => 7.0,
        };
        let shapes = ["triangle", "sine", "square", "sawup", "sawdown", "s&h"];
        let shape = match lfo.get("shape") {
            Json::Text(t) => shapes
                .iter()
                .position(|n| *n == t.to_lowercase().replace(' ', ""))
                .unwrap() as f64,
            _ => 0.0,
        };
        let entries = [
            (
                "Rate",
                lfo.get("min").number(),
                lfo.get("max").number(),
                lfo.get("rate").number(),
            ),
            ("Sync", 0.0, 1.0, 0.0),
            ("Rate (sync)", 0.0, 15.0, rate_sync),
            ("Retrigger", 0.0, 1.0, 0.0),
            ("Shape", 0.0, 5.0, shape),
            ("Delay", 0.0, 10.0, 0.0),
            ("Fade In", 0.0, 10.0, 0.0),
            ("Phase", 0.0, 360.0, 0.0),
            ("Smooth", 0.0, 1.0, 0.0),
            ("Polarity", 0.0, 1.0, 0.0),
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
    let mut values = vec![0.0; Astrocat::NUM_PARAMS as usize];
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
    pub plugin: Astrocat,
    pub values: Vec<f32>,
    /// Block size for rendering.
    pub block: usize,
    /// When set, block sizes are drawn from 1..=4096 by this generator state instead.
    pub random: Option<u32>,
    pub rate: f32,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        Self::at_rate(values, RATE)
    }

    pub fn at_rate(values: Vec<f32>, rate: f32) -> Self {
        let plugin = Astrocat::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            block: 128,
            random: None,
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

    pub fn render(&mut self, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        self.render_frames((seconds * self.rate).round() as usize)
    }

    pub fn render_frames(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let silence = vec![0.0; 4096];
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        let mut pos = 0;
        while pos < frames {
            let size = match &mut self.random {
                Some(seed) => {
                    *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7fff_ffff;
                    1 + (*seed as usize % 4096)
                }
                None => self.block,
            };
            let n = size.min(frames - pos).clamp(1, 4096);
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

/// Writes a WAV for listening, under target/astrocat/.
pub fn save(name: &str, left: &[f32], right: &[f32]) {
    let path = target_dir().join("astrocat").join(format!("{name}.wav"));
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
    std::fs::write(dir.join(format!("astrocat-{budget}.txt")), text + "\n").unwrap();
}

/// A note in a score: (start seconds, key, velocity, length seconds).
pub type Note = (f32, u8, u8, f32);

/// Plays a score on `rig` for `seconds`: events land at block starts, exactly on
/// their sample, whatever block sizes the rig uses in between.
pub fn play_on(rig: &mut Rig, notes: &[Note], seconds: f32) -> (Vec<f32>, Vec<f32>) {
    let frames = (seconds * rig.rate).round() as usize;
    let mut events: Vec<(usize, u8, Option<u8>)> = Vec::new();
    for &(at, key, vel, len) in notes {
        events.push(((at * rig.rate).round() as usize, key, Some(vel)));
        events.push((((at + len) * rig.rate).round() as usize, key, None));
    }
    // Offs before ons at the same sample, so a repeated key retriggers.
    events.sort_by_key(|e| (e.0, e.2.is_some()));
    let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    let mut pos = 0;
    let mut next = 0;
    while pos < frames {
        while next < events.len() && events[next].0 <= pos {
            match events[next].2 {
                Some(v) => rig.on(events[next].1, v),
                None => rig.off(events[next].1),
            }
            next += 1;
        }
        let until = events
            .get(next)
            .map_or(frames, |e| e.0.min(frames))
            .max(pos + 1);
        let (a, b) = rig.render_frames(until - pos);
        l.extend(a);
        r.extend(b);
        pos = until;
    }
    assert_eq!(rig.plugin.guarded, 0, "the output guard had to step in");
    (l, r)
}

/// [`play_on`] on a fresh rig at 48 kHz in 128-sample blocks.
pub fn play(values: Vec<f32>, notes: &[Note], seconds: f32) -> (Vec<f32>, Vec<f32>) {
    play_on(&mut Rig::new(values), notes, seconds)
}

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

pub fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

pub fn peak(x: &[f32]) -> f64 {
    x.iter().fold(0.0_f64, |m, &s| m.max(s.abs() as f64))
}

/// The defaults with `changes` on top, by param name.
pub fn with(changes: &[(&str, f32)]) -> Vec<f32> {
    let mut v = defaults();
    for &(name, value) in changes {
        v[id_of(name) as usize] = value;
    }
    v
}

/// Every planet off.
pub const NO_PLANETS: [(&str, f32); 5] = [
    ("P1 Type", 0.0),
    ("P2 Type", 0.0),
    ("P3 Type", 0.0),
    ("P4 Type", 0.0),
    ("P5 Type", 0.0),
];
