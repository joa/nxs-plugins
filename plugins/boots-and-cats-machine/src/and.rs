//! AND: the hi-hat, closed or open; a closed hit chokes an open one.
//!
//! **Machine end.** The classic analog metallic hat: six square oscillators at
//! unrelated frequencies, summed into a dense, clangorous cluster, band-passed high
//! and high-passed again so only the shimmer is left, through a fast decay. The
//! squares are band-limited by MinBLEP (a band-limited step with no latency), so the cluster doesn't fold back below the
//! band it is filtered to.
//!
//! ```text
//!  6 × square ─► Σ ─► band-pass (≈7.1 kHz) ─► high-pass ─► × decay ─►
//! ```
//!
//! **Mouth end.** "ts": an alveolar release (a short broadband burst as the tongue tip
//! leaves the ridge) running into a sibilant: hiss shaped by the narrow channel and
//! the front teeth, which put its energy above 1.6 kHz with peaks at a few kHz. The
//! open hat is a longer, higher "tsss".
//!
//! Oscillator frequencies, filters, peaks and durations are cited in
//! `docs/boots-and-cats-machine.md`.

use nxs_dsp::minblep::{BlepPulse, MinBlep};
use nxs_dsp::{Noise, Svf, SvfCoefficients};

use crate::parts::{Decay, HighPass, Hiss, Voice};

/// Output level of each end, so the two peak alike at velocity 127 (a hat at
/// its target level in the mix; measured in test.mjs).
const MACHINE_LEVEL: f32 = 2.5;
const MOUTH_LEVEL: f32 = 1.0;

/// Machine: the six oscillators, Hz.
pub const OSCILLATORS: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 540.0, 800.0];
/// Machine: their duty cycle.
pub const DUTY: f32 = 0.4798;
/// Machine: the band-pass the hat is taken from, Hz, and its bandwidth.
pub const BAND_HZ: f32 = 7100.0;
const BAND_WIDTH_RATIO: f32 = 0.7;
/// Machine: the high-pass after it, Hz.
pub const HIGH_PASS_HZ: f32 = 6000.0;
/// Open hat decay as a multiple of the closed one (and Decay sets the closed one).
pub const MACHINE_OPEN_RATIO: f32 = 9.0;

/// Machine: samples the cluster and filters run before a hit sounds (1.3 ms).
const WARM_UP: usize = 64;

/// Mouth: the "t" release burst.
pub const T_BURST_SECONDS: f32 = 0.003;
/// Mouth: hiss lower edge, Hz.
pub const HISS_FLOOR_HZ: f32 = 1600.0;
/// Mouth: hiss peaks, closed and open, Hz.
pub const CLOSED_PEAKS: [f32; 2] = [3794.0, 4937.0];
pub const OPEN_PEAKS: [f32; 2] = [4883.0, 8289.0];
/// Mouth: closed "ts" length per second of the Decay knob (94 ms at the 50 ms default),
/// and the open one's multiple of it.
pub const MOUTH_LENGTH_PER_DECAY: f32 = 94.0 / 50.0;
pub const MOUTH_OPEN_RATIO: f32 = 410.0 / 94.0;

#[derive(Clone, Copy, Debug)]
pub struct AndSettings {
    pub morph: f32,
    /// 0..1: shifts the filters (machine) and the hiss peaks (mouth) down or up.
    pub tone: f32,
    /// The closed hat's time to −60 dB, seconds.
    pub decay: f32,
    pub open: bool,
}

#[derive(Clone, Copy)]
pub struct And {
    rate: f32,
    machine_gain: f32,
    mouth_gain: f32,
    // Machine: the oscillators run on between hits, as the circuit's do, so no two
    // hits are quite the same.
    oscillators: [BlepPulse; 6],
    table: &'static MinBlep,
    band: Svf,
    band_coefficients: SvfCoefficients,
    high: [HighPass; 2],
    decay: Decay,
    // Mouth.
    noise: Noise,
    burst: Decay,
    hiss: Hiss,
    floor: [HighPass; 2],
    peaks: [Svf; 2],
    peak_coefficients: [SvfCoefficients; 2],
}

impl Default for And {
    fn default() -> Self {
        let c = SvfCoefficients { g: 0.1, k: 1.0 };
        Self {
            rate: 48000.0,
            machine_gain: 0.0,
            mouth_gain: 0.0,
            // Spread start phases, as free-running oscillators would be.
            oscillators: [0.0, 0.37, 0.71, 0.13, 0.52, 0.89]
                .map(|phase| BlepPulse::new(0.0, DUTY, phase, 48000.0)),
            table: MinBlep::shared(),
            band: Svf::default(),
            band_coefficients: c,
            high: [HighPass::default(); 2],
            decay: Decay::default(),
            noise: Noise::new(0x7557),
            burst: Decay::default(),
            hiss: Hiss::default(),
            floor: [HighPass::default(); 2],
            peaks: [Svf::default(); 2],
            peak_coefficients: [c; 2],
        }
    }
}

impl And {
    /// The machine cluster alone, without decay or filters' reset: six squares, for
    /// the aliasing measurement. Advances the oscillators one sample.
    #[inline]
    pub fn cluster(&mut self) -> f32 {
        let mut sum = 0.0;
        for oscillator in &mut self.oscillators {
            sum += oscillator.tick(self.table);
        }
        sum * (1.0 / 6.0)
    }

    /// The machine hat without its decay: cluster and filters (for measurements).
    #[inline]
    pub fn held(&mut self) -> f32 {
        let x = self.cluster();
        let band = self.band.band(x, self.band_coefficients);
        let once = self.high[0].tick(band);
        self.high[1].tick(once)
    }

    /// Sets up the machine's oscillators and filters for `tone` without starting a hit.
    pub fn tune(&mut self, tone: f32, rate: f32) {
        self.rate = rate;
        for (oscillator, hz) in self.oscillators.iter_mut().zip(OSCILLATORS) {
            oscillator.increment = hz / rate;
        }
        let shift = tone_shift(tone);
        let band = (BAND_HZ * shift).min(0.45 * rate);
        self.band_coefficients = SvfCoefficients::resonance(band, BAND_WIDTH_RATIO * band, rate);
        for h in &mut self.high {
            h.set((HIGH_PASS_HZ * shift).min(0.4 * rate), rate);
        }
    }
}

/// Tone 0..1 moves the filters from 0.66× to 1.5× (half an octave either side).
fn tone_shift(tone: f32) -> f32 {
    2.0_f32.powf((tone.clamp(0.0, 1.0) - 0.5) * 1.17)
}

impl Voice for And {
    type Settings = AndSettings;

    fn start(&mut self, s: &AndSettings, rate: f32) {
        let morph = s.morph.clamp(0.0, 1.0);
        let (mouth, machine) = crate::parts::crossfade(morph);
        // Each end's level, set so both peak alike (measured; see the doc).
        self.mouth_gain = mouth * MOUTH_LEVEL;
        self.machine_gain = machine * MACHINE_LEVEL;
        self.tune(s.tone, rate);
        // On the circuit the oscillators and filters run all the time and only the VCA
        // opens on a hit. Running them a moment before the hit puts the filters where
        // a running circuit's would be, so the hat sounds from its first sample (six
        // squares can sum to exactly zero, and a filter starting from rest stays at
        // zero until they don't).
        if self.machine_gain > 0.0 {
            for _ in 0..WARM_UP {
                self.held();
            }
        }
        let machine_decay = if s.open {
            s.decay * MACHINE_OPEN_RATIO
        } else {
            s.decay
        };
        self.decay.start(machine_decay, rate);

        let shift = tone_shift(s.tone);
        let mut length = s.decay * MOUTH_LENGTH_PER_DECAY;
        if s.open {
            length *= MOUTH_OPEN_RATIO;
        }
        self.burst.start(T_BURST_SECONDS, rate);
        self.hiss.start(length, rate);
        for f in &mut self.floor {
            f.set(HISS_FLOOR_HZ, rate);
        }
        let peaks = if s.open { OPEN_PEAKS } else { CLOSED_PEAKS };
        for (c, hz) in self.peak_coefficients.iter_mut().zip(peaks) {
            let hz = (hz * shift).min(0.45 * rate);
            *c = SvfCoefficients::resonance(hz, 0.35 * hz, rate);
        }
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        let mut out = 0.0;
        if self.machine_gain > 0.0 && self.decay.is_active() {
            out += self.machine_gain * 2.5 * self.held() * self.decay.tick();
        }
        if self.mouth_gain > 0.0 && self.hiss.is_active() {
            let noise = self.noise.white();
            let burst = noise * self.burst.tick();
            let once = self.floor[0].tick(noise);
            let hiss = self.floor[1].tick(once);
            let shaped = self.peaks[0].band(hiss, self.peak_coefficients[0])
                + 0.8 * self.peaks[1].band(hiss, self.peak_coefficients[1]);
            out += self.mouth_gain * (0.5 * burst + 0.5 * shaped * self.hiss.tick());
        }
        out
    }

    fn is_active(&self) -> bool {
        (self.machine_gain > 0.0 && self.decay.is_active())
            || (self.mouth_gain > 0.0 && self.hiss.is_active())
    }

    fn stop(&mut self) {
        self.decay.stop();
        self.hiss.stop();
    }
}
