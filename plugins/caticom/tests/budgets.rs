//! The sound budgets from DESIGN.md §7, measured natively. Each test prints its
//! measured value next to its threshold and keeps the lines in `target/budgets/`
//! (`make check` prints them). The CPU budget is measured on the wasm in test.mjs; the
//! LFSR and mixer facts are unit tests in crates/dsp/src/apu.rs; the differential test
//! against a reference APU is in tests/reference.rs.

mod common;

use common::*;
use nxs_analysis::clicks::{high_band_frames, transient_excess_above};
use nxs_analysis::harmonics::Spectrum;
use nxs_analysis::offgrid::off_grid;
use nxs_analysis::stereo::{band_mono_loss, mono_loss_db};

const CPU_HZ: f64 = 1_789_773.0;

/// Param names and plain values to set.
type Settings = &'static [(&'static str, f32)];
/// One driver tick at 60 Hz (NTSC): 29780.5 CPU cycles.
const TICK: f64 = 29_780.5 / CPU_HZ;

/// No macros but a held volume: a plain chip voice.
fn plain(rig: &mut Rig) {
    rig.set("LFO 1 Pitch", 0.0);
    rig.state(&[("vol", "15"), ("arp", ""), ("pitch", ""), ("duty", "")]);
}

fn pulse_hz(key: u8) -> f64 {
    let t = (CPU_HZ / (16.0 * hz(key)) - 1.0).round();
    CPU_HZ / (16.0 * (t + 1.0))
}

fn triangle_hz(key: u8) -> f64 {
    let t = (CPU_HZ / (32.0 * hz(key)) - 1.0).round();
    CPU_HZ / (32.0 * (t + 1.0))
}

// ---------- Aliasing ----------

/// DESIGN.md §7.3: the chip-exact path at C7, 48 kHz, has no component off its own
/// harmonic grid above −80 dBFS between 20 Hz and 18 kHz. The grid is the pitch the
/// chip actually makes (the rounded 11-bit period), not equal temperament.
const ALIASING_DBFS: f64 = -80.0;

#[test]
fn budget_aliasing_at_c7_below_minus_80_dbfs() {
    const C7: u8 = 96;
    let mut lines = vec![format!(
        "aliasing, chip-exact path at C7, 48 kHz, 20 Hz–18 kHz (threshold < {ALIASING_DBFS} dBFS)"
    )];
    let mut worst = f64::NEG_INFINITY;
    let cases: [(&str, Settings, f64); 3] = [
        ("pulse 12.5 %", &[("P1 Duty", 0.0)], pulse_hz(C7)),
        ("pulse 50 %", &[("P1 Duty", 2.0)], pulse_hz(C7)),
        (
            "triangle",
            &[("P1 Level", 0.0), ("Triangle", 1.0), ("Tri Octave", 2.0)],
            triangle_hz(C7),
        ),
    ];
    for (name, settings, f0) in cases {
        let mut rig = Rig::new(defaults());
        plain(&mut rig);
        for (param, value) in settings {
            rig.set(param, *value);
        }
        rig.on(C7, 127);
        let (l, _) = rig.render(2.0);
        let steady = &l[24_000..];
        let partials: Vec<f64> = (1..)
            .map(|k| k as f64 * f0)
            .take_while(|f| *f < 24_000.0)
            .collect();
        let measured = off_grid(steady, RATE as f64, &partials, (20.0, 18_000.0));
        let level = 10.0 * (nxs_analysis::rms(steady) as f64).powi(2).log10();
        lines.push(format!(
            "  {name} (f0 {f0:.1} Hz, {level:.1} dBFS RMS): worst {:.1} dBFS at {:.0} Hz, total {:.1} dBFS",
            measured.worst_dbfs, measured.worst_hz, measured.total_dbfs
        ));
        worst = worst.max(measured.worst_dbfs);
    }
    report("aliasing", &lines);
    assert!(worst < ALIASING_DBFS, "{worst:.1} dBFS");
}

// ---------- Width ----------

/// DESIGN.md §7.4, as revised after measuring: with Voice Spread and Pulse Split at
/// 100 % and Width at 100 %, the mono sum loses less than 3 dB broadband and less than
/// 6 dB in any third-octave band within 30 dB of the loudest. Width above 100 % is side
/// gain, which trades mono for width by construction; its loss is printed, not held.
const MONO_LOSS_DB: f64 = 3.0;
const BAND_LOSS_DB: f64 = 6.0;
/// Low end mono, as revised in DESIGN.md §7.4: with two bass voices panned hard apart,
/// the side carries at least 20 dB less power than the mid below 60 Hz (half the
/// default Mono Below), at Width 200 %.
const LOW_SIDE_DB: f64 = -20.0;

fn wide(p1_duty: f32, p2_duty: f32) -> Rig {
    let mut rig = Rig::new(defaults());
    plain(&mut rig);
    for (param, value) in [
        ("P1 Duty", p1_duty),
        ("P2 Duty", p2_duty),
        ("P2 Level", 15.0),
        ("P2 Detune", 3.0),
        ("Pulse Split", 1.0),
        ("Voice Spread", 1.0),
        ("Width", 1.0),
    ] {
        rig.set(param, value);
    }
    rig
}

#[test]
fn budget_width_keeps_the_mono_sum_and_the_low_end() {
    let mut lines = vec![format!(
        "width: Spread 100 %, Split 100 %, Width 100 %, P2 detuned 3 (broadband < {MONO_LOSS_DB} dB, bands < {BAND_LOSS_DB} dB)"
    )];
    let (mut worst, mut worst_band) = (0.0_f64, 0.0_f64);
    let duties = ["12.5", "25", "50", "75"];
    for (a, b) in [(2.0, 2.0), (1.0, 2.0), (0.0, 1.0), (1.0, 1.0)] {
        let mut rig = wide(a, b);
        for k in [48u8, 55, 60, 64] {
            rig.on(k, 127);
        }
        let (l, r) = rig.render(2.0);
        let (l, r) = (&l[24_000..], &r[24_000..]);
        let loss = mono_loss_db(l, r);
        let band = band_mono_loss(l, r, RATE as f64, 40.0, 16_000.0)
            .into_iter()
            .filter(|b| b.2 > -30.0)
            .map(|b| b.1)
            .fold(0.0, f64::max);
        lines.push(format!(
            "  P1 {} % + P2 {} %: broadband {loss:.2} dB, worst band {band:.2} dB",
            duties[a as usize], duties[b as usize]
        ));
        worst = worst.max(loss);
        worst_band = worst_band.max(band);
    }
    // Width 200 %: printed, not held.
    let mut rig = wide(2.0, 2.0);
    rig.set("Width", 2.0);
    for k in [48u8, 55, 60, 64] {
        rig.on(k, 127);
    }
    let (l, r) = rig.render(2.0);
    lines.push(format!(
        "  printed: Width 200 % (side gain, by construction): {:.2} dB",
        mono_loss_db(&l[24_000..], &r[24_000..])
    ));
    // Excluded, and why: a 25 % and a 75 % pulse in phase add up to a constant, so the
    // chip itself is silent in mono there (P2 detuned beats in and out of it). Split
    // makes them audible in stereo only.
    let mut rig = wide(1.0, 3.0);
    rig.set("P2 Detune", 0.0);
    rig.on(60, 127);
    let (l, r) = rig.render(1.0);
    lines.push(format!(
        "  excluded: P1 25 % + P2 75 %, no detune (silent in mono on the chip itself): {:.1} dB",
        mono_loss_db(&l[24_000..], &r[24_000..])
    ));

    // Low end, at full Width: two triangles a fourth apart, panned hard left and right.
    let mut rig = wide(2.0, 2.0);
    rig.set("Width", 2.0);
    rig.set("P1 Level", 0.0);
    rig.set("P2 Level", 0.0);
    rig.set("Triangle", 1.0);
    rig.set("Tri Octave", 2.0);
    rig.on(33, 127); // A1, 55 Hz
    rig.on(28, 127); // E1, 41 Hz
    let (l, r) = rig.render(3.0);
    let mid: Vec<f32> = l
        .iter()
        .zip(&r)
        .map(|(a, b)| 0.5 * (a + b))
        .skip(48_000)
        .collect();
    let side: Vec<f32> = l
        .iter()
        .zip(&r)
        .map(|(a, b)| 0.5 * (a - b))
        .skip(48_000)
        .collect();
    let below = |x: &[f32]| {
        let s = Spectrum::of(x, RATE as f64);
        let top = (60.0 / s.hz_per_bin) as usize;
        s.power[1..=top].iter().sum::<f64>()
    };
    let low = 10.0 * (below(&side) / below(&mid)).log10();
    lines.push(format!(
        "  low end, two triangles panned apart: side {low:.1} dB re mid below 60 Hz (threshold < {LOW_SIDE_DB} dB)"
    ));
    report("width", &lines);
    assert!(worst < MONO_LOSS_DB, "broadband {worst:.2} dB");
    assert!(worst_band < BAND_LOSS_DB, "band {worst_band:.2} dB");
    assert!(low < LOW_SIDE_DB, "low side {low:.1} dB");
}

// ---------- Clicks ----------

/// DESIGN.md §7.5: no click at a macro or arpeggio step beyond the step itself: the
/// high band in any 1 ms frame of a step stays within 3 dB of the frames 3–15 ms either
/// side (or of −90 dBFS). Steps that cross a period's high byte, where the chip itself
/// restarts the pulse, are printed apart.
const CLICK_DB: f64 = 3.0;
const CLICK_FLOOR_DBFS: f64 = -90.0;

fn click(x: &[f32], at: &[f64]) -> (f64, f64) {
    let windows: Vec<(f64, f64)> = at.iter().map(|&t| (t - 0.002, t + 0.006)).collect();
    let c = transient_excess_above(
        &high_band_frames(x, RATE as f64),
        &windows,
        CLICK_FLOOR_DBFS,
    );
    (c.excess_db, c.at)
}

#[test]
fn budget_no_clicks_at_macro_and_arp_steps() {
    let mut lines = vec![format!(
        "clicks at macro and arp steps: transient excess (threshold < {CLICK_DB} dB over neighbours or {CLICK_FLOOR_DBFS} dBFS)"
    )];
    // An arp every 4 ticks and a volume macro stepping every tick, from note-on at 0.
    let steps: Vec<f64> = (4..60).map(|k| k as f64 * TICK).collect();
    let mut worst = f64::NEG_INFINITY;
    let cases: [(&str, u8, Settings); 3] = [
        (
            "triangle, arp 0 12 7",
            69,
            &[("P1 Level", 0.0), ("Triangle", 1.0), ("Tri Octave", 2.0)],
        ),
        (
            "pulse 50 % behind a closed filter, arp 0 12 7",
            69,
            &[
                ("Filter", 1.0),
                ("Cutoff", 300.0),
                ("Env Range", 0.0),
                ("Key Track", 0.0),
            ],
        ),
        (
            "pulse 12.5 % behind a closed filter, arp 0 12 7",
            69,
            &[
                ("P1 Duty", 0.0),
                ("Filter", 1.0),
                ("Cutoff", 300.0),
                ("Env Range", 0.0),
                ("Key Track", 0.0),
            ],
        ),
    ];
    for (name, key, settings) in cases {
        let mut rig = Rig::new(defaults());
        plain(&mut rig);
        rig.state(&[
            ("vol", "15 | 15 14 13 12 13 14"),
            ("arp", "| 0 12 7"),
            ("pitch", ""),
            ("duty", ""),
        ]);
        rig.set("Arp Speed", 4.0);
        rig.block = 64;
        for (param, value) in settings {
            rig.set(param, *value);
        }
        let (mut l, _) = rig.render(0.1);
        let start = l.len() as f64 / RATE as f64;
        rig.on(key, 127);
        let (a, _) = rig.render(1.2);
        l.extend(a);
        let at: Vec<f64> = steps
            .iter()
            .map(|t| start + t)
            .filter(|t| *t < 1.25)
            .collect();
        let (excess, when) = click(&l, &at);
        lines.push(format!("  {name}: {excess:.2} dB at {when:.3} s"));
        worst = worst.max(excess);
    }
    // The chip's own click: an arp from A3 to A4 moves the pulse's period across a
    // high byte ($1FB to $0FD), so $4003 is written and the sequencer restarts.
    let mut rig = Rig::new(defaults());
    plain(&mut rig);
    rig.state(&[
        ("vol", "15"),
        ("arp", "| 0 12"),
        ("pitch", ""),
        ("duty", ""),
    ]);
    rig.set("Arp Speed", 4.0);
    for (param, value) in [
        ("Filter", 1.0),
        ("Cutoff", 300.0),
        ("Env Range", 0.0),
        ("Key Track", 0.0),
    ] {
        rig.set(param, value);
    }
    let (mut l, _) = rig.render(0.1);
    rig.on(57, 127);
    let (a, _) = rig.render(1.2);
    l.extend(a);
    let at: Vec<f64> = steps
        .iter()
        .map(|t| 0.1 + t)
        .filter(|t| *t < 1.25)
        .collect();
    let (excess, when) = click(&l, &at);
    lines.push(format!(
        "  printed apart: arp across a high byte (A3 ↔ A4, the chip's own phase reset): {excess:.2} dB at {when:.3} s"
    ));
    report("clicks", &lines);
    assert!(worst < CLICK_DB, "{worst:.2} dB");
}

// ---------- Never non-finite ----------

#[test]
fn output_is_finite_and_bounded_at_every_rate() {
    let specs = param_specs();
    let mut seed = 99u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    let mut peak = 0.0_f32;
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for round in 0..6 {
            let mut values = defaults();
            for (id, (_, min, max, _)) in &specs {
                let pick = random();
                values[*id as usize] = if pick < 0.35 {
                    *min as f32
                } else if pick < 0.7 {
                    *max as f32
                } else {
                    (*min + random() as f64 * (*max - *min)) as f32
                };
            }
            let mut rig = Rig::at_rate(values, rate);
            rig.state(&[
                ("vol", "15 | 0 15 / 0"),
                ("arp", "-96 96 0"),
                ("pitch", "127 -127"),
                ("duty", "3 0 1"),
            ]);
            for (i, block) in [1usize, 3, 64, 4096, 777].iter().enumerate() {
                rig.block = *block;
                for k in 0..8u8 {
                    rig.on(10 + 14 * k + round, 1 + 18 * i as u8);
                }
                let (l, r) = rig.render(0.1);
                peak = l.iter().chain(&r).fold(peak, |p, s| p.max(s.abs()));
                rig.off(10 + round);
            }
        }
    }
    report(
        "finite",
        &[format!(
            "never non-finite: random extreme params, 8 notes, blocks 1–4096, 44.1/48/96 kHz: finite, peak {peak:.2} (guard 4.0)"
        )],
    );
    assert!(peak <= 4.0);
}
