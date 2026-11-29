//! Drives the engine natively, the way the host does: params as plain values, note
//! events before a block, blocks of any size.

#![allow(dead_code)]

use nxs::{Audio, Host, Instrument, Plugin, State, Transport};
use nxs_nyan_vocalist::{NyanVocalist, params};
use std::path::PathBuf;

pub const RATE: f32 = 48000.0;
pub const C3: u8 = 48;
pub const C4: u8 = 60;
pub const C5: u8 = 72;
pub const C6: u8 = 84;

const STOPPED: Transport = Transport {
    tempo_bpm: 120.0,
    samples_per_quarter: 24000.0,
    position_quarters: None,
};

/// The defaults from plugin.json, as plain values by id (including the envelope).
pub fn defaults() -> Vec<f32> {
    let json = include_str!("../../plugin.json");
    let mut values = vec![0.0; NyanVocalist::NUM_PARAMS as usize];
    // A tiny reader for this file's own shape: `"id": N, ... "default": X`.
    for chunk in json.split("\"id\":").skip(1) {
        let id: usize = chunk.split(',').next().unwrap().trim().parse().unwrap();
        let default = chunk.split("\"default\":").nth(1).unwrap();
        let default: f32 = default
            .split([',', '}'])
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        values[id] = default;
    }
    // Envelope block: attack, decay, sustain, release, sync off.
    let env = params::ENVELOPE as usize;
    values[env..env + 5].copy_from_slice(&[0.03, 0.2, 0.9, 0.25, 0.0]);
    values
}

/// Settings for measurements: a perfectly periodic voice (no vibrato, jitter, shimmer
/// or breath), the soft clip out of the way, and a fast attack.
pub fn clean() -> Vec<f32> {
    let mut v = defaults();
    v[params::VIBRATO_DEPTH as usize] = 0.0;
    v[params::JITTER as usize] = 0.0;
    v[params::SHIMMER as usize] = 0.0;
    v[params::BREATH as usize] = 0.0;
    v[params::DRIVE as usize] = 0.0;
    v[params::LEVEL as usize] = -12.0;
    let env = params::ENVELOPE as usize;
    v[env] = 0.01;
    v
}

pub struct Rig {
    pub plugin: NyanVocalist,
    pub values: Vec<f32>,
    /// Block sizes to cycle through.
    pub blocks: Vec<usize>,
    next_block: usize,
}

impl Rig {
    pub fn new(values: Vec<f32>) -> Self {
        Self::at_rate(values, RATE)
    }

    pub fn at_rate(values: Vec<f32>, rate: f32) -> Self {
        let plugin = NyanVocalist::new(rate, &Host::from_values(&values, STOPPED));
        Self {
            plugin,
            values,
            blocks: vec![128],
            next_block: 0,
        }
    }

    pub fn set(&mut self, id: u32, value: f32) {
        self.values[id as usize] = value;
    }

    pub fn phoneme(&mut self, code: &str) {
        let index = [
            "AA", "EH", "EE", "OH", "OO", "AY", "OY", "MM", "NN", "ZZ", "VV",
        ]
        .iter()
        .position(|c| *c == code)
        .expect("phoneme code");
        self.set(params::PHONEME, index as f32);
    }

    pub fn state(&mut self, values: &[(&str, &str)]) {
        self.plugin.state_changed(&State::from_values(values));
    }

    pub fn on(&mut self, key: u8, velocity: u8) {
        self.plugin.note_on(key, velocity);
    }

    pub fn off(&mut self, key: u8) {
        self.plugin.note_off(key);
    }

    /// What the host does when the transport stops.
    pub fn plugin_reset(&mut self) {
        self.plugin.reset();
    }

    /// Renders `seconds` of audio (left channel; the plugin is mono).
    pub fn render(&mut self, seconds: f32) -> Vec<f32> {
        let frames = (seconds * RATE).round() as usize;
        self.render_frames(frames)
    }

    pub fn render_frames(&mut self, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames);
        let silence = vec![0.0; 4096];
        let (mut left, mut right) = (vec![0.0; 4096], vec![0.0; 4096]);
        while out.len() < frames {
            let n = self.blocks[self.next_block % self.blocks.len()].min(frames - out.len());
            self.next_block += 1;
            let host = Host::from_values(&self.values, STOPPED);
            left[..n].fill(f32::NAN);
            right[..n].fill(f32::NAN);
            self.plugin.process(
                &host,
                Audio {
                    in_left: &silence[..n],
                    in_right: &silence[..n],
                    out_left: &mut left[..n],
                    out_right: &mut right[..n],
                },
            );
            assert_eq!(
                &left[..n].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                &right[..n].iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                "mono"
            );
            out.extend_from_slice(&left[..n]);
        }
        out
    }
}

/// Where test renders go: target/nyan-vocalist/<name>.wav, for listening.
pub fn wav_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/nyan-vocalist")
        .join(format!("{name}.wav"))
}

pub fn save(name: &str, samples: &[f32]) {
    nxs_analysis::write_wav(wav_path(name), samples, RATE as u32).expect("write wav");
}

pub fn hz(key: u8) -> f64 {
    440.0 * 2f64.powf((key as f64 - 69.0) / 12.0)
}

// ---------- Measuring the tract ----------

use nxs_analysis::harmonics::partials;
use nxs_analysis::{Formant, FormantSettings, formants_of_partials};
use nxs_dsp::fft::fft;
use nxs_dsp::glottal::{GlottalTables, TABLE_LEN};
use nxs_nyan_vocalist::tract::{CONTROL_BLOCK, Tract, TractSetting};

/// Power of each harmonic of the glottal source alone (k = 1, 2, …), read from the
/// same band-limited tables the plugin plays at this pitch and Rd.
pub fn source_power(tables: &GlottalTables, f0: f64, rd: f32) -> Vec<f64> {
    let slot = tables.slot(f0 as f32, rd);
    let mut re: Vec<f64> = (0..TABLE_LEN)
        .map(|i| tables.read(&slot, i as f32 / TABLE_LEN as f32) as f64)
        .collect();
    let mut im = vec![0.0; TABLE_LEN];
    fft(&mut re, &mut im);
    (1..TABLE_LEN / 2)
        .map(|k| re[k] * re[k] + im[k] * im[k])
        .collect()
}

/// Formants of a rendered steady note with the known source divided out: the
/// harmonics then sample the tract's response alone, which an all-pole fit models
/// without the glottal spectrum's own peaks and dips getting in the way.
pub fn tract_formants_from_audio(
    steady: &[f32],
    tables: &GlottalTables,
    f0: f64,
    rd: f32,
) -> Vec<Formant> {
    let settings = FormantSettings {
        count: 5,
        max_formant: 6000.0,
        pre_emphasis: 0.0,
        ..Default::default()
    };
    tract_formants_with(steady, tables, f0, rd, settings)
}

pub fn tract_formants_with(
    steady: &[f32],
    tables: &GlottalTables,
    f0: f64,
    rd: f32,
    settings: FormantSettings,
) -> Vec<Formant> {
    let (f0, list) = partials(steady, RATE as f64, f0, settings.max_formant);
    let source = source_power(tables, f0, rd);
    let points: Vec<(f64, f64)> = list
        .iter()
        .enumerate()
        .filter(|(k, _)| source[*k] > 1e-12)
        .map(|(k, p)| (p.frequency, p.power / source[k]))
        .collect();
    formants_of_partials(&points, settings)
}

/// One resonance peak of a measured response.
#[derive(Clone, Copy, Debug)]
pub struct Peak {
    pub frequency: f64,
    /// Width between the −3 dB points, Hz.
    pub bandwidth: f64,
}

/// The magnitude response of the plugin's own tract filters held at `setting`, from
/// their impulse response: |H| in dB at 2^16 points over 0..fs/2.
pub fn tract_response_db(setting: &TractSetting) -> (Vec<f64>, f64) {
    let n = 1 << 17;
    let mut tract = Tract::default();
    let mut re = vec![0.0; n];
    for (i, y) in re.iter_mut().enumerate() {
        if i % CONTROL_BLOCK == 0 {
            tract.target(setting, RATE);
        }
        *y = tract.tick(if i == 0 { 1.0 } else { 0.0 }, 0.0, 0.0) as f64;
    }
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let db = (0..n / 2)
        .map(|k| 10.0 * (re[k] * re[k] + im[k] * im[k]).max(1e-30).log10())
        .collect();
    (db, RATE as f64 / n as f64)
}

/// The local maxima of a response between 80 Hz and `top`, with −3 dB bandwidths.
pub fn response_peaks(db: &[f64], hz_per_bin: f64, top: f64) -> Vec<Peak> {
    let mut peaks = Vec::new();
    let last = ((top / hz_per_bin) as usize).min(db.len() - 2);
    for k in ((80.0 / hz_per_bin) as usize).max(1)..last {
        if db[k] > db[k - 1] && db[k] >= db[k + 1] {
            let offset = 0.5 * (db[k - 1] - db[k + 1]) / (db[k - 1] - 2.0 * db[k] + db[k + 1]);
            let level = db[k] - 3.0;
            let (mut lo, mut hi) = (k, k);
            while lo > 0 && db[lo] > level {
                lo -= 1;
            }
            while hi < db.len() - 1 && db[hi] > level {
                hi += 1;
            }
            peaks.push(Peak {
                frequency: (k as f64 + offset) * hz_per_bin,
                bandwidth: (hi - lo) as f64 * hz_per_bin,
            });
        }
    }
    peaks
}

/// [`tract_formants_with`] at several band edges (5000, 5500, 6000 Hz), keeping the fit
/// whose resonances best reproduce the measured, source-divided harmonics: the least
/// mean squared log-spectral error, after the best overall gain. Model selection by
/// residual; the target table plays no part in it.
pub fn best_tract_formants(
    steady: &[f32],
    tables: &GlottalTables,
    f0: f64,
    rd: f32,
) -> Vec<Formant> {
    let (f0, list) = partials(steady, RATE as f64, f0, 6000.0);
    let source = source_power(tables, f0, rd);
    let measured: Vec<(f64, f64)> = list
        .iter()
        .enumerate()
        .filter(|(k, _)| source[*k] > 1e-12)
        .map(|(k, p)| (p.frequency, (p.power / source[k]).ln()))
        .collect();
    let error = |fit: &[Formant], top: f64| {
        let points: Vec<&(f64, f64)> = measured.iter().filter(|(f, _)| *f < top).collect();
        // Cascade of two-pole low-passes: |H|² = Π F⁴ / ((F² − f²)² + (B·f)²).
        let model = |f: f64| -> f64 {
            fit.iter()
                .map(|r| {
                    let (fr, b) = (r.frequency, r.bandwidth);
                    (fr.powi(4) / ((fr * fr - f * f).powi(2) + (b * f).powi(2))).ln()
                })
                .sum()
        };
        let residuals: Vec<f64> = points.iter().map(|(f, p)| p - model(*f)).collect();
        let mean = residuals.iter().sum::<f64>() / residuals.len() as f64;
        residuals.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / residuals.len() as f64
    };
    [5000.0, 5500.0, 6000.0]
        .into_iter()
        .map(|max_formant| {
            let settings = FormantSettings {
                count: 5,
                max_formant,
                pre_emphasis: 0.0,
                ..Default::default()
            };
            let fit = tract_formants_with(steady, tables, f0, rd, settings);
            let e = error(&fit, max_formant - 50.0);
            (fit, e)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(fit, _)| fit)
        .unwrap_or_default()
}
