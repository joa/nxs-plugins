//! Phase 1 proof (design §11): the physics conserves what it should, nothing faults,
//! nothing clicks, the morph doesn't alias, every render repeats exactly, and a
//! particle is heard where it is shown. Where a metric or threshold was changed after a
//! first measurement, design §11 says so; the measured numbers go to target/budgets/.

mod common;
use common::*;

use nxs_analysis::aliasing::aliasing;
use nxs_analysis::clicks::high_band_frames;
use nxs_analysis::stereo::position;
use nxs_astrocat::cloud::MAX_SPEED;
use nxs_astrocat::{PARTICLE_FLOATS, PARTICLES};

/// A bound ring of particles round the emitter with one massive planet among them,
/// planets that change nothing but pull: a conservative system.
fn orbiting(count: f32) -> Vec<f32> {
    let mut v = with(&NO_PLANETS);
    for (name, value) in [
        ("Mode", 0.0),
        ("Orbits", 0.0),
        ("Count", count),
        ("Life", 20.0),
        ("Contour", 0.0),
        ("Gravity", 0.8),
        ("Speed", 1.3),
        ("Spin", 0.9),
        ("Spread", 20.0),
        ("Pattern", 1.0),
        ("Tilt", 10.0),
        ("Radius", 0.4),
        ("Wave Min", 0.0),
        ("Wave Max", 0.0),
        ("Doppler", 0.0),
        ("Pitch Spread", 12.0),
        ("Scale", 5.0),
        ("Sustain", 1.0),
        ("Attack", 0.005),
        ("Release", 0.05),
        ("P1 Type", 1.0), // Level, with no effect: Far = Near = 0
        ("P1 Far", 0.0),
        ("P1 Near", 0.0),
        ("P1 Pull", 0.4),
        ("P1 Orbit", 0.7),
        ("P1 Angle", 40.0),
        ("P1 Height", 0.05),
    ] {
        v[id_of(name) as usize] = value;
    }
    v
}

// ── Physics ────────────────────────────────────────────────────────────────────────

#[test]
fn energy_drifts_less_than_a_thousandth_over_18_seconds() {
    // Leapfrog's energy error is bounded: it swings during a close pass and comes
    // back. Drift is what stays: the mean over the last 2 s against the first 2 s, per
    // particle, relative to its energy scale (mean K + |Φ|). The swing is reported and
    // bounded too. (Life is 20 s, so all 12 live through the run.)
    let mut rig = Rig::new(orbiting(12.0));
    rig.on(60, 100);
    let settings = *rig.plugin.settings();
    let mut track: Vec<Vec<(f64, f64)>> = vec![Vec::new(); 12];
    let mut fastest = 0.0_f32;
    for _ in 0..(18.0 * RATE / 512.0) as usize {
        rig.render_frames(512);
        let now = rig.plugin.cloud(0).energies(&settings.sky);
        assert_eq!(now.len(), 12, "a particle left the conservative system");
        for (t, (k, phi)) in track.iter_mut().zip(now) {
            t.push(((k + phi) as f64, (k + phi.abs()) as f64));
        }
        for (_, v) in rig.plugin.cloud(0).states() {
            fastest = fastest.max(v.length());
        }
    }
    let window = (2.0 * RATE / 512.0) as usize;
    let (mut drift, mut swing) = (0.0_f64, 0.0_f64);
    for t in &track {
        let scale = t.iter().map(|e| e.1).sum::<f64>() / t.len() as f64;
        let mean = |w: &[(f64, f64)]| w.iter().map(|e| e.0).sum::<f64>() / w.len() as f64;
        drift = drift.max((mean(&t[t.len() - window..]) - mean(&t[..window])).abs() / scale);
        let e0 = t[0].0;
        swing = swing.max(t.iter().map(|e| (e.0 - e0).abs()).fold(0.0, f64::max) / scale);
    }
    report(
        "energy",
        &[format!(
            "Energy over 18 s, 12 bound particles + a planet: drift {drift:.2e} (budget 1e-3), largest swing {swing:.2e} (budget 1e-2); fastest {fastest:.2} u/s (clamp {MAX_SPEED})"
        )],
    );
    assert!(
        fastest < MAX_SPEED,
        "the speed clamp engaged: not a conservative run"
    );
    assert!(drift < 1e-3, "energy drift {drift:.2e}");
    assert!(swing < 1e-2, "energy swing {swing:.2e}");
}

#[test]
fn the_speed_clamp_holds_in_a_deep_well() {
    // A heavy planet on the emitter with Pull 100 %: particles fall through both.
    let mut v = orbiting(48.0);
    for (name, value) in [
        ("Gravity", 4.0),
        ("Speed", 8.0),
        ("P1 Pull", 1.0),
        ("P1 Orbit", 0.0),
    ] {
        v[id_of(name) as usize] = value;
    }
    let mut rig = Rig::new(v);
    rig.on(60, 100);
    let mut fastest = 0.0_f32;
    for _ in 0..100 {
        rig.render_frames(480);
        for (_, v) in rig.plugin.cloud(0).states() {
            fastest = fastest.max(v.length());
        }
    }
    assert!(fastest <= MAX_SPEED * 1.0001, "{fastest}");
}

// ── Faults ─────────────────────────────────────────────────────────────────────────

/// A sanity bound on the output, not a clipping guard: eight voices at velocity 127
/// with Volume +6 dB can legitimately pass full scale; anything wildly above this means
/// gains blew up.
const BOUND: f64 = 16.0;

/// Plays a busy script (8 voices, a steal, the keyboard's ends) in random block sizes.
fn hammer(values: Vec<f32>, rate: f32, seed: u32) -> f64 {
    let mut rig = Rig::at_rate(values, rate);
    rig.random = Some(seed);
    let mut notes: Vec<Note> = (0..9)
        .map(|i| {
            (
                0.05 * i as f32,
                [0, 127, 60, 64, 67, 72, 36, 96, 60][i],
                127,
                1.0,
            )
        })
        .collect();
    notes.push((1.2, 108, 1, 0.3));
    let (l, r) = play_on(&mut rig, &notes, 2.0);
    peak(&l).max(peak(&r))
}

/// Edge cases that divide by small things: planets on the emitter and on the camera,
/// the largest masses, zero spread, zero radius, zero speed, every planet type.
fn edge_cases() -> Vec<(String, Vec<f32>)> {
    let mut cases = Vec::new();
    for kind in 0..10 {
        let mut v = orbiting(48.0);
        for (name, value) in [
            ("Gravity", 4.0),
            ("Speed", 8.0),
            ("Doppler", 1.0),
            ("Space", 1.0),
            ("Wave Max", 1.0),
            ("Pitch Spread", 48.0),
            ("Scale", 0.0),
        ] {
            v[id_of(name) as usize] = value;
        }
        for p in 1..=5 {
            let set =
                |v: &mut Vec<f32>, n: &str, x: f32| v[id_of(&format!("P{p} {n}")) as usize] = x;
            set(&mut v, "Type", kind as f32);
            set(&mut v, "Pull", if p % 2 == 0 { -1.0 } else { 1.0 });
            set(&mut v, "Reach", if p == 3 { 0.05 } else { 1.5 });
            set(&mut v, "Curve", [-1.0, 1.0, 0.0, -1.0, 1.0][p - 1]);
            set(&mut v, "Far", -1.0);
            set(&mut v, "Near", 1.0);
            // On the emitter, on it again, at the camera, far out, far down.
            let (orbit, angle, height) = [
                (0.0, 0.0, 0.0),
                (0.0, 0.0, 0.0),
                (2.6, -90.0, 0.9),
                (1.5, 180.0, 1.0),
                (1.5, 0.0, -1.0),
            ][p - 1];
            set(&mut v, "Orbit", orbit);
            set(&mut v, "Angle", angle);
            set(&mut v, "Height", height);
        }
        cases.push((format!("all planets of type {kind}"), v));
    }
    for (name, value) in [
        ("Spread", 0.0),
        ("Radius", 0.0),
        ("Speed", 0.0),
        ("Gravity", 0.0),
        ("Life", 0.05),
        ("Rate", 64.0),
        ("Tilt", 180.0),
        ("Tilt", 90.0),
    ] {
        for pattern in 0..4 {
            let mut v = orbiting(48.0);
            v[id_of("Mode") as usize] = (pattern % 2) as f32;
            v[id_of("Pattern") as usize] = pattern as f32;
            v[id_of(name) as usize] = value;
            cases.push((format!("{name} = {value}, pattern {pattern}"), v));
        }
    }
    cases
}

#[test]
fn nothing_faults_at_the_edges_at_any_block_size_and_rate() {
    let mut worst = 0.0_f64;
    for (seed, (name, values)) in edge_cases().into_iter().enumerate() {
        for rate in [44100.0, 48000.0, 96000.0] {
            let p = hammer(values.clone(), rate, seed as u32 + 1);
            assert!(p < BOUND, "{name} at {rate}: peak {p}");
            worst = worst.max(p);
        }
    }
    report(
        "faults",
        &[format!(
            "Edge cases × 3 rates × random blocks 1..4096: finite, worst peak {:.2} (bound 16)",
            worst
        )],
    );
}

#[test]
fn nothing_faults_with_random_params() {
    let specs = param_specs();
    let mut state = 7_u32;
    let mut next = || {
        state = nxs_astrocat::rand::mix(state.wrapping_add(1));
        (state >> 8) as f32 / 16_777_216.0
    };
    for trial in 0..60 {
        let mut v = defaults();
        for (&id, (_, min, max, _)) in &specs {
            let u = next();
            // A third of the draws land on an end of the range.
            let u = if u < 0.15 {
                0.0
            } else if u > 0.85 {
                1.0
            } else {
                (u - 0.15) / 0.7
            };
            v[id as usize] = (*min + (*max - *min) * u as f64) as f32;
        }
        let p = hammer(
            v,
            [44100.0, 48000.0, 96000.0][trial % 3],
            trial as u32 + 100,
        );
        assert!(p < BOUND, "trial {trial}: peak {p}");
    }
}

// ── Clicks ─────────────────────────────────────────────────────────────────────────

/// Sine particles at low notes: the band above 8 kHz is empty unless something
/// switches abruptly. Returns the loudest 1 ms high-band frame relative to the sound
/// around it (the broadband power within ±10 ms), dB: a click is heard against what
/// plays at that moment, not against the average of the whole take. The reference
/// never drops below 40 dB under the take's loudest moment: in the last whisper of a
/// fade, f32 rounding alone would otherwise read as a click nobody can hear.
fn splash(values: Vec<f32>, notes: &[Note], seconds: f32) -> f64 {
    let (l, r) = play(values, notes, seconds);
    let ms = (RATE / 1000.0) as usize;
    let mut worst = f64::NEG_INFINITY;
    for x in [&l, &r] {
        let high = high_band_frames(x, RATE as f64);
        let broad: Vec<f64> = x.chunks(ms).map(|c| rms(c).powi(2)).collect();
        let local: Vec<f64> = (0..broad.len())
            .map(|i| {
                let around = &broad[i.saturating_sub(10)..(i + 11).min(broad.len())];
                around.iter().sum::<f64>() / around.len() as f64
            })
            .collect();
        let floor = local.iter().fold(0.0_f64, |m, &x| m.max(x)) * 1e-4;
        for (&h, &level) in high.iter().zip(&local) {
            worst = worst.max(10.0 * (h / level.max(floor).max(1e-20)).log10());
        }
    }
    worst
}

fn sines(changes: &[(&str, f32)]) -> Vec<f32> {
    let mut v = orbiting(12.0);
    for (name, value) in [
        ("Mode", 1.0),
        ("Rate", 20.0),
        ("Pitch Spread", 7.0),
        ("Scale", 5.0),
        ("Space", 0.0),
        ("Attack", 0.005),
        ("Release", 0.05),
    ] {
        v[id_of(name) as usize] = value;
    }
    for &(name, value) in changes {
        v[id_of(name) as usize] = value;
    }
    v
}

#[test]
fn spawns_deaths_and_every_kind_of_ending_stay_under_minus_60_db() {
    let held = [(0.0, 48, 100, 2.5)];
    let cases: Vec<(&str, Vec<f32>, Vec<Note>, f32)> = vec![
        (
            "stream births",
            sines(&[("Life", 20.0)]),
            held.to_vec(),
            3.0,
        ),
        (
            "burst of 48",
            sines(&[("Mode", 0.0), ("Count", 48.0)]),
            held.to_vec(),
            3.0,
        ),
        (
            "deaths (flat contour)",
            sines(&[("Life", 0.3)]),
            held.to_vec(),
            3.0,
        ),
        (
            "deaths (struck contour)",
            sines(&[("Life", 0.3), ("Contour", -1.0)]),
            held.to_vec(),
            3.0,
        ),
        (
            "note-off (50 ms release)",
            sines(&[]),
            vec![(0.0, 48, 100, 1.0)],
            2.0,
        ),
        (
            "voice steal (9 notes)",
            sines(&[]),
            (0..9)
                .map(|i| (0.1 * i as f32, 36 + 3 * i as u8, 100, 2.0))
                .collect(),
            3.0,
        ),
        (
            "same key again",
            sines(&[]),
            vec![(0.0, 48, 100, 1.0), (1.0, 48, 100, 1.0)],
            3.0,
        ),
        (
            "escape",
            sines(&[
                ("Gravity", 0.0),
                ("Speed", 6.0),
                ("Spin", 0.0),
                ("Life", 20.0),
            ]),
            held.to_vec(),
            3.0,
        ),
        (
            "capture by a black hole",
            sines(&[
                ("Life", 20.0),
                ("P1 Type", 7.0),
                ("P1 Pull", 0.5),
                ("P1 Reach", 0.9),
                ("P1 Far", 0.0),
                ("P1 Near", 0.0),
                ("P1 Orbit", 0.4),
                ("P1 Angle", 0.0),
            ]),
            held.to_vec(),
            3.0,
        ),
    ];
    let mut lines = vec!["High band (> 8 kHz) of sine particles: loudest 1 ms frame re the sound within ±10 ms, floored 40 dB under the loudest (budget −60 dB)".to_string()];
    let mut failures = Vec::new();
    for (name, values, notes, seconds) in cases {
        let s = splash(values, &notes, seconds);
        lines.push(format!("  {name:<26} {s:7.1} dB"));
        if s > -60.0 {
            failures.push(format!("{name}: {s:.1} dB"));
        }
    }
    report("clicks", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ── Aliasing ───────────────────────────────────────────────────────────────────────

/// One still particle: no motion, no Doppler, the given wave, at `key`.
fn still(wave: f32, extra: &[(&str, f32)]) -> Vec<f32> {
    let mut v = with(&NO_PLANETS);
    for (name, value) in [
        ("Mode", 0.0),
        ("Count", 1.0),
        ("Life", 20.0),
        ("Contour", 0.0),
        ("Speed", 0.0),
        ("Gravity", 0.0),
        ("Radius", 0.0),
        ("Wave Min", wave),
        ("Wave Max", wave),
        ("Pitch Spread", 0.0),
        ("Scale", 0.0),
        ("Doppler", 0.0),
        ("Level Min", 0.0),
        ("Level Max", 0.0),
        ("Sustain", 1.0),
    ] {
        v[id_of(name) as usize] = value;
    }
    for &(name, value) in extra {
        v[id_of(name) as usize] = value;
    }
    v
}

#[test]
fn the_square_end_does_not_alias_at_c7_and_above() {
    let pulse = [("P1 Type", 4.0), ("P1 Far", 0.8), ("P1 Near", 0.8)];
    let up = [("P1 Type", 2.0), ("P1 Far", 0.5), ("P1 Near", 0.5)];
    type Case<'a> = (&'a str, u8, Vec<(&'a str, f32)>);
    let cases: Vec<Case> = vec![
        ("C7 square", 96, vec![]),
        ("C7 pulse (shift 0.68)", 96, pulse.to_vec()),
        ("C7 + 12 st by a Tune planet", 96, up.to_vec()),
        ("C5 square", 72, vec![]),
        ("C3 square", 48, vec![]),
    ];
    let mut lines = vec![
        "Folded partials of one still particle, Wave 100 % (budget −60 dB re harmonics)"
            .to_string(),
    ];
    let mut failures = Vec::new();
    for rate in [44100.0_f32, 48000.0] {
        for (name, key, extra) in &cases {
            let mut rig = Rig::at_rate(still(1.0, extra), rate);
            rig.on(*key, 127);
            rig.render(0.3);
            let (l, _) = rig.render(1.0);
            let semis = extra
                .iter()
                .find(|e| e.0 == "P1 Far" && extra[0].1 == 2.0)
                .map_or(0.0, |e| 24.0 * e.1 as f64);
            let f0 = hz(*key) * 2f64.powf(semis / 12.0);
            let a = aliasing(&l, rate as f64, f0);
            lines.push(format!(
                "  {:>5} kHz {name:<28} folded {:7.1} dB, loudest folded {:7.1} dB",
                rate / 1000.0,
                a.folded_db,
                a.folded_worst_db
            ));
            if a.folded_db > -60.0 {
                failures.push(format!("{name} at {rate}: {:.1} dB", a.folded_db));
            }
        }
    }
    report("aliasing", &lines);
    assert!(failures.is_empty(), "{failures:?}");
}

// ── Determinism ────────────────────────────────────────────────────────────────────

fn script() -> Vec<Note> {
    vec![
        (0.0, 60, 100, 1.0),
        (0.3, 67, 80, 1.2),
        (0.9, 72, 110, 0.4),
        (1.5, 60, 90, 0.5),
    ]
}

fn every_role_and_defaults() -> Vec<(String, Vec<f32>)> {
    let mut sets = vec![("defaults".to_string(), defaults())];
    for name in preset_names() {
        sets.push((name.clone(), preset(&name)));
    }
    sets
}

#[test]
fn the_same_notes_render_bit_identical_at_any_block_size() {
    for (name, values) in every_role_and_defaults() {
        let reference = play(values.clone(), &script(), 3.0);
        for block in [1, 7, 64, 1000, 4096] {
            let mut rig = Rig::new(values.clone());
            rig.block = block;
            assert!(
                play_on(&mut rig, &script(), 3.0) == reference,
                "{name}: block {block} differs"
            );
        }
        let mut rig = Rig::new(values.clone());
        rig.random = Some(99);
        assert!(
            play_on(&mut rig, &script(), 3.0) == reference,
            "{name}: random blocks differ"
        );
    }
}

#[test]
fn reset_plays_exactly_like_a_fresh_instance() {
    for (name, values) in every_role_and_defaults() {
        let fresh = play(values.clone(), &script(), 3.0);
        let mut rig = Rig::new(values.clone());
        // Play something else, move every param, then reset mid-sound.
        play_on(&mut rig, &[(0.0, 50, 127, 5.0), (0.2, 80, 60, 5.0)], 1.0);
        let saved = rig.values.clone();
        for v in rig.values.iter_mut() {
            *v *= 0.5;
        }
        rig.render(0.1);
        rig.values = saved;
        rig.render(0.1);
        rig.reset();
        assert!(
            play_on(&mut rig, &script(), 3.0) == fresh,
            "{name}: reset() leaves something behind"
        );
    }
}

#[test]
fn the_same_note_and_seed_repeat_and_another_seed_differs() {
    // Vary off, and planets still (orbiting planets are elsewhere the second time).
    let mut v = preset("Arp Cloud");
    v[id_of("Release") as usize] = 0.1;
    v[id_of("Vary") as usize] = 0.0;
    v[id_of("Orbits") as usize] = 0.0;
    let (l, _) = play(v.clone(), &[(0.0, 60, 100, 1.0), (2.0, 60, 100, 1.0)], 4.0);
    let n = RATE as usize;
    assert!(l[..2 * n] == l[2 * n..], "a repeated note sounds different");
    v[id_of("Seed") as usize] = 2.0;
    let (other, _) = play(v, &[(0.0, 60, 100, 1.0)], 2.0);
    assert!(other != l[..2 * n], "Seed changes nothing");
}

#[test]
fn vary_gives_a_repeated_note_a_new_cloud_and_still_resets_to_the_same_take() {
    let mut v = preset("Arp Cloud");
    v[id_of("Release") as usize] = 0.1;
    v[id_of("Orbits") as usize] = 0.0;
    v[id_of("Vary") as usize] = 1.0;
    let notes = [(0.0, 60, 100, 1.0), (2.0, 60, 100, 1.0)];
    let (l, _) = play(v.clone(), &notes, 4.0);
    let n = RATE as usize;
    assert!(
        l[..2 * n] != l[2 * n..],
        "Vary on, but the note repeats exactly"
    );
    let mut rig = Rig::new(v.clone());
    play_on(&mut rig, &notes, 4.0);
    rig.reset();
    assert!(
        play_on(&mut rig, &notes, 4.0).0 == l,
        "after reset() the take differs"
    );
}

#[test]
fn a_black_hole_holds_its_particles_while_the_key_is_down() {
    // The riser: its shell falls in within about 4 s, then hangs until note-off.
    let mut rig = Rig::new(preset("Event Horizon"));
    rig.on(57, 110);
    rig.render(7.0);
    let held = rig.plugin.live()[0];
    rig.off(57);
    rig.render(0.1);
    let after = rig.plugin.live()[0];
    assert_eq!(held, 48, "particles were swallowed while the key was down");
    assert_eq!(after, 0, "the hole let them go at note-off");
}

// ── The listener ───────────────────────────────────────────────────────────────────

/// The camera of design §5, written out again here so the test doesn't trust the
/// plugin's own geometry: eye (0, 0.9, 2.6), looking at the emitter, up +y, a 60° wide
/// view whose edges are the speakers: pan = clamp(sin(azimuth) / sin 30°).
fn expected_pan(x: f32, y: f32, z: f32) -> f64 {
    let eye = [0.0_f64, 0.9, 2.6];
    let len = (eye[1] * eye[1] + eye[2] * eye[2]).sqrt();
    let forward = [0.0, -eye[1] / len, -eye[2] / len];
    // right = forward × up = (−f_z, 0, f_x), normalised (forward is not horizontal).
    let across = (forward[0] * forward[0] + forward[2] * forward[2]).sqrt();
    let right = [-forward[2] / across, 0.0, forward[0] / across];
    let rel = [x as f64 - eye[0], y as f64 - eye[1], z as f64 - eye[2]];
    let cx = rel[0] * right[0] + rel[1] * right[1] + rel[2] * right[2];
    let cz = rel[0] * forward[0] + rel[1] * forward[1] + rel[2] * forward[2];
    (cx / (cx * cx + cz * cz).sqrt() / 30f64.to_radians().sin()).clamp(-1.0, 1.0)
}

#[test]
fn a_single_particle_is_heard_where_it_is_shown() {
    // One particle on a circular orbit in the plane, radius 0.6.
    let (gm, r, eps) = (0.8_f64, 0.6_f64, 0.08_f64);
    let circular = (gm * r * r / (r * r + eps * eps).powf(1.5)).sqrt();
    let mut v = still(0.0, &[]);
    for (name, value) in [
        ("Gravity", gm as f32),
        ("Speed", circular as f32),
        ("Spin", 1.0),
        ("Pattern", 1.0),
        ("Tilt", 0.0),
        ("Spread", 0.0),
        ("Radius", r as f32),
        ("Space", 1.0),
    ] {
        v[id_of(name) as usize] = value;
    }
    let mut rig = Rig::new(v);
    rig.on(60, 100);
    let mut audio = (Vec::new(), Vec::new());
    let mut shown = Vec::new();
    for _ in 0..(8.0 * RATE / 1024.0) as usize {
        let (l, r) = rig.render_frames(1024);
        audio.0.extend(l);
        audio.1.extend(r);
        let view = rig.plugin.particles_view();
        let at = view
            .chunks(PARTICLE_FLOATS)
            .take(PARTICLES)
            .find(|p| p[3] != 0.0)
            .expect("the particle is shown");
        shown.push((audio.0.len(), expected_pan(at[0], at[1], at[2])));
    }
    let (mut worst, mut span) = (0.0_f64, (1.0_f64, -1.0_f64));
    for &(t, pan) in shown.iter().skip(2) {
        // The view shows the state the last chunk ramped to, which the audio reached
        // at sample t: centre the window there.
        let (a, b) = (t - 256, (t + 256).min(audio.0.len()));
        if b - a < 512 {
            continue;
        }
        let heard = position(&audio.0[a..b], &audio.1[a..b]);
        worst = worst.max((heard - pan).abs());
        span = (span.0.min(pan), span.1.max(pan));
    }
    report(
        "stereo",
        &[format!(
            "One orbiting particle: heard position vs shown x, worst error {worst:.4} (budget 0.02), pans covered {:.2} … {:.2}",
            span.0, span.1
        )],
    );
    assert!(span.1 - span.0 > 0.5, "the orbit hardly moved: {span:?}");
    assert!(worst < 0.02, "{worst}");
}

// ── Planets on the filter ──────────────────────────────────────────────────────────

#[test]
fn cutoff_and_resonance_planets_move_the_voice_filter() {
    use nxs_analysis::spectral::{peak, share_above};
    // One still square particle at C3 through a 1 kHz low-pass; one planet sits on it,
    // its Far = Near, so it acts on the particle wherever it is.
    let take = |kind: f32, amount: f32| {
        let mut v = still(1.0, &[]);
        for (name, value) in [
            ("Cutoff", 1000.0),
            ("Resonance", 0.1),
            ("Key Track", 0.0),
            ("Space", 0.0),
            ("P1 Type", kind),
            ("P1 Far", amount),
            ("P1 Near", amount),
            ("P1 Pull", 0.0),
        ] {
            v[id_of(name) as usize] = value;
        }
        let mut rig = Rig::new(v);
        rig.on(48, 100);
        rig.render(0.3);
        rig.render(1.0).0
    };
    let plain = take(0.0, 0.0);
    let closed = take(8.0, -0.5); // Cutoff: −2 octaves
    let ringing = take(9.0, 0.85); // Resonance: 0.1 → 0.95
    // The energy above 400 Hz (the 3rd harmonic up), in dB of the whole.
    let above = |x: &[f32]| 10.0 * share_above(x, RATE as f64, 400.0).max(1e-12).log10();
    let (c0, c1) = (above(&plain), above(&closed));
    let crest = peak(&ringing, RATE as f64, (200.0, 5000.0), 60.0);
    report(
        "filter-planets",
        &[format!(
            "Filter planets: energy above 400 Hz {c0:.1} dB → {c1:.1} dB with a Cutoff planet at −50 % (−2 oct, budget ≥ 6 dB less); with a Resonance planet the spectrum peaks at {crest:.0} Hz (cutoff 1 kHz)"
        )],
    );
    assert!(
        c1 < c0 - 6.0,
        "the Cutoff planet hardly closed the filter: {c0:.1} → {c1:.1} dB"
    );
    assert!(
        (800.0..1250.0).contains(&crest),
        "no resonant peak at the cutoff: {crest:.0} Hz"
    );
}
