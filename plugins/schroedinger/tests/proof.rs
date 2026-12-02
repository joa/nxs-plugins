//! Schrödinger's bursts against their thresholds (docs/schroedinger.md §8), natively:
//!
//! - stutter seams, tape edges and the way back to the input don't click (< 3 dB of
//!   transient excess, the repo's click threshold), on a sustained chord where any
//!   seam would show;
//! - a sprint keeps the mono sum within 1 dB (worst 25 ms window, `stereo.rs`);
//! - a tape stop follows its speed curve within 20 cents (the curve is still the
//!   assumed one: proof 2 against recorded stops stays open);
//! - switching Bypass in the middle of a burst doesn't click;
//! - with the same input, every seed and landing plans and plays the same burst twice.
//!
//! The analysers were judged on signals with known answers in their own tests
//! (`crates/analysis`). The signals here are synthetic, so they can live in the repo.

use nxs::{Audio, Host, Plugin, Transport};
use nxs_analysis::clicks::{high_band_frames, transient_excess_above};
use nxs_analysis::stereo::worst_window_loss;
use nxs_schroedinger::burst::{Engine, Palette, STOP_POWER};
use nxs_schroedinger::{Schroedinger, params};

const RATE: f32 = 48_000.0;
/// 120 BPM.
const SPQ: f64 = 24_000.0;
const CLICK_DB: f64 = 3.0;
/// Below this (dBFS of high-band power) nothing is audible: Cat-a-pult's floor.
const FLOOR_DBFS: f64 = -90.0;

fn only(stutter: bool, tape: bool, sprint: bool) -> Palette {
    Palette {
        stutter,
        tape,
        sprint,
        ..Palette::NONE
    }
}

/// A sustained chord (A minor, three partials each), the same in both channels.
fn chord(t: u64) -> [f32; 2] {
    let s = t as f64 / RATE as f64;
    let mut x = 0.0;
    for (f, a) in [
        (220.0, 0.2),
        (261.63, 0.15),
        (329.63, 0.15),
        (440.0, 0.08),
        (523.25, 0.05),
    ] {
        x += a * (2.0 * core::f64::consts::PI * f * s).sin();
    }
    [x as f32; 2]
}

/// Runs one burst of `palette` on `input`, landing on beat 0 after one second of
/// input, and returns the output (left, right) from the landing to 0.2 s after the
/// burst ends, and the burst's length in samples.
fn burst(
    palette: Palette,
    seed: u32,
    beat: i64,
    input: &dyn Fn(u64) -> [f32; 2],
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut e = Engine::new(RATE);
    let lead = RATE as u64;
    for t in 0..lead {
        e.tick(input(t), t);
    }
    e.land(beat, lead, SPQ, 4, seed, palette);
    let (mut l, mut r) = (vec![], vec![]);
    let mut t = lead;
    let mut k = beat;
    let mut end = None;
    while end.is_none_or(|e: u64| t < e + 9600) {
        if t > lead && (t - lead).is_multiple_of(SPQ as u64) {
            k += 1;
            e.beat(k, t);
            if e.kind().is_none() && end.is_none() {
                end = Some(t);
            }
        }
        let y = e.tick(input(t), t);
        l.push(y[0]);
        r.push(y[1]);
        t += 1;
        assert!(t < lead + 20 * SPQ as u64, "the burst never ended");
    }
    let len = (end.unwrap() - lead) as usize;
    (l, r, len)
}

/// The crusher's own reading on the chord, with no seam anywhere: its quantisation
/// noise comes and goes with the waveform, so the click analyser reads 4–6 dB on it
/// in steady state. A seam in a crushing burst is judged by what it adds to that.
fn crusher_baseline() -> f64 {
    let mut worst = f64::MIN;
    for hold in [4u64, 6, 8] {
        for bits in [5u32, 6, 8] {
            let levels = (1u32 << (bits - 1)) as f32;
            let y: Vec<f32> = (0..48_000u64)
                .map(|t| (chord(t / hold * hold)[0] * levels).round() / levels)
                .collect();
            worst = worst.max(worst_click(&y).0);
        }
    }
    worst
}

fn worst_click(y: &[f32]) -> (f64, f64) {
    let frames = high_band_frames(y, RATE as f64);
    // Every millisecond but the first and last 20 (the analyser's neighbours).
    let c = transient_excess_above(
        &frames,
        &[(0.02, y.len() as f64 / RATE as f64 - 0.02)],
        FLOOR_DBFS,
    );
    (c.excess_db, c.at)
}

#[test]
fn seams_and_edges_do_not_click_on_a_sustained_chord() {
    // The analyser on known answers first: the chord alone has no click, and the
    // chord with a 2 ms hole has a loud one.
    let mut y: Vec<f32> = (0..96_000u64).map(|t| chord(t)[0]).collect();
    assert!(worst_click(&y).0 < 0.0);
    y[48_000..48_096].fill(0.0);
    assert!(worst_click(&y).0 > 40.0);

    let mut worst = (f64::MIN, 0.0, String::new());
    let crushed = crusher_baseline();
    println!("the crusher's own reading, no seams: {crushed:.2} dB");
    for (name, palette) in [
        ("stutter", only(true, false, false)),
        ("tape", only(false, true, false)),
        (
            "crush",
            Palette {
                crush: true,
                ..Palette::NONE
            },
        ),
        (
            "flanger",
            Palette {
                flanger: true,
                ..Palette::NONE
            },
        ),
        (
            "chorus",
            Palette {
                chorus: true,
                ..Palette::NONE
            },
        ),
        (
            "gate",
            Palette {
                gate: true,
                ..Palette::NONE
            },
        ),
        (
            "crushed flanger",
            Palette {
                crush: true,
                flanger: true,
                ..Palette::NONE
            },
        ),
        (
            "all clean",
            Palette {
                crush: false,
                ..Palette::ALL
            },
        ),
        ("all", Palette::ALL),
    ] {
        // What the sound itself reads without a seam: 0 dB for clean kinds (the
        // chord alone reads below 0), the crusher's baseline for crushing ones.
        let own = if palette.crush { crushed.max(0.0) } else { 0.0 };
        for seed in 0..12 {
            for beat in [0, 4, 28] {
                let (l, _, _) = burst(palette, seed, beat, &chord);
                // From 20 ms before the landing (the lead's tail is not in `l`): the
                // first frames compare the landing with what follows it.
                let (db, at) = worst_click(&l);
                // What the seams add over the sound's own reading.
                let db = db - own;
                if db > worst.0 {
                    worst = (db, at, format!("{name} seed {seed} beat {beat}"));
                }
            }
        }
    }
    println!(
        "worst transient excess over the sound's own: {:.2} dB at {:.3} s ({})",
        worst.0, worst.1, worst.2
    );
    assert!(
        worst.0 < CLICK_DB,
        "{:.2} dB at {:.3} s ({})",
        worst.0,
        worst.1,
        worst.2
    );
}

#[test]
fn a_sprint_keeps_the_mono_sum_within_1_db() {
    // A centred sound: the mono sum can only lose level if panning takes it.
    let mut seed = 5u32;
    let mut noise = vec![[0.0f32; 2]; 0];
    for _ in 0..(20 * SPQ as usize) {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let x = (seed as f32 / u32::MAX as f32 - 0.5) * 0.5;
        noise.push([x, x]);
    }
    let n = noise.len() as u64;
    let input = |t: u64| noise[(t % n) as usize];
    let mut worst: f64 = 0.0;
    for s in 0..8 {
        let (l, r, len) = burst(only(false, false, true), s, 0, &input);
        let (loss, _) = worst_window_loss(&l[..len], &r[..len], RATE as f64, 0.025);
        worst = worst.max(loss);
    }
    println!("worst mono-sum loss in a sprint: {worst:.2} dB");
    assert!(worst < 1.0, "{worst:.2} dB");
}

#[test]
fn a_tape_stop_follows_its_speed_curve_within_20_cents() {
    // A 1 kHz tone; the stop's pitch at time τ should be 1 kHz · v(τ). Measured from
    // zero crossings (interpolated), while the speed is above 1/4 (below that a cycle
    // is too long to place well).
    fn tone(t: u64) -> [f32; 2] {
        let x = (2.0 * core::f64::consts::PI * 1000.0 * t as f64 / RATE as f64).sin() as f32 * 0.5;
        [x, x]
    }
    let tape = only(false, true, false);
    let mut worst: f64 = 0.0;
    let mut stops = 0;
    let mut measured_cycles = 0;
    for seed in 0..40 {
        let mut e = Engine::new(RATE);
        for t in 0..RATE as u64 {
            e.tick(tone(t), t);
        }
        let lead = RATE as u64;
        e.land(0, lead, SPQ, 4, seed, tape);
        if e.kind() != Some(nxs_schroedinger::burst::Kind::Stop) {
            continue;
        }
        stops += 1;
        let y: Vec<f32> = (lead..lead + 2 * SPQ as u64)
            .map(|t| e.tick(tone(t), t)[0])
            .collect();
        // The stop's length: where the output falls silent for good.
        let length = y.iter().rposition(|s| *s != 0.0).unwrap() as f64 + 1.0;
        let crossings: Vec<f64> = (1..y.len())
            .filter(|&i| y[i - 1] < 0.0 && y[i] >= 0.0)
            .map(|i| (i - 1) as f64 + y[i - 1] as f64 / (y[i - 1] - y[i]) as f64)
            .collect();
        for w in crossings.windows(2).skip(4) {
            let (a, b) = (w[0], w[1]);
            let tau = 0.5 * (a + b) / length;
            let v = (1.0 - tau).powf(STOP_POWER);
            if v < 0.25 {
                break;
            }
            let measured = RATE as f64 / (b - a);
            let cents = 1200.0 * (measured / (1000.0 * v)).log2();
            worst = worst.max(cents.abs());
            measured_cycles += 1;
        }
    }
    assert!(stops >= 3, "only {stops} stops among the seeds");
    assert!(
        measured_cycles > 100 * stops,
        "only {measured_cycles} cycles measured"
    );
    println!(
        "worst pitch error of a tape stop against its curve: {worst:.1} cents over {stops} stops"
    );
    assert!(worst < 20.0, "{worst:.1} cents");
}

#[test]
fn the_same_landing_plays_the_same_burst() {
    for seed in [0, 7, 42] {
        for beat in [0, 12, 64] {
            let a = burst(Palette::ALL, seed, beat, &chord);
            let b = burst(Palette::ALL, seed, beat, &chord);
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
        }
    }
}

/// The plugin with its defaults, Memory 4, playing `input` from position 0 at 120 BPM
/// in blocks of 128; `bypass_at` turns Bypass on at that sample.
fn play(input: &[[f32; 2]], bypass_at: Option<usize>) -> Vec<f32> {
    let mut values = vec![0.0f32; params::BYPASS as usize + 1];
    for (id, v) in [
        (params::APPETITE, 4.0),
        (params::MEMORY, 0.0),
        (params::BEATS_PER_BAR, 4.0),
        (params::TREATS, 1.0),
        (params::STUTTER, 1.0),
        (params::TAPE, 0.0),
        (params::SPRINT, 0.0),
        (params::MIX, 1.0),
    ] {
        values[id as usize] = v;
    }
    let transport = |at: usize| Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: SPQ,
        position_quarters: Some(at as f64 / SPQ),
    };
    let mut plugin = Schroedinger::new(RATE, &Host::from_values(&values, transport(0)));
    let mut out = vec![];
    let (mut ol, mut or) = (vec![0.0; 128], vec![0.0; 128]);
    for at in (0..input.len()).step_by(128) {
        let n = 128.min(input.len() - at);
        if bypass_at.is_some_and(|b| at >= b) {
            values[params::BYPASS as usize] = 1.0;
        }
        let l: Vec<f32> = input[at..at + n].iter().map(|s| s[0]).collect();
        let r: Vec<f32> = input[at..at + n].iter().map(|s| s[1]).collect();
        plugin.process(
            &Host::from_values(&values, transport(at)),
            Audio {
                in_left: &l,
                in_right: &r,
                out_left: &mut ol[..n],
                out_right: &mut or[..n],
            },
        );
        out.extend_from_slice(&ol[..n]);
    }
    out
}

#[test]
fn bypass_in_the_middle_of_a_burst_does_not_click() {
    // A quiet chord for 12 bars, then 18 dB louder: the cat bursts (a stutter) on
    // beat 52. Bypass goes on a quarter beat into the burst.
    let beat = SPQ as usize;
    let input: Vec<[f32; 2]> = (0..64 * beat)
        .map(|t| {
            let g = if t < 48 * beat { 0.125 } else { 1.0 };
            let c = chord(t as u64);
            [c[0] * g, c[1] * g]
        })
        .collect();
    let plain = play(&input, None);
    let landing = 52 * beat;
    assert_eq!(
        plain[..landing],
        input[..landing].iter().map(|s| s[0]).collect::<Vec<_>>()[..]
    );
    assert!(
        plain[landing..landing + 4 * beat]
            .iter()
            .zip(&input[landing..])
            .any(|(a, b)| *a != b[0]),
        "no burst"
    );
    let switch = landing + beat + beat / 4;
    let y = play(&input, Some(switch));
    let frames = high_band_frames(&y, RATE as f64);
    let s = switch as f64 / RATE as f64;
    let c = transient_excess_above(&frames, &[(s - 0.005, s + 0.03)], FLOOR_DBFS);
    println!("bypass mid-burst: {:.2} dB", c.excess_db);
    assert!(
        c.excess_db < CLICK_DB,
        "{:.2} dB at {:.3} s",
        c.excess_db,
        c.at
    );
}
