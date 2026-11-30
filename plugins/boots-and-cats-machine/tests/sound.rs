//! Measured claims about the sound, each against a stated threshold. Every analyser
//! used here is first checked on a signal with a known answer (in `nxs-analysis`, or
//! below where the check is specific to this plugin). Thresholds and their sources:
//! `docs/boots-and-cats-machine.md`. Results are written to target/budgets/.

use std::fmt::Write as _;
use std::fs;

use nxs_analysis::clicks::high_band_frames;
use nxs_analysis::spectral::{centroid, crossing_frequency, peak, share_above};
use nxs_analysis::{off_grid, power_db, saw_partials};
use nxs_boots_and_cats_machine::and::{And, AndSettings, OSCILLATORS};
use nxs_boots_and_cats_machine::boots::{Boots, BootsSettings};
use nxs_boots_and_cats_machine::cats::{Cats, CatsSettings};
use nxs_boots_and_cats_machine::parts::{Drum, Voice};
use nxs_dsp::{Adsr, AdsrSettings};

const RATE: f32 = 48000.0;

fn report(name: &str, text: &str) {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/budgets");
    fs::create_dir_all(dir).unwrap();
    fs::write(format!("{dir}/boots-and-cats-{name}.txt"), text).unwrap();
    print!("{text}");
}

/// One hit of a voice, `seconds` long.
fn hit<V: Voice + Default>(settings: &V::Settings, seconds: f32) -> Vec<f32> {
    let mut voice = V::default();
    voice.start(settings, RATE);
    (0..(seconds * RATE) as usize)
        .map(|_| voice.tick())
        .collect()
}

fn kick(morph: f32, pitch: f32) -> BootsSettings {
    BootsSettings {
        morph,
        pitch,
        boom: 2.0,
        punch: 0.0,
    }
}

// ---------- Kick pitch ----------

/// The analyser first: on a synthetic kick with the same sweep shape but known
/// numbers (end 52.5 Hz), the late-window reading is the end pitch.
#[test]
fn the_crossing_analyser_reads_the_end_of_a_known_sweep() {
    let (end, start, tau) = (52.5_f64, 210.0_f64, 0.0067_f64);
    let mut phase = 0.0_f64;
    let x: Vec<f32> = (0..48000)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            phase += (end + (start - end) * (-t / tau).exp()) / RATE as f64;
            (2.0 * std::f64::consts::PI * phase).sin() as f32
        })
        .collect();
    let measured = crossing_frequency(&x[7200..28800], RATE as f64);
    assert!((measured - end).abs() < 0.02, "{measured}");
}

/// Threshold (from the brief): the trajectory ends within ±1 Hz of the set pitch.
#[test]
fn kick_pitch_ends_within_1_hz_of_the_knob() {
    let mut text =
        String::from("Kick pitch, machine end (threshold: |end − Pitch| < 1 Hz, 150..600 ms)\n");
    let mut worst = 0.0_f64;
    for pitch in [30.0, 45.0, 60.0, 90.0] {
        // The sweep as the voice sets it (its instantaneous frequency), then the end
        // as measured from the audio.
        let mut voice = Boots::default();
        voice.start(&kick(1.0, pitch), RATE);
        let mut x = Vec::new();
        let mut trajectory = Vec::new();
        for i in 0..(0.8 * RATE) as usize {
            if [0, 240, 480, 960, 1920].contains(&i) {
                trajectory.push(format!(
                    "{:.0} ms {:.1} Hz",
                    i as f32 / 48.0,
                    voice.frequency()
                ));
            }
            x.push(voice.tick());
        }
        let end = crossing_frequency(
            &x[(0.15 * RATE) as usize..(0.6 * RATE) as usize],
            RATE as f64,
        );
        worst = worst.max((end - pitch as f64).abs());
        writeln!(
            text,
            "  Pitch {pitch:>4} Hz: {}; measured end {end:7.3} Hz (error {:+.3} Hz)",
            trajectory.join(", "),
            end - pitch as f64
        )
        .unwrap();
    }
    report("kick-pitch", &text);
    assert!(worst < 1.0, "worst error {worst} Hz");
}

// ---------- Hat aliasing ----------

/// Threshold (from the brief): the machine hat aliases below −60 dB at 48 kHz. Measured
/// as all off-grid power in 20 Hz..20 kHz (anything that is not a harmonic of one of
/// the six oscillators) relative to the hat's own power, on the held hat (cluster and
/// filters, no decay, so the spectrum has lines and nothing else), at every Tone.
/// `off_grid` itself is validated in nxs-analysis; MinBLEP's square in nxs-dsp.
#[test]
fn machine_hat_aliasing_is_below_minus_60_db() {
    let mut text = String::from(
        "Machine hat aliasing (threshold: off-grid power < −60 dB re the hat, 20 Hz..20 kHz)\n",
    );
    let mut worst = f64::NEG_INFINITY;
    for rate in [44100.0_f32, 48000.0] {
        for tone in [0.0, 0.5, 1.0] {
            let mut hat = And::default();
            hat.tune(tone, rate);
            for _ in 0..4800 {
                hat.held();
            }
            let x: Vec<f32> = (0..1 << 16).map(|_| hat.held()).collect();
            let level =
                power_db(x.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / x.len() as f64 * 2.0);
            let partials = saw_partials(&OSCILLATORS.map(|f| f as f64), rate as f64 / 2.0);
            let off = off_grid(&x, rate as f64, &partials, (20.0, 20000.0));
            let relative = off.total_dbfs - level;
            worst = worst.max(relative);
            writeln!(
                text,
                "  {rate} Hz, Tone {tone}: off-grid {relative:6.1} dB re hat (loudest single {:6.1} dB at {:.0} Hz)",
                off.worst_dbfs - level,
                off.worst_hz
            )
            .unwrap();
        }
    }
    report("hat-aliasing", &text);
    assert!(worst < -60.0, "worst {worst} dB");
}

// ---------- Clicks ----------

/// The shape envelope as a drum uses it by default: transparent.
fn open_shape() -> Adsr {
    Adsr::new(
        AdsrSettings {
            attack: 0.001,
            decay: 0.5,
            sustain: 1.0,
            release: 20.0,
            looping: false,
        },
        RATE,
    )
}

/// Renders a drum with hits at the given times (seconds).
fn drum<V: Voice + Default>(hits: &[(f32, V::Settings)], seconds: f32, hard_cut: bool) -> Vec<f32> {
    let adsr = open_shape();
    let mut d = Drum::<V>::new(RATE);
    let mut out = Vec::new();
    let mut next = 0;
    for i in 0..(seconds * RATE) as usize {
        while next < hits.len() && (hits[next].0 * RATE) as usize == i {
            if hard_cut {
                d.reset(); // the old hit stops dead: what a click looks like
            }
            d.hit(&hits[next].1, 1.0, None, RATE);
            next += 1;
        }
        out.push(d.tick(&adsr));
    }
    out
}

/// High-band (above 8 kHz) energy in the 1 ms frames around `at`, compared between a
/// render and a reference without the switch (each hit rendered alone and summed): how
/// many dB the switch adds. A click is broadband, so it shows up here.
fn switch_excess(render: &[f32], reference: &[f32], at: f32) -> f64 {
    let a = high_band_frames(render, RATE as f64);
    let b = high_band_frames(reference, RATE as f64);
    let ms = (at * 1000.0) as usize;
    let window = ms.saturating_sub(1)..(ms + 6).min(a.len());
    let peak = |f: &[f64]| window.clone().map(|i| f[i]).fold(1e-30, f64::max);
    power_db(peak(&a) / peak(&b))
}

fn summed<V: Voice + Default>(hits: &[(f32, V::Settings)], seconds: f32) -> Vec<f32> {
    let mut sum = vec![0.0; (seconds * RATE) as usize];
    for h in hits {
        let one = drum::<V>(&[*h], seconds, false);
        for (s, x) in sum.iter_mut().zip(one) {
            *s += x;
        }
    }
    sum
}

/// Threshold: a retrigger, a choke or a steal adds no more than 1 dB of high-band
/// energy over the same hits without the switch. The detector is validated first: a
/// hard cut (the old hit stopped dead) must stand out by more than 10 dB.
#[test]
fn no_clicks_on_retrigger_choke_or_steal() {
    let mut text = String::from(
        "Clicks (threshold: switch adds < 1 dB of >8 kHz energy; detector must see a hard cut > 10 dB)\n",
    );
    let mut failures = Vec::new();

    // A machine kick retriggered 120 ms in, while its body still rings at full swing.
    let k = BootsSettings {
        morph: 1.0,
        pitch: 45.0,
        boom: 1.0,
        punch: 0.0,
    };
    let hits = [(0.0, k), (0.1203, k)];
    let reference = summed::<Boots>(&hits, 0.4);
    let hard = switch_excess(&drum::<Boots>(&hits, 0.4, true), &reference, 0.1203);
    let soft = switch_excess(&drum::<Boots>(&hits, 0.4, false), &reference, 0.1203);
    writeln!(
        text,
        "  kick retrigger: {soft:+.2} dB (hard cut, the detector check: {hard:+.1} dB)"
    )
    .unwrap();
    if hard < 10.0 {
        failures.push(format!("detector missed a hard cut ({hard:.1} dB)"));
    }
    if soft > 1.0 {
        failures.push(format!("kick retrigger {soft:.2} dB"));
    }

    // Mouth kick (a low puff) retriggered: same test.
    let m = BootsSettings { morph: 0.0, ..k };
    let hits = [(0.0, m), (0.0503, m)];
    let soft = switch_excess(
        &drum::<Boots>(&hits, 0.3, false),
        &summed::<Boots>(&hits, 0.3),
        0.0503,
    );
    writeln!(text, "  mouth kick retrigger: {soft:+.2} dB").unwrap();
    if soft > 1.0 {
        failures.push(format!("mouth kick retrigger {soft:.2} dB"));
    }

    // A closed hat choking an open one, at both ends.
    for morph in [1.0, 0.0] {
        let open = AndSettings {
            morph,
            tone: 0.5,
            decay: 0.05,
            open: true,
        };
        let closed = AndSettings {
            open: false,
            ..open
        };
        let hits = [(0.0, open), (0.1007, closed)];
        let soft = switch_excess(
            &drum::<And>(&hits, 0.4, false),
            &summed::<And>(&hits, 0.4),
            0.1007,
        );
        writeln!(text, "  hat choke (morph {morph}): {soft:+.2} dB").unwrap();
        if soft > 1.0 {
            failures.push(format!("hat choke {soft:.2} dB"));
        }
    }

    // A steal: four snare hits inside 3 ms, so the fourth takes a slot still fading.
    let s = CatsSettings {
        morph: 1.0,
        tone: 0.5,
        snap: 0.5,
        decay: 0.3,
    };
    let hits = [(0.1, s), (0.101, s), (0.102, s), (0.103, s)];
    let soft = switch_excess(
        &drum::<Cats>(&hits, 0.4, false),
        &summed::<Cats>(&hits, 0.4),
        0.103,
    );
    writeln!(text, "  snare steal (4 hits in 3 ms): {soft:+.2} dB").unwrap();
    if soft > 1.0 {
        failures.push(format!("snare steal {soft:.2} dB"));
    }

    report("clicks", &text);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- Mouth spectra ----------

/// Eight hits of one voice, each cut to `from..to` seconds after its onset and joined:
/// one noisy hit's ripple can move a peak by a few per cent, eight average it out.
fn hits<V: Voice + Default>(settings: &V::Settings, from: f32, to: f32) -> Vec<f32> {
    let mut voice = V::default();
    let mut out = Vec::new();
    for _ in 0..8 {
        voice.start(settings, RATE);
        let one: Vec<f32> = (0..(to * RATE) as usize).map(|_| voice.tick()).collect();
        out.extend_from_slice(&one[(from * RATE) as usize..]);
    }
    out
}

/// Thresholds: the ranges in the source table (docs/boots-and-cats-machine.md §Mouth).
/// The analysers are validated in nxs-analysis (spectral.rs).
#[test]
fn mouth_spectra_fall_inside_the_source_ranges() {
    let rate = RATE as f64;
    let mut text = String::from(
        "Mouth spectra (thresholds from the source table)
",
    );
    let mut failures = Vec::new();
    let mut check = |what: &str, value: f64, range: (f64, f64), unit: &str| {
        let ok = value >= range.0 && value <= range.1;
        writeln!(
            text,
            "  {what}: {value:.3} {unit} (range {:.3}..{:.3}) {}",
            range.0,
            range.1,
            if ok { "ok" } else { "OUT" }
        )
        .unwrap();
        if !ok {
            failures.push(what.to_string());
        }
    };

    // Kick: centre of gravity of the whole puff and of its burst (Dehais Underdown et
    // al. 2019: 209 ± 35 Hz overall, burst 243 ± 44 Hz; mean ± 1 SD).
    let kick = BootsSettings {
        morph: 0.0,
        pitch: 45.0,
        boom: 0.5,
        punch: 0.5,
    };
    check(
        "kick CoG 0–65 ms",
        centroid(&hits::<Boots>(&kick, 0.0, 0.065), rate, (20.0, 24000.0)),
        (174.0, 244.0),
        "Hz",
    );
    check(
        "kick burst CoG 0–14 ms",
        centroid(&hits::<Boots>(&kick, 0.0, 0.014), rate, (20.0, 24000.0)),
        (199.0, 287.0),
        "Hz",
    );

    // Hats (Proctor et al. 2013): energy from 1600 Hz up; peaks 3794/4937 Hz closed,
    // 4883/8289 Hz open. The strongest peak must lie between them, ±10 % (estimate).
    for (open, peaks) in [(false, (3794.0, 4937.0)), (true, (4883.0, 8289.0))] {
        let hat = AndSettings {
            morph: 0.0,
            tone: 0.5,
            decay: 0.05,
            open,
        };
        let name = if open { "open" } else { "closed" };
        let x = hits::<And>(&hat, 0.0, if open { 0.41 } else { 0.094 });
        check(
            &format!("{name} hat share above 1600 Hz"),
            share_above(&x, rate, 1600.0),
            (0.9, 1.0),
            "",
        );
        check(
            &format!("{name} hat peak"),
            peak(&x, rate, (1000.0, 12000.0), 400.0),
            (0.9 * peaks.0, 1.1 * peaks.1),
            "Hz",
        );
    }

    // Snare "k"+"sh": the hiss peak at /ʃ/'s (Jongman et al. 2000: 3820 Hz, ±10 %
    // estimate), measured after the "k" burst; and mostly above 1 kHz (Stowell 2010:
    // the snare "fills out" above about 1 kHz; the 80 % floor is an estimate).
    let snare = CatsSettings {
        morph: 0.0,
        tone: 0.5,
        snap: 0.5,
        decay: 0.2,
    };
    check(
        "snare sh peak",
        peak(
            &hits::<Cats>(&snare, 0.04, 0.17),
            rate,
            (1000.0, 12000.0),
            400.0,
        ),
        (3438.0, 4202.0),
        "Hz",
    );
    check(
        "snare share above 1 kHz",
        share_above(&hits::<Cats>(&snare, 0.0, 0.17), rate, 1000.0),
        (0.8, 1.0),
        "",
    );

    report("mouth", &text);
    assert!(failures.is_empty(), "{failures:?}");
}

// ---------- What the shared ADSR costs ----------

/// Reported, not a budget: the shared ADSR's shortest attack (1 ms, linear) runs on
/// every hit, so it softens the first millisecond. How much of the machine kick's
/// click peak (Punch 100 %) does it take?
#[test]
fn report_the_cost_of_the_shared_attack_on_the_click() {
    let k = BootsSettings {
        morph: 1.0,
        pitch: 45.0,
        boom: 0.5,
        punch: 1.0,
    };
    let bare = hit::<Boots>(&k, 0.005);
    let shaped = drum::<Boots>(&[(0.0, k)], 0.005, false);
    let peak = |x: &[f32]| {
        x[..(0.002 * RATE) as usize]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    let cost = 20.0 * (peak(&shaped) / peak(&bare)).log10();
    report(
        "attack-cost",
        &format!(
            "Shared ADSR attack floor (1 ms): click peak in the first 2 ms {cost:+.1} dB (machine kick, Punch 100 %)\n"
        ),
    );
    assert!(cost.is_finite());
}
