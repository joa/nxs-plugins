//! Silent tails end on exact zero.
//!
//! Wasm has no flush-to-zero mode, and arithmetic on denormal floats is many times
//! slower. A recursive state left to decay on its own doesn't pass through the denormal
//! range and out: it settles there and cycles, so a plugin doing nothing audible
//! becomes expensive. Each shared state below gets an impulse, then a minute of
//! silence, and must then hold exactly zero.

use nxs_dsp::biquad::{Biquad, Coefficients, Shape};
use nxs_dsp::{Adsr, AdsrSettings, Envelope, KWeighting, Svf, SvfCoefficients};

const RATE: f32 = 48000.0;
const MINUTE: usize = 60 * 48000;

#[test]
fn svf_tail_reaches_zero() {
    let c = SvfCoefficients::resonance(1000.0, 50.0, RATE);
    let mut svf = Svf::default();
    svf.tick(1.0, c);
    for _ in 0..MINUTE {
        svf.tick(0.0, c);
    }
    let out = svf.tick(0.0, c);
    assert_eq!((out.lp, out.bp, out.hp), (0.0, 0.0, 0.0));
}

#[test]
fn biquad_tail_reaches_zero() {
    let shape = Shape::Bell {
        hz: 100.0,
        q: 4.0,
        db: 6.0,
    };
    let mut biquad = Biquad::new(Coefficients::matched(shape, RATE as f64));
    biquad.tick(1.0);
    for _ in 0..MINUTE {
        biquad.tick(0.0);
    }
    assert_eq!(biquad.tick(0.0), 0.0);
}

#[test]
fn k_weighting_tail_reaches_zero() {
    // In f64 the last rounding leaves a tiny limit cycle (about 1e-19) instead of
    // zero. That is a normal number in f64 and in f32, so it costs nothing; what must
    // never appear is a denormal, in either width.
    let mut weighting = KWeighting::new(RATE as f64);
    weighting.tick(1.0);
    for i in 0..MINUTE {
        let y = weighting.tick(0.0);
        assert!(
            !y.is_subnormal() && !(y as f32).is_subnormal(),
            "denormal {y:e} at {i}"
        );
    }
}

#[test]
fn envelope_lands_on_a_sustain_of_zero() {
    let settings = AdsrSettings {
        attack: 0.001,
        decay: 0.01,
        sustain: 0.0,
        release: 0.1,
        looping: false,
    };
    let adsr = Adsr::new(settings, RATE);
    let mut envelope = Envelope::default();
    envelope.gate_on();
    for _ in 0..10 * 48000 {
        envelope.tick(&adsr);
    }
    assert_eq!(
        envelope.level(),
        0.0,
        "a held key at Sustain 0 must not idle on denormals"
    );
}
