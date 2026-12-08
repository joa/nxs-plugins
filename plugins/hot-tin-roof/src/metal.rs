//! METAL: a struck metal object as a few modes, each a decaying sinusoid.
//!
//! Phase 0 measured metallic hits in the music (`docs/rhythm-machine/phase0.md` §5):
//! a median of 5 partials (p90 8), off any even spacing in three hits of four, each
//! decaying on its own. That is a modal voice, so this one rings Whiskers' modal lanes
//! (`nxs_dsp::modal`): up to 12 modes, three `F4` lanes, struck by one impulse plus a
//! short tick of noise for the contact.
//!
//! **Materials.** Frequencies are copied from measured tables (cited at each one);
//! relative decays from the same tables where they give them. Where they don't, the
//! damping ratio is taken as equal for every mode (T60 ∝ 1/f), marked *E* in the doc.
//! Tune moves the whole table in semitones (0 = the measured object), Decay sets the
//! T60 of the mode that carries the pitch.
//!
//! **Vary** makes each hit a slightly different strike of the same object: each mode's
//! frequency ±0.6 % (where the stick lands) and decay ±30 % (how it hangs), both from
//! the literature (`phase0.md` §5); the whole pitch ±0.3 semitone (how hard) and each
//! mode's level ±3 dB (where it is struck). Phase 0 proposed ±1 semitone and ±6 dB,
//! both estimates; measured, they made a bell's hits differ by up to 19 dB (p95), far
//! past the 6 dB that still reads as the same sound, so they were narrowed until every
//! material stays inside it (tests/proof.rs). At 0 every hit is the same, sample for
//! sample.

use nxs_dsp::Noise;
use nxs_dsp::drums::parts::{Decay, HighPass, Voice};
use nxs_dsp::hash::Draw;
use nxs_dsp::materials::Material;
use nxs_dsp::modal::{LANE, Lane, SILENT_ENERGY, pole};

/// Modes a hit rings at most: three lanes of four.
pub const MAX_MODES: usize = 12;
const LANES: usize = MAX_MODES / LANE;

/// Vary's bounds at 100 % (sources and the measured narrowing in the module doc).
pub const VARY_MODE_RATIO: f32 = 0.006;
pub const VARY_PITCH_SEMITONES: f32 = 0.3;
pub const VARY_DECAY: f32 = 0.30;
pub const VARY_LEVEL_DB: f32 = 3.0;

/// The strike's noise tick: its length and the high-pass under it.
const TICK_SECONDS: f32 = 0.0015;
const TICK_HIGH_PASS_HZ: f32 = 2000.0;
const TICK_LEVEL: f32 = 0.25;
/// Each mode's amplitude: shared out so a struck object peaks near 0.6.
const RING_LEVEL: f32 = 0.6;
/// Relative decays are kept within these factors of the pitch mode's.
const RELATIVE_DECAY: (f64, f64) = (0.1, 4.0);
/// Energy is checked this often (samples counted from the strike, so it is the same
/// in every block size).
const CHECK_EVERY: u32 = 32;
/// The strike's noise when Vary is 0: the same tick every hit.
const FIXED_SEED: u32 = 0x7E7A1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Bell,
    Triangle,
    Splash,
    Tube,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Bell, Kind::Triangle, Kind::Splash, Kind::Tube];

    pub fn from_param(v: f32) -> Self {
        Self::ALL[v.round().clamp(0.0, 3.0) as usize]
    }
}

/// A material as the voice plays it: (frequency in Hz, T60 relative to the pitch
/// mode's) per mode.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    pub modes: [(f64, f64); MAX_MODES],
    pub len: usize,
}

/// M. Stanciu et al., "Dynamic Analysis of the Musical Triangles—Experimental and
/// Numerical Approaches", Applied Sciences 12 (2022) 6275, Table 3 p. 10: steel
/// triangle T1, its measured modes and spectral peak (Hz). One damping ratio for the
/// whole signal (ξ ≈ 0.0103), so T60 ∝ 1/f. Pitch: the 997.3 Hz mode.
const TRIANGLE: (&[f64], usize) = (&[159.4, 997.3, 1531.3, 1657.1], 1);

/// E. Brezas et al., "Vibrational Analysis of a Splash Cymbal by Experimental
/// Measurements and Parametric CAD-FEM Simulations", Vibration 7 (2024) 146–160,
/// Table 3 p. 154: an 8″ splash, modes (2,0) … (5,1) (Hz). Damping only as a plot:
/// equal damping ratios assumed (E). Pitch: the (4,0) mode, mid-table (E).
const SPLASH: (&[f64], usize) = (
    &[
        210.0, 555.0, 1040.0, 1520.0, 1630.0, 1740.0, 1760.0, 1825.0, 1885.0, 2030.0,
    ],
    2,
);

/// J. Pan, P. Bergmann, "An experimental study of acoustical properties of tubular
/// tower bells", ICA 2010, paper p1020, Table A2 p. 7: brass tube B1, modes (1,1) …
/// (1,10) (Hz). No damping given: equal damping ratios assumed (E). Pitch: the strike
/// note sits near f(1,4)/2, so the (1,4) mode carries it.
const TUBE: (&[f64], usize) = (
    &[
        66.0, 177.0, 338.0, 543.0, 787.0, 1058.0, 1355.0, 1673.0, 2007.0, 2356.0,
    ],
    3,
);

impl Table {
    pub fn of(kind: Kind) -> Self {
        let mut t = Table {
            modes: [(0.0, 0.0); MAX_MODES],
            len: 0,
        };
        let equal_damping = |(hz, pitch): (&[f64], usize), t: &mut Table| {
            for (k, &f) in hz.iter().enumerate() {
                t.modes[k] = (f, hz[pitch] / f);
            }
            t.len = hz.len();
        };
        match kind {
            // Carvalho, Debut & Antunes (2021), already Whiskers' Metal: frequencies
            // and per-mode damping as measured.
            Kind::Bell => {
                let m = Material::Metal.measured();
                let reference = m.modes[Material::Metal.pitch_mode()].1;
                for (k, &(hz, t60)) in m.as_slice().iter().enumerate().take(MAX_MODES) {
                    t.modes[k] = (hz, t60 / reference);
                }
                t.len = m.len.min(MAX_MODES);
            }
            Kind::Triangle => equal_damping(TRIANGLE, &mut t),
            Kind::Splash => equal_damping(SPLASH, &mut t),
            Kind::Tube => equal_damping(TUBE, &mut t),
        }
        for mode in &mut t.modes[..t.len] {
            mode.1 = mode.1.clamp(RELATIVE_DECAY.0, RELATIVE_DECAY.1);
        }
        t
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MetalSettings {
    pub kind: Kind,
    /// Semitones from the measured object.
    pub tune: f32,
    /// T60 of the pitch mode, seconds.
    pub decay: f32,
    /// 0..1.
    pub vary: f32,
    /// The hit's own randomness (from the sequencer's hash).
    pub key: u64,
}

impl Default for MetalSettings {
    fn default() -> Self {
        Self {
            kind: Kind::Bell,
            tune: 0.0,
            decay: 0.17,
            vary: 0.0,
            key: 0,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Metal {
    lanes: [Lane; LANES],
    used: usize,
    /// The impulse is still to come (the strike's first sample).
    strike: bool,
    tick: Decay,
    noise: Noise,
    high: HighPass,
    since: u32,
    ringing: bool,
}

impl Default for Metal {
    fn default() -> Self {
        Self {
            lanes: [Lane::default(); LANES],
            used: 0,
            strike: false,
            tick: Decay::default(),
            noise: Noise::new(FIXED_SEED),
            high: HighPass::default(),
            since: 0,
            ringing: false,
        }
    }
}

impl Voice for Metal {
    type Settings = MetalSettings;

    fn start(&mut self, s: &MetalSettings, rate: f32) {
        let table = Table::of(s.kind);
        let vary = s.vary.clamp(0.0, 1.0);
        let mut draw = Draw::from_state(s.key);
        // Draws are taken in a fixed order whatever Vary is, so turning Vary up only
        // widens the same strike, it never reshuffles which hit gets which.
        let pitch = 2f32.powf((s.tune + vary * VARY_PITCH_SEMITONES * draw.signed()) / 12.0);
        let level = RING_LEVEL / (table.len as f32).sqrt();
        for lane in &mut self.lanes {
            *lane = Lane::default();
        }
        for (k, &(hz, relative)) in table.modes[..table.len].iter().enumerate() {
            let ratio = 1.0 + vary * VARY_MODE_RATIO * draw.signed();
            let decay = 1.0 + vary * VARY_DECAY * draw.signed();
            let db = vary * VARY_LEVEL_DB * draw.signed();
            let f = hz as f32 * pitch * ratio;
            let t60 = s.decay * relative as f32 * decay;
            let gain = level * 10f32.powf(db / 20.0);
            self.lanes[k / LANE].tune(k % LANE, pole(f, t60, rate), gain, 1.0);
        }
        self.used = table.len.div_ceil(LANE);
        self.strike = true;
        self.tick.start(TICK_SECONDS, rate);
        let seed = if vary > 0.0 {
            (draw.next_u64() >> 32) as u32
        } else {
            FIXED_SEED
        };
        self.noise = Noise::new(seed);
        self.high.set(TICK_HIGH_PASS_HZ, rate);
        self.high.reset();
        self.since = 0;
        self.ringing = true;
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        if !self.ringing {
            return 0.0;
        }
        // The impulse: y = g·sin(ωn) from the next sample on, so the ring starts at 0.
        let x = if self.strike { 1.0 } else { 0.0 };
        self.strike = false;
        let mut out = 0.0;
        for lane in &mut self.lanes[..self.used] {
            out += lane.ring(x);
        }
        if self.tick.is_active() {
            let n = self.noise.white();
            out += TICK_LEVEL * self.high.tick(n) * self.tick.tick();
        }
        self.since += 1;
        if self.since.is_multiple_of(CHECK_EVERY) && !self.tick.is_active() {
            let energy: f32 = self.lanes[..self.used]
                .iter()
                .map(|l| l.energy().iter().sum::<f32>())
                .sum();
            if energy.is_nan() || energy < SILENT_ENERGY {
                // Silent (or broken): stop for good.
                self.stop();
            }
        }
        out
    }

    fn is_active(&self) -> bool {
        self.ringing
    }

    fn stop(&mut self) {
        self.ringing = false;
        self.tick.stop();
        for lane in &mut self.lanes {
            lane.silence();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(s: &MetalSettings, n: usize) -> Vec<f32> {
        let mut m = Metal::default();
        m.start(s, 48000.0);
        (0..n).map(|_| m.tick()).collect()
    }

    #[test]
    fn tables_put_the_pitch_mode_at_relative_decay_one() {
        for kind in Kind::ALL {
            let t = Table::of(kind);
            assert!(t.len >= 4 && t.len <= MAX_MODES, "{kind:?}");
            assert!(
                t.modes[..t.len].iter().any(|m| (m.1 - 1.0).abs() < 1e-9),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn vary_zero_repeats_exactly_and_vary_changes_hits() {
        let a = MetalSettings {
            key: 1,
            ..MetalSettings::default()
        };
        let b = MetalSettings { key: 2, ..a };
        assert_eq!(render(&a, 4800), render(&b, 4800));
        let va = MetalSettings { vary: 1.0, ..a };
        let vb = MetalSettings { vary: 1.0, ..b };
        assert_ne!(render(&va, 4800), render(&vb, 4800));
        assert_eq!(render(&va, 4800), render(&va, 4800));
    }

    #[test]
    fn it_rings_down_and_stops() {
        let s = MetalSettings {
            decay: 0.1,
            kind: Kind::Tube,
            ..MetalSettings::default()
        };
        let mut m = Metal::default();
        m.start(&s, 48000.0);
        let mut peak = 0f32;
        for _ in 0..48000 * 3 {
            peak = peak.max(m.tick().abs());
        }
        assert!(!m.is_active());
        assert!(peak > 0.1 && peak < 1.5, "{peak}");
    }
}
