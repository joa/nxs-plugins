//! What the host's performance check provokes: every param automated at once, and the
//! silence after a note.

mod common;
use common::*;

struct Lcg(u32);
impl Lcg {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

fn peak(l: &[f32], r: &[f32]) -> f32 {
    l.iter().chain(r).fold(0.0_f32, |m, x| m.max(x.abs()))
}

/// Every param jumps to a random value within its range, block after block, under four
/// loud notes. Two things made this explode, both fixed:
/// - +227 dBFS: a sine-to-square ramp of the soft square's δ² ending a rounding error
///   below 0, so it divided by ~1e-15 (`bank.rs`);
/// - +12.6 dBFS: the cloud's level set from what Count/Rate/Life/Mode expect, not from
///   the particles alive, so 48 live particles could each jump to nearly full gain
///   (`cloud.rs`).
///
/// About +4 dBFS is left. That is the gain staging, not a fault: held still, five Level
/// planets at +100 % with Volume +6 dB reach +42.6 dBFS. The bound catches either bug.
#[test]
fn automating_every_param_stays_bounded() {
    let specs = param_specs();
    let mut worst = 0.0_f32;
    for seed in 1..=4 {
        let mut rng = Lcg(seed);
        let mut rig = Rig::new(defaults());
        rig.block = 128;
        for round in 0..40u32 {
            let keys: Vec<u8> = (0..4)
                .map(|k| 48 + ((round * 7 + k * 5) % 36) as u8)
                .collect();
            for &k in &keys {
                rig.on(k, 127);
            }
            for _ in 0..30 {
                for (&id, &(_, min, max, _)) in &specs {
                    rig.values[id as usize] = (min + (max - min) * rng.unit() as f64) as f32;
                }
                let (l, r) = rig.render_frames(128);
                worst = worst.max(peak(&l, &r));
            }
            for &k in &keys {
                rig.off(k);
            }
        }
    }
    let db = 20.0 * worst.max(1e-12).log10();
    println!("automation stress: peak {db:+.1} dBFS");
    assert!(worst.is_finite() && db <= 9.0, "peak {db:+.1} dBFS");
}

/// A voice whose particles are all gone and whose filter has rung out ends at once,
/// not when its amp release does: an empty voice costs as much as a sounding one, and
/// a host times the silence after a note against the silence before it. Swarm's
/// particles live 0.9 s; its release is 3.5 s.
#[test]
fn a_spent_voice_ends_before_its_release() {
    let mut rig = Rig::new(preset("Swarm"));
    for k in [48, 55, 60, 64] {
        rig.on(k, 110);
    }
    rig.render(2.0);
    for k in [48, 55, 60, 64] {
        rig.off(k);
    }
    // Particles live 0.9 s and fade over 10 ms; give the filter 0.5 s to ring out.
    let mut seconds = 0.0;
    while rig.plugin.busy_voices() > 0 && seconds < 5.0 {
        rig.render(0.05);
        seconds += 0.05;
    }
    println!("Swarm: every voice ended {seconds:.2} s after note-off");
    assert!(
        seconds <= 1.5,
        "voices still busy {seconds:.2} s after note-off"
    );
    // And what they cut was silence: all that follows is the DC blocker settling
    // (measured 1.6e-6), below −100 dB.
    let (l, r) = rig.render(1.0);
    assert!(peak(&l, &r) < 1e-5, "{}", peak(&l, &r));
}
