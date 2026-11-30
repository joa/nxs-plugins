//! What the engine does, natively: pitch on the 2A03's grid, macros, voices, presets,
//! silence. The sound budgets are in tests/budgets.rs.

mod common;

use common::*;
use nxs_analysis::harmonics::{Spectrum, refine_f0};

fn pitch(samples: &[f32], guess: f64) -> f64 {
    let s = Spectrum::of(samples, RATE as f64);
    refine_f0(&s, guess, RATE as f64)
}

/// The pulse's pitch for a key, as the chip makes it: the rounded 11-bit period.
fn chip_hz(key: u8) -> f64 {
    let t = (1_789_773.0 / (16.0 * hz(key)) - 1.0).round();
    1_789_773.0 / (16.0 * (t + 1.0))
}

fn plain_pulse() -> Rig {
    let mut values = defaults();
    let mut rig = Rig::new(std::mem::take(&mut values));
    rig.set("LFO 1 Pitch", 0.0);
    // A plain held 50 % pulse: no macros.
    rig.state(&[("vol", ""), ("arp", ""), ("pitch", ""), ("duty", "")]);
    rig
}

#[test]
fn a_held_pulse_sits_on_the_period_grid() {
    for key in [45u8, 69, 96] {
        let mut rig = plain_pulse();
        rig.on(key, 127);
        let (l, _) = rig.render(1.5);
        let f = pitch(&l[12000..], hz(key));
        let expected = chip_hz(key);
        let cents = 1200.0 * (f / expected).log2();
        assert!(
            cents.abs() < 0.1,
            "key {key}: {f:.3} Hz, chip {expected:.3}, {cents:.3} ct"
        );
    }
}

#[test]
fn fine_pitch_leaves_the_grid_for_equal_temperament() {
    let mut rig = plain_pulse();
    rig.set("Fine Pitch", 1.0);
    rig.on(96, 127); // C7: the grid is 14.5 cents sharp here
    let (l, _) = rig.render(1.5);
    let f = pitch(&l[12000..], hz(96));
    let cents = 1200.0 * (f / hz(96)).log2();
    assert!(cents.abs() < 0.5, "{f} Hz, {cents} ct");
}

#[test]
fn silence_after_release_is_exact_and_frees_the_voice() {
    let mut rig = Rig::new(defaults());
    rig.on(60, 100);
    rig.render(0.3);
    rig.off(60);
    rig.render(3.0);
    assert_eq!(rig.plugin.voices_sounding(), 0);
    let (l, r) = rig.render(0.5);
    assert!(l.iter().chain(&r).all(|&s| s == 0.0));
}

#[test]
fn eight_voices_play_and_a_ninth_steals() {
    let mut rig = Rig::new(defaults());
    for k in 0..9 {
        rig.on(48 + 3 * k, 100);
    }
    rig.render(0.2);
    assert_eq!(rig.plugin.voices_sounding(), 8);
}

/// Eight notes struck in one block, every preset: under 0 dBFS (DESIGN.md §7.8).
#[test]
fn every_preset_sounds_with_headroom() {
    let chord = [48u8, 52, 55, 60, 64, 67, 71, 72];
    for name in preset_names() {
        let mut rig = Rig::new(preset(&name));
        let mut peak = 0.0_f32;
        for k in chord {
            rig.on(k, 127);
        }
        let (l, r) = rig.render(1.0);
        for k in chord {
            rig.off(k);
        }
        let (l2, r2) = rig.render(1.0);
        for s in l.iter().chain(&r).chain(&l2).chain(&r2) {
            peak = peak.max(s.abs());
        }
        println!("{name}: peak {:.1} dBFS", 20.0 * peak.log10());
        assert!(peak > 0.01, "{name} is silent");
        assert!(peak < 1.0, "{name} clips: {peak}");
    }
}

#[test]
fn the_volume_macro_steps_once_per_tick() {
    let mut rig = plain_pulse();
    rig.state(&[
        ("vol", "15 0 15 0 15 0 15 0"),
        ("arp", ""),
        ("pitch", ""),
        ("duty", ""),
    ]);
    rig.on(69, 127);
    let (l, _) = rig.render(0.2);
    // Count 2 ms windows with the pulse swinging, across the first 8 ticks (133 ms at
    // 60.1 Hz). The swing, not the level: the console's high-pass leaves slow tails.
    let window = (RATE / 500.0) as usize;
    let loud: Vec<bool> = l[..133 * window / 2]
        .chunks(window)
        .map(|w| {
            let (lo, hi) = w
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), &s| (a.min(s), b.max(s)));
            hi - lo > 0.05
        })
        .collect();
    let mut runs = 1;
    for i in 1..loud.len() {
        if loud[i] != loud[i - 1] {
            runs += 1;
        }
    }
    assert!((7..=9).contains(&runs), "{runs} runs");
}

#[test]
fn an_arpeggio_macro_moves_the_pitch_in_semitones() {
    let mut rig = plain_pulse();
    rig.state(&[("vol", ""), ("arp", "12"), ("pitch", ""), ("duty", "")]);
    rig.on(57, 127);
    let (l, _) = rig.render(1.5);
    let f = pitch(&l[12000..], hz(69));
    assert!((1200.0 * (f / chip_hz(69)).log2()).abs() < 0.1, "{f}");
}

#[test]
fn mono_slide_moves_toward_the_new_key_over_ticks() {
    let mut rig = plain_pulse();
    rig.set("Voices", 1.0);
    rig.set("Glide", 2.0);
    rig.set("Slide Speed", 4.0);
    rig.on(57, 127);
    rig.render(0.3);
    rig.on(69, 127);
    // 4 period units a tick from 507 to 253: about a second. After 0.4 s the pitch is
    // between the two keys (counted in rising zero crossings over the last 50 ms).
    let (l, _) = rig.render(0.4);
    let tail = &l[l.len() - 2400..];
    let rises = tail
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count() as f64;
    let f = rises / 0.05;
    assert!(f > chip_hz(57) * 1.1 && f < chip_hz(69) * 0.9, "{f}");
    // The rest of the slide takes about 0.6 s; then it sits on the key's period.
    let (l, _) = rig.render(2.0);
    let f = pitch(&l[48000..], hz(69));
    assert!((1200.0 * (f / chip_hz(69)).log2()).abs() < 0.1, "{f}");
}

#[test]
fn output_is_finite_for_extreme_settings_and_any_block_size() {
    let specs = param_specs();
    let mut seed = 12345u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32
    };
    for round in 0..12 {
        let mut values = defaults();
        for (id, (_, min, max, _)) in &specs {
            let pick = random();
            values[*id as usize] = if pick < 0.3 {
                *min as f32
            } else if pick < 0.6 {
                *max as f32
            } else {
                (*min + random() as f64 * (*max - *min)) as f32
            };
        }
        let mut rig = Rig::new(values);
        rig.state(&[
            ("vol", "15 | 3 / 0"),
            ("arp", "-96 96"),
            ("pitch", "127 -127"),
            ("duty", "3 0"),
        ]);
        for (i, block) in [1usize, 7, 64, 4096, 333].iter().enumerate() {
            rig.block = *block;
            rig.on(20 + 13 * (round + i as u8), 1 + 30 * i as u8);
            rig.render(0.15);
            rig.off(20 + 13 * (round + i as u8));
        }
        let (l, r) = rig.render(0.2);
        assert!(l.iter().chain(&r).all(|s| s.abs() <= 4.0));
    }
}

#[test]
fn switching_to_mono_while_keys_are_held_leaves_no_note_stuck() {
    for (param, value) in [("Voices", 1.0), ("Arp Mode", 2.0)] {
        let mut rig = Rig::new(defaults());
        for k in [60u8, 64, 67] {
            rig.on(k, 100);
        }
        rig.render(0.2);
        rig.set(param, value);
        rig.render(0.1);
        for k in [60u8, 64, 67] {
            rig.off(k);
        }
        rig.render(3.0);
        assert_eq!(
            rig.plugin.voices_sounding(),
            0,
            "{param}: notes left sounding"
        );
    }
}
