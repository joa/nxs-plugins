//! The three listening pairs (design §15), written as a small kit beside the local
//! excerpts (never into the repo):
//!
//!     cargo test --release -p nxs-floof --test listening -- --ignored
//!
//! writes `listening/index.html`, six 4-second clips (A and B per pair, in an order
//! kept in `key.txt`, not on the page) and nothing else. Each pair is matched in
//! loudness, so neither wins by being louder.

#[macro_use]
mod common;
use common::*;
use nxs_analysis::loudness::integrated;
use nxs_floof::engine::{Engine, Settings};
use nxs_floof::kernels::Fast;
use std::path::PathBuf;

fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("FLOOF_DATA") {
        return PathBuf::from(dir).join("..");
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    PathBuf::from(home).join("data").join("floof")
}

fn stem(role: &str) -> (Vec<f32>, Vec<f32>) {
    let bytes = std::fs::read(data_dir().join("stems").join(format!("{role}.f32")))
        .expect("the local excerpts (tools/floof/stems.py)");
    let x: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    (
        x.iter().step_by(2).copied().collect(),
        x.iter().skip(1).step_by(2).copied().collect(),
    )
}

/// The engine alone (wet, Mix 100 %), with Freeze switched on at `freeze_at` seconds.
fn engine(
    settings: Settings,
    l: &[f32],
    r: &[f32],
    freeze_at: Option<f64>,
) -> (Vec<f32>, Vec<f32>) {
    let mut e: Engine<Fast> = Engine::new(RATE, settings);
    let n = l.len() / 512 * 512;
    let (mut a, mut b) = (vec![0.0f32; n], vec![0.0f32; n]);
    for at in (0..n).step_by(512) {
        if let Some(t) = freeze_at
            && at >= samples(t)
        {
            e.set(Settings {
                freeze: true,
                ..settings
            });
        }
        e.process(
            [&l[at..at + 512], &r[at..at + 512]],
            [&mut a[at..at + 512], &mut b[at..at + 512]],
        );
    }
    (a, b)
}

/// The same magnitudes with a fresh random phase in every frame and bin: the
/// classic "random phase" freeze that pair 1 compares against.
fn random_phase(x: &[f32], seed: u32) -> Vec<f32> {
    use nxs_analysis::fft::fft;
    let (n, hop) = (2048usize, 512usize);
    let window: Vec<f64> = (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos())
        .collect();
    let mut y = vec![0.0f64; x.len() + n];
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state as f64 / 4_294_967_296.0 * 2.0 * std::f64::consts::PI
    };
    let mut start = 0;
    while start + n <= x.len() {
        let mut re: Vec<f64> = (0..n).map(|i| x[start + i] as f64 * window[i]).collect();
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        for k in 1..n / 2 {
            let m = re[k].hypot(im[k]);
            let p = next();
            re[k] = m * p.cos();
            im[k] = m * p.sin();
            re[n - k] = re[k];
            im[n - k] = -im[k];
        }
        // Inverse by the conjugate trick; Hann² at 4× overlap sums to 1.5.
        for v in im.iter_mut() {
            *v = -*v;
        }
        fft(&mut re, &mut im);
        for i in 0..n {
            y[start + i] += re[i] / n as f64 * window[i] / 1.5;
        }
        start += hop;
    }
    y[..x.len()].iter().map(|&v| v as f32).collect()
}

/// `seconds` from `from` (seconds), matched to −18 LUFS, with 20 ms fades.
fn clip(l: &[f32], r: &[f32], from: f64, seconds: f64) -> (Vec<f32>, Vec<f32>) {
    let (a, b) = (samples(from), samples(from + seconds));
    let lu = integrated(&l[a..b], &r[a..b], RATE);
    let g = 10f32.powf(((-18.0 - lu) / 20.0) as f32);
    let fade = samples(0.02);
    let shape = |x: &[f32]| -> Vec<f32> {
        let len = x.len();
        x.iter()
            .enumerate()
            .map(|(i, &v)| v * g * (i.min(len - 1 - i) as f32 / fade as f32).min(1.0))
            .collect()
    };
    (shape(&l[a..b]), shape(&r[a..b]))
}

fn wav(path: &PathBuf, l: &[f32], r: &[f32]) {
    let mut bytes = Vec::new();
    let data = (l.len() * 8) as u32;
    bytes.extend(b"RIFF");
    bytes.extend((36 + data).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(3u16.to_le_bytes()); // IEEE float
    bytes.extend(2u16.to_le_bytes());
    bytes.extend((RATE as u32).to_le_bytes());
    bytes.extend((RATE as u32 * 8).to_le_bytes());
    bytes.extend(8u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(data.to_le_bytes());
    for (a, b) in l.iter().zip(r) {
        bytes.extend(a.clamp(-1.0, 1.0).to_le_bytes());
        bytes.extend(b.clamp(-1.0, 1.0).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

#[test]
#[ignore]
fn write_the_listening_kit() {
    let dir = data_dir().join("listening");
    std::fs::create_dir_all(&dir).unwrap();
    let null = Settings::default();
    type Clip = (Vec<f32>, Vec<f32>);
    let mut pairs: Vec<(&str, &str, Clip, &str, Clip)> = Vec::new();

    // 1. Freeze phase scheme: the held vocal frozen at 2 s, measured phases against
    //    random phase (the same magnitudes).
    let (l, r) = stem("vocal");
    let (fl, fr) = engine(null, &l, &r, Some(2.0));
    let (rl, rr) = (random_phase(&fl, 1), random_phase(&fr, 2));
    pairs.push((
        "A held vocal, frozen. Which freeze do you prefer?",
        "measured phases (Floof)",
        clip(&fl, &fr, 3.0, 4.0),
        "random phase",
        clip(&rl, &rr, 3.0, 4.0),
    ));

    // 2. Transients: drums and a plucked melody together, Smear 4 s, Blur 0.3 s.
    let (dl, dr) = stem("drums");
    let (pl, pr) = stem("pluck");
    let n = dl.len().min(pl.len());
    let mix = |a: &[f32], b: &[f32]| -> Vec<f32> { (0..n).map(|i| 0.5 * (a[i] + b[i])).collect() };
    let (ml, mr) = (mix(&dl, &pl), mix(&dr, &pr));
    let smeared = Settings {
        smear: 4.0,
        blur: 0.3,
        ..null
    };
    let (kl, kr) = engine(smeared, &ml, &mr, None);
    let (sl, sr) = engine(
        Settings {
            keep_transients: false,
            ..smeared
        },
        &ml,
        &mr,
        None,
    );
    pairs.push((
        "Drums and a plucked melody, smeared. Which do you prefer as the default?",
        "Transients: Keep",
        clip(&kl, &kr, 3.0, 4.0),
        "Transients: Smear",
        clip(&sl, &sr, 3.0, 4.0),
    ));

    // 3. Shatter's distance: piano chords at 100 %, copies up to 2 or 5 semitones.
    let (l, r) = stem("piano");
    let shattered = |spread: f32| {
        engine(
            Settings {
                shatter: 1.0,
                smear: 2.0,
                spread_semitones: spread,
                ..null
            },
            &l,
            &r,
            None,
        )
    };
    let (al, ar) = shattered(2.0);
    let (bl, br) = shattered(5.0);
    pairs.push((
        "Piano chords, Shatter 100 %. Which do you prefer?",
        "copies up to 2 semitones",
        clip(&al, &ar, 3.0, 4.0),
        "copies up to 5 semitones",
        clip(&bl, &br, 3.0, 4.0),
    ));

    // A fixed, seeded order: which of each pair is A goes in key.txt only.
    let swap = [true, false, true];
    let mut key = String::new();
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>Floof: three pairs</title>\
         <style>body{font:16px system-ui;max-width:640px;margin:40px auto;background:#120f22;color:#f4efff}\
         section{margin:28px 0}audio{display:block;margin:6px 0}</style>\
         <h1>Floof: three pairs</h1><p>About 4 seconds each, matched in loudness. For each pair, \
         say A or B (or no preference).</p>",
    );
    for (i, (question, a_name, a, b_name, b)) in pairs.into_iter().enumerate() {
        let (first, second, first_name, second_name) = if swap[i] {
            (b, a, b_name, a_name)
        } else {
            (a, b, a_name, b_name)
        };
        wav(&dir.join(format!("p{}-a.wav", i + 1)), &first.0, &first.1);
        wav(&dir.join(format!("p{}-b.wav", i + 1)), &second.0, &second.1);
        key += &format!("pair {}: A = {first_name}, B = {second_name}\n", i + 1);
        html += &format!(
            "<section><h2>Pair {}</h2><p>{question}</p>A<audio controls src=p{}-a.wav></audio>B<audio controls src=p{}-b.wav></audio></section>",
            i + 1,
            i + 1,
            i + 1
        );
    }
    std::fs::write(dir.join("key.txt"), key).unwrap();
    std::fs::write(dir.join("index.html"), html).unwrap();
    let mut report = Report::new("listening");
    say!(report, "listening kit written (3 pairs)");
}
