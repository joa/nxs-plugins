//! Nine Lives against its thresholds (`docs/nine-lives.md`), natively:
//!
//! - every echo sits on the curve Feedback sets, ±1.5 LU (median ≤ 1), on a drum-like
//!   loop and a sung line, with every life at full Rebirth;
//! - with every life Clean, the plugin is a plain multi-tap delay: it nulls against a
//!   scalar f64 reference to −80 dB or deeper;
//! - a tempo change and a change of life don't click (< 3 dB of transient excess);
//! - Restart on a dense loop plays the echoes clean, and on a lone hit plays the lives;
//! - random automation at random block sizes stays finite and bounded.
//!
//! The signals are synthetic, so they can live in the repo.

use nxs::{Audio, Host, Plugin, Transport};
use nxs_analysis::clicks::{high_band_frames, transient_excess_above};
use nxs_analysis::echoes::{null_depth_db, window_loudness};
use nxs_nine_lives::{ECHOES, NineLives, params};

const RATE: f32 = 48_000.0;

fn defaults() -> Vec<f32> {
    let json: serde_like::Manifest = serde_like::read();
    json.defaults
}

/// A tiny reader for the defaults in plugin.json (no JSON crate in the workspace).
mod serde_like {
    pub struct Manifest {
        pub defaults: Vec<f32>,
    }
    pub fn read() -> Manifest {
        let text = include_str!("../plugin.json");
        let mut defaults = vec![0.0; nxs_nine_lives::params::BYPASS as usize + 1];
        for line in text.lines().filter(|l| l.contains("\"id\"")) {
            let field = |name: &str| -> f32 {
                let at = line.find(&format!("\"{name}\": ")).unwrap() + name.len() + 4;
                let rest = &line[at..];
                let end = rest.find([',', '}']).unwrap();
                rest[..end].trim().parse().unwrap()
            };
            defaults[field("id") as usize] = field("default");
        }
        Manifest { defaults }
    }
}

fn transport(tempo: f64) -> Transport {
    Transport {
        tempo_bpm: tempo,
        samples_per_quarter: RATE as f64 * 60.0 / tempo,
        position_quarters: Some(0.0),
    }
}

/// Renders `x` (mono, both channels) in blocks of `block`, with `values`; `each`
/// may change the values and tempo before every block (it gets the sample index).
fn render(
    plugin: &mut NineLives,
    values: &mut [f32],
    x: &[f32],
    block: usize,
    mut each: impl FnMut(usize, &mut [f32], &mut f64),
) -> (Vec<f32>, Vec<f32>) {
    let mut tempo = 120.0;
    let (mut l, mut r) = (vec![0.0; x.len()], vec![0.0; x.len()]);
    let mut at = 0;
    while at < x.len() {
        let n = block.min(x.len() - at);
        each(at, values, &mut tempo);
        let host = Host::from_values(values, transport(tempo));
        plugin.process(
            &host,
            Audio {
                in_left: &x[at..at + n],
                in_right: &x[at..at + n],
                out_left: &mut l[at..at + n],
                out_right: &mut r[at..at + n],
            },
        );
        at += n;
    }
    (l, r)
}

fn fresh(values: &[f32]) -> NineLives {
    NineLives::new(RATE, &Host::from_values(values, transport(120.0)))
}

struct Rand(u64);
impl Rand {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32) / (1u64 << 24) as f32
    }
}

/// A drum-like loop: a kick (a falling sine), a snare and hats (noise bursts), at
/// 120 BPM, 12 s.
fn drums() -> Vec<f32> {
    let mut rand = Rand(7);
    let n = 12 * RATE as usize;
    let sixteenth = (RATE * 0.125) as usize;
    (0..n)
        .map(|i| {
            let step = (i / sixteenth) % 16;
            let t = (i % sixteenth) as f32 / RATE;
            let noise = 2.0 * rand.next() - 1.0;
            let kick = if step.is_multiple_of(4) {
                0.6 * (core::f32::consts::TAU * (45.0 * t + 40.0 * (1.0 - (-t * 30.0).exp()))).sin()
                    * (-t * 12.0).exp()
            } else {
                0.0
            };
            let snare = if step == 4 || step == 12 {
                0.4 * noise * (-t * 25.0).exp()
            } else {
                0.0
            };
            let hat = 0.15 * noise * (-t * 120.0).exp();
            kick + snare + hat
        })
        .collect()
}

/// A sung line: a sawtooth with vibrato, phrases of 1.5 s and rests of 0.5 s, moving
/// between four notes, 12 s.
fn voice() -> Vec<f32> {
    let n = 12 * RATE as usize;
    let notes = [196.0f32, 220.0, 261.6, 246.9];
    let mut phase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE;
            let phrase = (t / 2.0) as usize;
            let within = t - 2.0 * phrase as f32;
            if within > 1.5 {
                return 0.0;
            }
            let f = notes[phrase % 4] * (1.0 + 0.01 * (core::f32::consts::TAU * 5.5 * t).sin());
            phase = (phase + f / RATE).fract();
            let env = (within / 0.05).min(1.0) * ((1.5 - within) / 0.1).min(1.0);
            0.3 * env * (2.0 * phase - 1.0)
        })
        .collect()
}

fn loudness(l: &[f32], r: &[f32]) -> f64 {
    window_loudness(l, r, RATE as f64, 0, l.len(), 1)[0]
}

#[test]
fn every_echo_sits_on_the_feedback_curve() {
    let mut report = String::new();
    let mut failures = Vec::new();
    for (name, x) in [("drums", drums()), ("voice", voice())] {
        let dry = loudness(&x, &x);
        let mut errors = Vec::new();
        for n in 0..ECHOES {
            let mut values = defaults();
            values[params::REBIRTH as usize] = 1.0;
            values[params::MIX as usize] = 1.0;
            let feedback = values[params::FEEDBACK as usize] as f64;
            let mut plugin = fresh(&values);
            plugin.solo(Some(n));
            let (l, r) = render(&mut plugin, &mut values, &x, 128, |_, _, _| {});
            let target = dry + 20.0 * feedback.log10() * (n + 1) as f64;
            errors.push(loudness(&l, &r) - target);
        }
        let mut sorted: Vec<f64> = errors.iter().map(|e| e.abs()).collect();
        sorted.sort_by(f64::total_cmp);
        let (worst, median) = (sorted[ECHOES - 1], sorted[ECHOES / 2]);
        report += &format!(
            "{name}: [{}] LU; worst {worst:.1}, median {median:.1}\n",
            errors
                .iter()
                .map(|e| format!("{e:+.1}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        if worst > 1.5 || median > 1.0 {
            failures.push(name);
        }
    }
    println!("{report}");
    assert!(failures.is_empty(), "{failures:?}\n{report}");
}

#[test]
fn all_clean_nulls_against_a_plain_multi_tap_delay() {
    let mut values = defaults();
    for n in 0..ECHOES {
        values[(params::ECHO + n as u32) as usize] = 0.0;
    }
    values[params::SYNC as usize] = 0.0;
    values[params::TIME as usize] = 0.1;
    let x = drums();
    let mut plugin = fresh(&values);
    let (l, _) = render(&mut plugin, &mut values, &x, 128, |_, _, _| {});
    // The reference, in f64: dry·d + Σ fbⁿ·x(t − n·T)·w.
    let mix = values[params::MIX as usize] as f64;
    let (d, w) = ((2.0 * (1.0 - mix)).min(1.0), (2.0 * mix).min(1.0));
    let fb = values[params::FEEDBACK as usize] as f64;
    let t = (0.1 * RATE) as usize;
    let reference: Vec<f32> = (0..x.len())
        .map(|i| {
            let mut y = x[i] as f64 * d;
            for n in 1..=ECHOES {
                if i >= n * t {
                    y += fb.powi(n as i32) * x[i - n * t] as f64 * w;
                }
            }
            y as f32
        })
        .collect();
    let depth = null_depth_db(&reference, &l);
    println!("null against the f64 reference: {depth:.1} dB");
    assert!(depth <= -80.0, "{depth:.1} dB");
}

fn sine(seconds: f32, hz: f32) -> Vec<f32> {
    (0..(seconds * RATE) as usize)
        .map(|i| 0.25 * (core::f32::consts::TAU * hz * i as f32 / RATE).sin())
        .collect()
}

/// The loudest 1 ms high band frame in `window` against its neighbours, with a
/// −90 dBFS floor (the protocol's click measure).
fn click_db(l: &[f32], window: (f64, f64)) -> f64 {
    transient_excess_above(&high_band_frames(l, RATE as f64), &[window], -90.0).excess_db
}

#[test]
fn a_tempo_change_does_not_click() {
    let mut values = defaults();
    for n in 0..ECHOES {
        values[(params::ECHO + n as u32) as usize] = 0.0;
    }
    values[params::MIX as usize] = 1.0;
    let x = sine(6.0, 1000.0);
    let mut plugin = fresh(&values);
    let at = 3 * RATE as usize;
    let (l, _) = render(&mut plugin, &mut values, &x, 128, |i, _, tempo| {
        if i >= at {
            *tempo = 140.0;
        }
    });
    let excess = click_db(&l, (2.995, 3.25));
    println!("tempo 120 → 140: {excess:+.1} dB");
    assert!(excess < 3.0, "{excess:+.1} dB");
}

#[test]
fn changing_a_life_does_not_click() {
    // Clean → Dark → Clean on echo 1, under a steady sine (Dark can only take high
    // band away, so any high-band burst would be the switch itself).
    let mut values = defaults();
    for n in 0..ECHOES {
        values[(params::ECHO + n as u32) as usize] = 0.0;
    }
    values[params::MIX as usize] = 1.0;
    values[params::REBIRTH as usize] = 1.0;
    let x = sine(6.0, 1000.0);
    let mut plugin = fresh(&values);
    let (a, b) = (2 * RATE as usize, 4 * RATE as usize);
    let (l, _) = render(&mut plugin, &mut values, &x, 128, |i, v, _| {
        v[params::ECHO as usize] = if (a..b).contains(&i) { 6.0 } else { 0.0 };
    });
    for at in [2.0, 4.0] {
        let excess = click_db(&l, (at - 0.005, at + 0.1));
        println!("life change at {at} s: {excess:+.1} dB");
        assert!(excess < 3.0, "at {at} s: {excess:+.1} dB");
    }
}

#[test]
fn feedback_mix_and_bypass_jumps_do_not_click() {
    // Each param jumps end to end and back, at 2 and 4 s, under a steady 1 kHz sine
    // with every echo clean (so the only high band can come from the jump).
    for (name, id, low, high) in [
        ("Feedback", params::FEEDBACK, 0.0, 0.95),
        ("Mix", params::MIX, 0.0, 1.0),
        ("Bypass", params::BYPASS, 0.0, 1.0),
    ] {
        let mut values = defaults();
        for n in 0..ECHOES {
            values[(params::ECHO + n as u32) as usize] = 0.0;
        }
        values[params::MIX as usize] = 0.5;
        values[id as usize] = low;
        let x = sine(6.0, 1000.0);
        let mut plugin = fresh(&values);
        let (a, b) = (2 * RATE as usize, 4 * RATE as usize);
        let (l, _) = render(&mut plugin, &mut values, &x, 128, |i, v, _| {
            v[id as usize] = if (a..b).contains(&i) { high } else { low };
        });
        for at in [2.0, 4.0] {
            let excess = click_db(&l, (at - 0.005, at + 0.1));
            println!("{name} jump at {at} s: {excess:+.1} dB");
            assert!(excess < 3.0, "{name} at {at} s: {excess:+.1} dB");
        }
    }
}

#[test]
fn restart_plays_dense_loops_clean_and_lone_hits_through_the_lives() {
    let render_with = |x: &[f32], restart: f32, path: Option<f32>| {
        let mut values = defaults();
        values[params::RESTART as usize] = restart;
        values[params::REBIRTH as usize] = 1.0;
        if let Some(kind) = path {
            for n in 0..ECHOES {
                values[(params::ECHO + n as u32) as usize] = kind;
            }
        }
        let mut plugin = fresh(&values);
        render(&mut plugin, &mut values, x, 128, |_, _, _| {}).0
    };
    // Dense: a hit every eighth (250 ms) is always newer than what any tap reads, so
    // every echo is clean: the journey nulls against the all-Clean path.
    let dense = drums();
    let skip = RATE as usize;
    let depth = null_depth_db(
        &render_with(&dense, 0.0, Some(0.0))[skip..],
        &render_with(&dense, 1.0, None)[skip..],
    );
    println!("dense, Restart on vs all Clean: {depth:.1} dB");
    assert!(depth < -30.0, "{depth:.1} dB");
    // A lone hit: nothing newer arrives, so Restart changes nothing.
    let mut lone = vec![0.0f32; 6 * RATE as usize];
    let mut rand = Rand(5);
    for (i, v) in lone[..480].iter_mut().enumerate() {
        *v = 0.5 * (2.0 * rand.next() - 1.0) * (-(i as f32) / 96.0).exp();
    }
    let on = render_with(&lone, 1.0, None);
    let off = render_with(&lone, 0.0, None);
    let first = on.iter().zip(&off).position(|(a, b)| a != b);
    assert!(
        on == off,
        "Restart changed a lone hit, first at sample {first:?}"
    );
}

#[test]
fn random_automation_at_random_block_sizes_stays_finite_and_bounded() {
    let mut values = defaults();
    let mut plugin = fresh(&values);
    let mut rand = Rand(99);
    let x = drums();
    let mut out = (Vec::new(), Vec::new());
    let mut at = 0;
    while at < x.len() {
        let n = 1 + (rand.next() * 4095.0) as usize;
        let n = n.min(x.len() - at);
        // Every param moves somewhere in its range (Bypass and Preset included).
        for (id, v) in values.iter_mut().enumerate() {
            if rand.next() < 0.3 {
                let r = rand.next();
                *v = match id as u32 {
                    params::TIME => 0.05 + 1.95 * r,
                    params::TIME_SYNC => (r * 12.0).round(),
                    params::FEEDBACK => 0.95 * r,
                    params::OUTPUT => -24.0 + 36.0 * r,
                    id if (params::ECHO..params::ECHO + 9).contains(&id) => (r * 8.0).round(),
                    params::VOWEL => (r * 4.0).round(),
                    params::WHISKER_NOTE => (r * 11.0).round(),
                    params::PRESET => (r * 6.0).round(),
                    _ => r.round(),
                };
            }
        }
        let tempo = 60.0 + 140.0 * rand.next() as f64;
        let host = Host::from_values(&values, transport(tempo));
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        plugin.process(
            &host,
            Audio {
                in_left: &x[at..at + n],
                in_right: &x[at..at + n],
                out_left: &mut l,
                out_right: &mut r,
            },
        );
        out.0.extend(l);
        out.1.extend(r);
        at += n;
    }
    let peak = out.0.iter().chain(&out.1).fold(0.0f32, |m, v| {
        assert!(v.is_finite());
        m.max(v.abs())
    });
    println!("random automation: peak {:.1} dBFS", 20.0 * peak.log10());
    // Output +12 dB on a full mix of nine echoes: bounded, if loud.
    assert!(peak < 64.0, "{peak}");
}

#[test]
fn the_default_journey_survives_a_mono_sum() {
    use nxs_analysis::stereo::{band_mono_loss, mono_loss_db};
    let mut values = defaults();
    values[params::MIX as usize] = 1.0;
    values[params::REBIRTH as usize] = 1.0;
    let mut plugin = fresh(&values);
    let (l, r) = render(&mut plugin, &mut values, &drums(), 128, |_, _, _| {});
    let broadband = mono_loss_db(&l, &r);
    let worst_band = band_mono_loss(&l, &r, RATE as f64, 40.0, 16_000.0)
        .iter()
        .fold(0.0f64, |w, b| w.max(b.1));
    println!("mono loss: broadband {broadband:.2} dB, worst band {worst_band:.2} dB");
    assert!(broadband < 3.0 && worst_band < 6.0);
}

#[test]
fn random_automation_at_every_rate_stays_finite_and_under_6_dbfs() {
    // 2 seeds × 4 rates × 20 s (2 s in debug). Output stays at 0 dB, so the bound is the plugin's
    // own: input peaks under 0 dBFS, output under +6 dBFS.
    let x0 = drums();
    let peak_in = x0.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for seed in [1u64, 2] {
        for rate in [44_100.0f32, 48_000.0, 96_000.0, 192_000.0] {
            // 20 s each in release (the figures in the doc); a debug build (make check)
            // runs 2 s, or it takes minutes.
            let seconds = if cfg!(debug_assertions) { 2.0 } else { 20.0 };
            let n = (seconds * rate) as usize;
            let x: Vec<f32> = (0..n).map(|i| x0[i % x0.len()] / peak_in * 0.99).collect();
            let mut values = defaults();
            let host = Host::from_values(&values, transport(120.0));
            let mut plugin = NineLives::new(rate, &host);
            let mut rand = Rand(seed);
            let mut peak = 0.0f32;
            let mut at = 0;
            while at < n {
                let len = (1 + (rand.next() * 4095.0) as usize).min(n - at);
                for (id, v) in values.iter_mut().enumerate() {
                    if id as u32 != params::OUTPUT && rand.next() < 0.2 {
                        let r = rand.next();
                        *v = match id as u32 {
                            params::TIME => 0.05 + 1.95 * r,
                            params::TIME_SYNC => (r * 12.0).round(),
                            params::FEEDBACK => 0.95 * r,
                            id if (params::ECHO..params::ECHO + 9).contains(&id) => {
                                (r * 8.0).round()
                            }
                            params::VOWEL => (r * 4.0).round(),
                            params::WHISKER_NOTE => (r * 11.0).round(),
                            params::PRESET => (r * 6.0).round(),
                            _ => r.round(),
                        };
                    }
                }
                let tempo = 60.0 + 140.0 * rand.next() as f64;
                let t = Transport {
                    tempo_bpm: tempo,
                    samples_per_quarter: rate as f64 * 60.0 / tempo,
                    position_quarters: Some(0.0),
                };
                let host = Host::from_values(&values, t);
                let (mut l, mut r) = (vec![0.0; len], vec![0.0; len]);
                plugin.process(
                    &host,
                    Audio {
                        in_left: &x[at..at + len],
                        in_right: &x[at..at + len],
                        out_left: &mut l,
                        out_right: &mut r,
                    },
                );
                for v in l.iter().chain(&r) {
                    assert!(v.is_finite(), "seed {seed}, {rate} Hz");
                    peak = peak.max(v.abs());
                }
                at += len;
            }
            let db = 20.0 * peak.log10();
            println!("seed {seed}, {rate} Hz: peak {db:+.1} dBFS");
            assert!(db < 6.0, "seed {seed}, {rate} Hz: {db:+.1} dBFS");
        }
    }
}
