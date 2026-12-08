//! Small pieces every drum uses: decays, one-shot shapes and the slots that let a new
//! hit start while the last one fades.
//!
//! Every number with a source is cited in `docs/boots-and-cats-machine.md`; this file
//! holds none of them.

use crate::{Adsr, Envelope};

/// Below this a decay is silent (−100 dB) and snaps to exactly zero, so a finished
/// drum outputs true silence and never runs on denormals.
const SILENT: f32 = 1e-5;

/// An exponential decay that falls by 60 dB in its time, starting at 1.
///
/// `tick` returns the level *before* it decays, so a hit's first sample is at full
/// level: the onset lands on the sample the step was computed for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Decay {
    level: f32,
    coefficient: f32,
}

impl Decay {
    pub fn start(&mut self, seconds: f32, sample_rate: f32) {
        self.level = 1.0;
        self.coefficient = 1e-3_f32.powf(1.0 / (seconds.max(1e-3) * sample_rate));
    }

    #[inline]
    pub fn tick(&mut self) -> f32 {
        let level = self.level;
        self.level *= self.coefficient;
        if self.level < SILENT {
            self.level = 0.0;
        }
        level
    }

    pub fn is_active(&self) -> bool {
        self.level > 0.0
    }

    pub fn stop(&mut self) {
        self.level = 0.0;
    }
}

/// A speech-like envelope: it holds near full level, then falls, reaching −60 dB at
/// `seconds`. A fricative is a sustained hiss that ends, not a ping that dies at once:
///
/// ```text
///   1 ┤▀▀▀▀▄▄
///     │      ▀▄▄          level = 10^(−3·(t/T)²)
///   0 ┤         ▀▀▄▄▁▁    −2.6 dB at T/3, −15 dB at T/2, −60 dB at T
///     └──────────────T─
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct Hiss {
    /// Elapsed samples and total length.
    elapsed: f32,
    length: f32,
}

impl Hiss {
    pub fn start(&mut self, seconds: f32, sample_rate: f32) {
        self.elapsed = 0.0;
        self.length = (seconds * sample_rate).max(1.0);
    }

    #[inline]
    pub fn tick(&mut self) -> f32 {
        if self.length <= 0.0 {
            return 0.0;
        }
        let x = self.elapsed / self.length;
        self.elapsed += 1.0;
        if x >= 1.0 {
            self.length = 0.0;
            return 0.0;
        }
        // 10^(−3x²) = e^(−3·ln10·x²)
        (-6.907_755 * x * x).exp()
    }

    pub fn is_active(&self) -> bool {
        self.length > 0.0
    }

    pub fn stop(&mut self) {
        self.length = 0.0;
    }
}

/// A one-pole high-pass, for taking the rumble out of noise.
#[derive(Clone, Copy, Debug, Default)]
pub struct HighPass {
    previous_in: f32,
    previous_out: f32,
    coefficient: f32,
}

impl HighPass {
    pub fn set(&mut self, hz: f32, sample_rate: f32) {
        self.coefficient = (-core::f32::consts::TAU * hz / sample_rate).exp();
    }

    #[inline]
    pub fn tick(&mut self, x: f32) -> f32 {
        let y = self.coefficient * (self.previous_out + x - self.previous_in);
        self.previous_in = x;
        self.previous_out = if y.abs() < 1e-20 { 0.0 } else { y };
        y
    }

    pub fn reset(&mut self) {
        *self = Self {
            coefficient: self.coefficient,
            ..Self::default()
        };
    }
}

/// Morph's equal-power crossfade: (mouth gain, machine gain) for 0 = mouth .. 1 =
/// machine. The ends are exact, so a drum at one end never runs the other.
pub fn crossfade(morph: f32) -> (f32, f32) {
    let morph = morph.clamp(0.0, 1.0);
    if morph == 0.0 {
        return (1.0, 0.0);
    }
    if morph == 1.0 {
        return (0.0, 1.0);
    }
    let angle = morph * core::f32::consts::FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// One drum's sound generator, started per hit.
pub trait Voice: Copy {
    type Settings: Copy;
    fn start(&mut self, settings: &Self::Settings, sample_rate: f32);
    fn tick(&mut self) -> f32;
    fn is_active(&self) -> bool;
    fn stop(&mut self);
}

/// Slots per drum: the hit that sounds, and up to two still fading out.
pub const SLOTS: usize = 3;
/// How long a hit fades when the next one cuts it (a retrigger, a choke, a steal).
pub const FADE_SECONDS: f32 = 0.004;

/// A drum: the voice of its latest hit, plus the hits it cut, fading out.
///
/// A new hit never resets the sound that is playing: that jump is a click. The old hit
/// moves to a free slot and fades over [`FADE_SECONDS`] while the new one starts.
///
/// Every hit also runs through the shared ADSR ("Shape"). Its gate opens on the hit
/// and closes on key up (played notes) or at the lane's next hit (the sequencer), so
/// with the default settings (sustain 100 %) it leaves the drum as it is.
#[derive(Clone, Copy)]
pub struct Drum<V: Voice> {
    voices: [V; SLOTS],
    shapes: [Envelope; SLOTS],
    /// Fade gain per slot: 1 while it is the latest hit, falling to 0 once cut.
    fades: [f32; SLOTS],
    cut: [bool; SLOTS],
    gains: [f32; SLOTS],
    latest: usize,
    /// The key that started the latest hit, if a played note did.
    key: Option<u8>,
    fade_step: f32,
}

impl<V: Voice + Default> Drum<V> {
    pub fn new(sample_rate: f32) -> Self {
        Self::silent(1.0 / (FADE_SECONDS * sample_rate))
    }

    /// Back to the drum `new` built (the transport stopped, or an offline render
    /// starts or ends). Stopping the hits is not enough: a voice also carries state
    /// between hits (noise generators, the hat's free-running oscillators, filters),
    /// and the next play must start where a fresh instance does.
    pub fn reset(&mut self) {
        *self = Self::silent(self.fade_step);
    }

    /// A drum that has never been hit.
    fn silent(fade_step: f32) -> Self {
        Self {
            voices: [V::default(); SLOTS],
            shapes: [Envelope::default(); SLOTS],
            fades: [0.0; SLOTS],
            cut: [false; SLOTS],
            gains: [0.0; SLOTS],
            latest: 0,
            key: None,
            fade_step,
        }
    }
}

impl<V: Voice> Drum<V> {
    /// Starts a hit at `gain` (velocity, 0..1).
    pub fn hit(&mut self, settings: &V::Settings, gain: f32, key: Option<u8>, sample_rate: f32) {
        self.hit_with(settings, gain, key, sample_rate, |_| {});
    }

    /// [`Drum::hit`], then `adjust` on the started voice (a per-hit noise seed, a
    /// pitch factor) before its first sample.
    pub fn hit_with(
        &mut self,
        settings: &V::Settings,
        gain: f32,
        key: Option<u8>,
        sample_rate: f32,
        adjust: impl FnOnce(&mut V),
    ) {
        self.cut_latest();
        // The free slot, else the quietest of the fading ones (a steal).
        let slot = (0..SLOTS)
            .find(|&i| !self.voices[i].is_active())
            .unwrap_or_else(|| {
                (0..SLOTS)
                    .filter(|&i| i != self.latest)
                    .min_by(|&a, &b| self.fades[a].total_cmp(&self.fades[b]))
                    .unwrap_or(0)
            });
        self.voices[slot].start(settings, sample_rate);
        adjust(&mut self.voices[slot]);
        self.shapes[slot].reset();
        self.shapes[slot].gate_on();
        self.fades[slot] = 1.0;
        self.cut[slot] = false;
        self.gains[slot] = gain;
        self.latest = slot;
        self.key = key;
    }

    /// Cuts the latest hit (a closed hat choking an open one does this too).
    pub fn cut_latest(&mut self) {
        let latest = self.latest;
        if self.voices[latest].is_active() {
            self.cut[latest] = true;
            self.shapes[latest].gate_off();
        }
    }

    /// Key up: closes the gate of the latest hit if that key started it.
    pub fn release(&mut self, key: u8) {
        if self.key == Some(key) {
            self.shapes[self.latest].gate_off();
            self.key = None;
        }
    }

    /// The latest hit's voice, if it still sounds.
    pub fn sounding(&self) -> Option<&V> {
        let voice = &self.voices[self.latest];
        voice.is_active().then_some(voice)
    }

    /// The latest hit's shape envelope, for the UI.
    pub fn shape(&self) -> &Envelope {
        &self.shapes[self.latest]
    }

    /// Every slot's shape envelope, for the UI (a slot that is silent shows idle).
    pub fn shapes(&self) -> &[Envelope; SLOTS] {
        &self.shapes
    }

    #[inline]
    pub fn tick(&mut self, adsr: &Adsr) -> f32 {
        let mut sum = 0.0;
        for i in 0..SLOTS {
            if !self.voices[i].is_active() {
                // The hit is over: so is its shape (a sustain would otherwise hold it,
                // and the UI would show a voice that isn't there).
                if self.shapes[i].is_active() {
                    self.shapes[i].reset();
                }
                continue;
            }
            let sample = self.voices[i].tick() * self.shapes[i].tick(adsr) * self.gains[i];
            if self.cut[i] {
                self.fades[i] -= self.fade_step;
                if self.fades[i] <= 0.0 {
                    self.fades[i] = 0.0;
                    self.voices[i].stop();
                }
            }
            sum += sample * self.fades[i];
            // The shape ended (sustain 0, or a release ran out): so does the hit.
            if !self.shapes[i].is_active() {
                self.voices[i].stop();
            }
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decay_falls_60_db_in_its_time_and_ends_in_zero() {
        let mut d = Decay::default();
        d.start(0.1, 48000.0);
        let first = d.tick();
        for _ in 1..4800 {
            d.tick();
        }
        assert_eq!(first, 1.0);
        assert!((d.tick() - 1e-3).abs() < 2e-5);
        for _ in 0..48000 {
            d.tick();
        }
        assert!(!d.is_active());
    }

    #[test]
    fn hiss_is_15_db_down_at_half_its_length() {
        let mut h = Hiss::default();
        h.start(0.1, 1000.0);
        let levels: Vec<f32> = (0..101).map(|_| h.tick()).collect();
        assert_eq!(levels[0], 1.0);
        let half = 20.0 * levels[50].log10();
        assert!((half + 15.0).abs() < 0.1, "{half} dB");
        assert_eq!(levels[100], 0.0);
        assert!(!h.is_active());
    }
}
