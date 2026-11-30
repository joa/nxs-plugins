//! Drives Final Cat Pro natively, the way the host does: params as plain values from
//! plugin.json, stereo input, blocks of any size.

#![allow(dead_code)]

use nxs::{Audio, Host, Plugin, Transport};
use nxs_final_cat_pro::FinalCatPro;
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
    parse(include_str!("../../plugin.json"))
}

/// The defaults from plugin.json, as plain values by id.
pub fn defaults() -> Vec<f32> {
    let mut values = vec![0.0; FinalCatPro::NUM_PARAMS as usize];
    for p in manifest().get("params").list() {
        values[p.get("id").number() as usize] = p.get("default").number() as f32;
    }
    values
}

pub fn id_of(name: &str) -> u32 {
    manifest()
        .get("params")
        .list()
        .iter()
        .find(|p| p.get("name").text() == name)
        .map(|p| p.get("id").number() as u32)
        .unwrap_or_else(|| panic!("no param {name}"))
}

/// The index of a genre in the Genre param's choices.
pub fn genre(name: &str) -> f32 {
    let m = manifest();
    let p = m
        .get("params")
        .list()
        .iter()
        .find(|p| p.get("name").text() == "Genre")
        .unwrap();
    p.get("choices")
        .list()
        .iter()
        .position(|c| c.text() == name)
        .unwrap_or_else(|| panic!("no genre {name}")) as f32
}

/// Everything at rest: no matching, no colour, unity width, no limiting.
pub fn neutral() -> Vec<f32> {
    let mut v = defaults();
    for (name, value) in [
        ("Match Depth", 0.0),
        ("Glue", 0.0),
        ("Warmth", 0.0),
        ("Width", 1.0),
        ("Ceiling", 0.0),
    ] {
        v[id_of(name) as usize] = value;
    }
    v
}

pub struct Rig {
    pub plugin: FinalCatPro,
    pub values: Vec<f32>,
    pub block: usize,
    rate: f32,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        Self::at_rate(values, RATE)
    }

    pub fn at_rate(values: Vec<f32>, rate: f32) -> Self {
        let plugin = FinalCatPro::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            block: 256,
            rate,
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

    pub fn rate(&self) -> f32 {
        self.rate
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

/// Noise whose 1/3-octave spectrum follows `bands_db` (31 values, any level), by
/// shaping white noise in one long FFT: each bin is scaled so its band carries the
/// band's power. `rms` sets the level.
pub fn shaped_noise(seed: u32, len: usize, bands_db: &[f32], rate: f32, rms: f32) -> Vec<f32> {
    use nxs_dsp::fft::fft;
    use nxs_dsp::spectrum::band_centre;
    let n = len.next_power_of_two();
    let x = noise(seed, n);
    let mut re: Vec<f64> = x.iter().map(|&v| v as f64).collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let bin_hz = rate as f64 / n as f64;
    // Power per bin for each band: band power spread over its width.
    let gain = |hz: f64| -> f64 {
        if hz < 15.0 {
            return 0.0;
        }
        let b = ((3.0 * (hz / 1000.0).log2()).round() + 17.0).clamp(0.0, 30.0) as usize;
        let width = band_centre(b) * (2f64.powf(1.0 / 6.0) - 2f64.powf(-1.0 / 6.0));
        (10f64.powf(bands_db[b] as f64 / 10.0) / width).sqrt()
    };
    for k in 0..n {
        let hz = (k.min(n - k)) as f64 * bin_hz;
        let g = gain(hz);
        re[k] *= g;
        im[k] *= g;
    }
    // Inverse by the forward FFT of the conjugate.
    for v in im.iter_mut() {
        *v = -*v;
    }
    fft(&mut re, &mut im);
    let y: Vec<f64> = re[..len].iter().map(|v| v / n as f64).collect();
    let now = (y.iter().map(|v| v * v).sum::<f64>() / len as f64).sqrt();
    y.iter().map(|v| (v * rms as f64 / now) as f32).collect()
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
        dir.join(format!("final-cat-pro-{budget}.txt")),
        text + "
",
    )
    .unwrap();
}
