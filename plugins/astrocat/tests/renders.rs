//! Renders every role (the four presets that define them, design §1) and sweeps of the
//! params that move between them, as WAVs under target/astrocat/ for listening, with
//! the numbers that tell the roles apart: brightness (spectral centroid), width
//! (side over mid), density (particles sounding) and level.

mod common;
use common::*;

use nxs_analysis::spectral::centroid;
use nxs_analysis::stereo::{position, side_to_mid_db};

/// What a role plays: notes as (start seconds, key, velocity, length seconds).
fn score(role: &str) -> (Vec<Note>, f32) {
    match role {
        // A held chord, then the release.
        "Nebula Pad" => (
            vec![(0.0, 48, 100, 6.0), (0.0, 55, 90, 6.0), (0.0, 60, 90, 6.0)],
            10.0,
        ),
        // A held note, then a second one, as an arp cloud is played.
        "Arp Cloud" => (vec![(0.0, 60, 100, 2.0), (2.0, 63, 100, 2.0)], 5.0),
        // One long note: the riser.
        "Event Horizon" => (vec![(0.0, 57, 110, 4.0)], 5.0),
        // Hits on a beat.
        "Star Scatter" => (
            (0..8)
                .map(|i| {
                    (
                        i as f32 * 0.5,
                        [60, 67, 60, 72, 60, 67, 63, 70][i],
                        110,
                        0.1,
                    )
                })
                .collect(),
            4.5,
        ),
        _ => (vec![(0.0, 60, 100, 2.0)], 3.0),
    }
}

/// The numbers of one render.
struct Measure {
    centroid: f64,
    width_db: f64,
    /// How far the stereo position wanders: its standard deviation over 50 ms windows.
    motion: f64,
    density: f64,
    rms_db: f64,
    peak_db: f64,
}

/// The standard deviation of the stereo position over 50 ms windows (the audible ones,
/// within 30 dB of the loudest): 0 for a sound that stays put, larger as it moves.
fn motion(l: &[f32], r: &[f32]) -> f64 {
    let w = (0.05 * RATE) as usize;
    let windows: Vec<(f64, f64)> = l
        .chunks(w)
        .zip(r.chunks(w))
        .map(|(a, b)| (position(a, b), rms(a).powi(2) + rms(b).powi(2)))
        .collect();
    let loudest = windows.iter().fold(0.0_f64, |m, w| m.max(w.1));
    let heard: Vec<f64> = windows
        .iter()
        .filter(|w| w.1 > loudest * 1e-3)
        .map(|w| w.0)
        .collect();
    let mean = heard.iter().sum::<f64>() / heard.len().max(1) as f64;
    (heard.iter().map(|p| (p - mean).powi(2)).sum::<f64>() / heard.len().max(1) as f64).sqrt()
}

/// Plays `notes` (events at their exact samples), counting the particles that sound
/// every 1024 samples.
fn measured(values: Vec<f32>, notes: &[Note], seconds: f32) -> ((Vec<f32>, Vec<f32>), Measure) {
    let mut rig = Rig::new(values);
    let frames = (seconds * RATE).round() as usize;
    let mut events: Vec<(usize, u8, Option<u8>)> = Vec::new();
    for &(at, key, vel, len) in notes {
        events.push(((at * RATE).round() as usize, key, Some(vel)));
        events.push((((at + len) * RATE).round() as usize, key, None));
    }
    events.sort_by_key(|e| (e.0, e.2.is_some()));
    let (mut l, mut r) = (Vec::new(), Vec::new());
    let (mut counted, mut checks) = (0usize, 0usize);
    let (mut pos, mut next) = (0, 0);
    while pos < frames {
        while next < events.len() && events[next].0 <= pos {
            match events[next].2 {
                Some(v) => rig.on(events[next].1, v),
                None => rig.off(events[next].1),
            }
            next += 1;
        }
        let count_at = (pos / 1024 + 1) * 1024;
        let until = events
            .get(next)
            .map_or(frames, |e| e.0)
            .min(count_at)
            .min(frames);
        let (a, b) = rig.render_frames(until - pos);
        l.extend(a);
        r.extend(b);
        pos = until;
        if pos == count_at {
            let live: usize = rig.plugin.live().iter().sum();
            if live > 0 {
                counted += live;
                checks += 1;
            }
        }
    }
    let m = Measure {
        centroid: centroid(&l, RATE as f64, (20.0, 20000.0)),
        width_db: side_to_mid_db(&l, &r),
        motion: motion(&l, &r),
        density: counted as f64 / checks.max(1) as f64,
        rms_db: db(((rms(&l).powi(2) + rms(&r).powi(2)) / 2.0).sqrt()),
        peak_db: db(peak(&l).max(peak(&r))),
    };
    ((l, r), m)
}

fn line(name: &str, m: &Measure) -> String {
    format!(
        "  {name:<22} centroid {:6.0} Hz  width {:6.1} dB  motion {:4.2}  density {:5.1}  rms {:6.1} dB  peak {:6.1} dBFS",
        m.centroid, m.width_db, m.motion, m.density, m.rms_db, m.peak_db
    )
}

#[test]
fn every_role_renders_and_the_roles_differ() {
    let mut lines = vec!["Roles (target/astrocat/role-*.wav)".to_string()];
    let mut by_role = Vec::new();
    for role in ["Nebula Pad", "Arp Cloud", "Event Horizon", "Star Scatter"].map(String::from) {
        let (notes, seconds) = score(&role);
        let ((l, r), m) = measured(preset(&role), &notes, seconds);
        save(
            &format!("role-{}", role.to_lowercase().replace(' ', "-")),
            &l,
            &r,
        );
        lines.push(line(&role, &m));
        assert!(m.rms_db > -45.0, "{role} is nearly silent");
        assert!(m.peak_db <= -1.0, "{role} peaks at {:.1} dBFS", m.peak_db);
        // Loud enough where it plays: the loudest 400 ms (a sparse role has silence
        // between its hits, which a whole-take RMS would count against it).
        let loudest = l
            .chunks((0.4 * RATE) as usize)
            .zip(r.chunks((0.4 * RATE) as usize))
            .map(|(a, b)| db(((rms(a).powi(2) + rms(b).powi(2)) / 2.0).sqrt()))
            .fold(f64::NEG_INFINITY, f64::max);
        // Percussion is heard by its peaks: within 6 dB of full scale counts as loud.
        assert!(
            loudest >= -20.0 || m.peak_db >= -6.0,
            "{role} is quiet: loudest 400 ms at {loudest:.1} dB RMS, peak {:.1} dBFS",
            m.peak_db
        );
        by_role.push((role, l, m));
    }

    // The riser rises: its last second before the note ends is brighter than its first.
    let (_, l, _) = by_role.iter().find(|r| r.0 == "Event Horizon").unwrap();
    let n = RATE as usize;
    let (first, last) = (
        centroid(&l[..n], RATE as f64, (20.0, 20000.0)),
        centroid(&l[3 * n..4 * n], RATE as f64, (20.0, 20000.0)),
    );
    lines.push(format!(
        "  riser: centroid {first:.0} Hz in its first second, {last:.0} Hz in its fourth"
    ));

    // The scatter is percussive: each hit falls by 20 dB within its half second.
    let (_, l, _) = by_role.iter().find(|r| r.0 == "Star Scatter").unwrap();
    let mut fall = f64::INFINITY;
    for hit in 0..8 {
        let at = hit * n / 2;
        let head = rms(&l[at..at + n / 20]);
        let tail = rms(&l[at + 2 * n / 5..at + n / 2]);
        fall = fall.min(db(head) - db(tail));
    }
    lines.push(format!(
        "  scatter: every hit falls at least {fall:.1} dB within 0.5 s"
    ));
    report("roles", &lines);
    // The role targets of design §1.
    let m = |role: &str| &by_role.iter().find(|r| r.0 == role).unwrap().2;
    let (pad, arp, scatter) = (m("Nebula Pad"), m("Arp Cloud"), m("Star Scatter"));
    assert!(
        pad.density >= 20.0 && pad.width_db >= -16.0,
        "the pad is thin or narrow"
    );
    assert!(
        pad.centroid < 400.0,
        "the pad is bright: {:.0} Hz",
        pad.centroid
    );
    assert!(
        (4.0..=16.0).contains(&arp.density),
        "the arp cloud's density: {:.1}",
        arp.density
    );
    assert!(
        arp.centroid > pad.centroid,
        "the arp cloud is darker than the pad"
    );
    assert!(
        scatter.centroid > arp.centroid,
        "the scatter isn't the brightest"
    );
    assert!(
        last > first * 1.25,
        "the riser doesn't rise: {first:.0} → {last:.0} Hz"
    );
    assert!(fall > 20.0, "the scatter isn't percussive: {fall:.1} dB");
}

#[test]
fn sweeps_render() {
    let sweeps: Vec<(&str, Vec<f32>)> = vec![
        ("Gravity", vec![0.0, 0.3, 1.0, 2.5]),
        ("Speed", vec![0.3, 1.0, 2.5, 6.0]),
        ("Spin", vec![-1.0, 0.0, 0.5, 1.0]),
        ("Contour", vec![-1.0, 0.0, 1.0]),
        ("Pattern", vec![0.0, 1.0, 2.0, 3.0]),
        ("Tilt", vec![0.0, 45.0, 90.0, 135.0]),
        ("Radius", vec![0.02, 0.2, 0.5, 1.0]),
        ("Space", vec![0.0, 0.5, 1.0]),
        ("Doppler", vec![0.0, 0.5, 1.0]),
        ("Pitch Spread", vec![0.0, 7.0, 24.0]),
        ("Wave", vec![0.0, 0.33, 0.66, 1.0]),
        ("P1 Near", vec![-1.0, -0.5, 0.5, 1.0]),
    ];
    let mut lines = vec![
        "Sweeps from the defaults, a held C4 for 3 s per value (target/astrocat/sweep-*.wav)"
            .to_string(),
    ];
    for (param, values) in sweeps {
        lines.push(format!("{param}:"));
        let (mut l, mut r) = (Vec::new(), Vec::new());
        for &x in &values {
            let mut v = defaults();
            match param {
                "Wave" => {
                    v[id_of("Wave Min") as usize] = x;
                    v[id_of("Wave Max") as usize] = x;
                }
                // A Tune planet on the default ring: Near from −24 to +24 semitones.
                "P1 Near" => {
                    v[id_of("P1 Type") as usize] = 2.0;
                    v[id_of("P1 Orbit") as usize] = 0.4;
                    v[id_of("P1 Near") as usize] = x;
                }
                // Doppler needs fast particles to be heard.
                "Doppler" => {
                    v[id_of("Doppler") as usize] = x;
                    v[id_of("Speed") as usize] = 3.0;
                    v[id_of("Gravity") as usize] = 2.0;
                }
                _ => v[id_of(param) as usize] = x,
            }
            v[id_of("Release") as usize] = 0.3;
            let ((a, b), m) = measured(v, &[(0.0, 60, 100, 3.0)], 3.5);
            lines.push(line(&format!("{x}"), &m));
            l.extend(a);
            r.extend(b);
        }
        save(
            &format!("sweep-{}", param.to_lowercase().replace(' ', "-")),
            &l,
            &r,
        );
    }
    report("sweeps", &lines);
}

/// Every factory preset sounds different from every other one on at least one measured
/// axis, played the same way: a held C3–G3–C4 chord, then a short C4.
#[test]
fn every_preset_differs_from_every_other() {
    let notes = [
        (0.0, 48, 100, 2.5),
        (0.0, 55, 100, 2.5),
        (0.0, 60, 100, 2.5),
        (3.5, 60, 110, 0.3),
    ];
    let mut lines = vec![
        "Presets on one score (a held C3–G3–C4, then a short C4); target/astrocat/preset-*.wav"
            .to_string(),
    ];
    let mut all = Vec::new();
    let mut loud = Vec::new();
    for name in preset_names() {
        let ((l, r), m) = measured(preset(&name), &notes, 6.0);
        save(
            &format!("preset-{}", name.to_lowercase().replace(' ', "-")),
            &l,
            &r,
        );
        lines.push(line(&name, &m));
        if m.peak_db > -1.0 {
            loud.push(format!("{name} peaks at {:.1} dBFS", m.peak_db));
        }
        if m.peak_db < -10.0 && m.rms_db < -26.0 {
            loud.push(format!(
                "{name} is quiet: peak {:.1} dBFS, rms {:.1} dB",
                m.peak_db, m.rms_db
            ));
        }
        all.push((name, m));
    }
    // How far apart two presets are, in units of "different": the largest of the four
    // axes, each divided by its threshold (centroid ×1.15, density ×1.3, width 2 dB,
    // motion 0.05). 1 just differs; the test asks for 1.2, so that nothing passes by a
    // hair that another machine's maths could take away.
    let apart = |a: &Measure, b: &Measure| {
        let ratio = |x: f64, y: f64| (x.max(y) / x.min(y).max(1e-9)).ln();
        [
            ratio(a.centroid, b.centroid) / 1.15_f64.ln(),
            ratio(a.density, b.density) / 1.3_f64.ln(),
            (a.width_db - b.width_db).abs() / 2.0,
            (a.motion - b.motion).abs() / 0.05,
        ]
        .into_iter()
        .fold(0.0, f64::max)
    };
    let mut same = Vec::new();
    let mut closest = (f64::INFINITY, String::new());
    for (i, (a, ma)) in all.iter().enumerate() {
        for (b, mb) in &all[i + 1..] {
            let d = apart(ma, mb);
            if d < closest.0 {
                closest = (d, format!("{a} / {b}"));
            }
            if d < 1.2 {
                same.push(format!("{a} ≈ {b} ({d:.2})"));
            }
        }
    }
    lines.push(format!(
        "  closest pair: {} at {:.2} × the difference threshold (needs 1.2); too alike: {}",
        closest.1,
        closest.0,
        if same.is_empty() {
            "none".to_string()
        } else {
            same.join(", ")
        }
    ));
    report("presets", &lines);
    assert!(loud.is_empty(), "{loud:?}");
    assert!(same.is_empty(), "{same:?}");
}
