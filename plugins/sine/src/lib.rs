//! Sine: the hello world of DSP.
//!
//! An eight-voice instrument. Every note is a sine wave. The Alias knob fades each
//! voice from a pure sine into a crude, stepped "chip" sine (see
//! [`nxs_dsp::SteppedSine`]), so you can hear and see what aliasing is.
//!
//! Signal flow per voice:
//!
//! ```text
//! phasor ─┬─ sine ─────────┐
//!         └─ stepped sine ─┴─ crossfade (Alias) ─ × ADSR × velocity ─────┐
//!                                                                         ├─ sum ─ × Level ─ out
//!                                               (other voices) ──────────┘    │
//!                                                                           scope (UI)
//! ```

use nxs::{Audio, EnvelopeParams, EnvelopeView, Host, Instrument, Plugin, Scope};
use nxs_dsp::{Adsr, Envelope, Phasor, Smoothed, SteppedSine, db_to_gain, lerp, midi_to_hz, sine};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const LEVEL: u32 = 0;
    pub const ALIAS: u32 = 1;
    /// The shared ADSR block takes ids 2..=9 (see `nxs::envelope`).
    pub const ENVELOPE: u32 = 2;
}

const ENVELOPE: EnvelopeParams = EnvelopeParams::at(params::ENVELOPE);
const VOICES: usize = 8;
const SMOOTHING_SECONDS: f32 = 0.020;
/// Samples in the oscilloscope trace sent to the UI (about 4 cycles of A4 at 48 kHz).
const SCOPE_LEN: usize = 512;

pub struct Sine {
    sample_rate: f32,
    voices: [Voice; VOICES],
    /// Counts note-ons, so we can find the oldest voice to steal.
    note_counter: u64,
    stepped: SteppedSine,
    /// The ADSR curve all voices share, updated every block from the params.
    adsr: Adsr,
    level: Smoothed,
    alias: Smoothed,
    scope: Scope,
    /// Where each voice is on the envelope, for the UI's curve.
    envelope_view: EnvelopeView,
}

/// A voice. `Default` is one that has never played: silent, phase at zero.
#[derive(Clone, Copy, Default)]
struct Voice {
    key: u8,
    gain: f32,
    started: u64,
    phasor: Phasor,
    envelope: Envelope,
}

impl Plugin for Sine {
    const NUM_PARAMS: i32 = (params::ENVELOPE + nxs::envelope::COUNT) as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let level = db_to_gain(host.param(params::LEVEL));
        let alias = host.param(params::ALIAS);
        Self {
            sample_rate,
            voices: [Voice::default(); VOICES],
            note_counter: 0,
            stepped: SteppedSine::new(),
            adsr: Adsr::new(ENVELOPE.read(host, sample_rate), sample_rate),
            level: Smoothed::new(level, SMOOTHING_SECONDS, sample_rate),
            alias: Smoothed::new(alias, SMOOTHING_SECONDS, sample_rate),
            scope: Scope::new("scope", SCOPE_LEN),
            envelope_view: EnvelopeView::new(ENVELOPE, VOICES),
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.level.set_target(db_to_gain(host.param(params::LEVEL)));
        self.alias.set_target(host.param(params::ALIAS));
        self.adsr
            .set(ENVELOPE.read(host, self.sample_rate), self.sample_rate);

        // First the voices, summed into the left buffer.
        for out in audio.out_left.iter_mut() {
            let alias = self.alias.tick();
            let mut sum = 0.0;
            for voice in self.voices.iter_mut().filter(|v| v.envelope.is_active()) {
                let phase = voice.phasor.tick();
                let wave = lerp(sine(phase), self.stepped.at(phase), alias);
                sum += wave * voice.envelope.tick(&self.adsr) * voice.gain;
            }
            *out = sum;
        }

        // The scope shows the waveform's shape, so it taps the signal before Level.
        self.scope.write(audio.out_left);

        for out in audio.out_left.iter_mut() {
            *out *= self.level.tick();
        }
        // The plugin is mono; both channels get the same signal.
        audio.out_right.copy_from_slice(audio.out_left);

        for (slot, voice) in self.voices.iter().enumerate() {
            self.envelope_view.show(slot, &voice.envelope, &self.adsr);
        }
    }

    /// The transport stopped, or an offline render starts or ends: from here on it
    /// must play exactly as a fresh instance would with these params.
    fn reset(&mut self) {
        // Voices that never played, and the note count from zero, so the next notes
        // take the same slots and phases as on a fresh instance.
        self.voices = [Voice::default(); VOICES];
        self.note_counter = 0;
        // A glide still running at the stop would colour the next play's first notes.
        self.level.settle();
        self.alias.settle();
    }
}

impl Instrument for Sine {
    fn note_on(&mut self, key: u8, velocity: u8) {
        self.note_counter += 1;
        let index = self.pick_voice(key);
        let voice = &mut self.voices[index];

        // A voice that is still sounding keeps its phase, so stealing it doesn't click.
        if !voice.envelope.is_active() {
            voice.phasor.reset();
        }
        voice.key = key;
        voice.gain = velocity as f32 / 127.0;
        voice.started = self.note_counter;
        voice
            .phasor
            .set_frequency(midi_to_hz(key as f32), self.sample_rate);
        voice.envelope.gate_on();
    }

    fn note_off(&mut self, key: u8) {
        for voice in &mut self.voices {
            if voice.key == key && voice.envelope.is_gated() {
                voice.envelope.gate_off();
            }
        }
    }
}

impl Sine {
    /// Which voice plays a new note: the one already on this key, else a silent one,
    /// else the oldest.
    fn pick_voice(&self, key: u8) -> usize {
        let position = |predicate: &dyn Fn(&Voice) -> bool| self.voices.iter().position(predicate);
        position(&|v| v.envelope.is_active() && v.key == key)
            .or_else(|| position(&|v| !v.envelope.is_active()))
            .unwrap_or_else(|| {
                let oldest = self
                    .voices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.started);
                oldest.map_or(0, |(index, _)| index)
            })
    }
}

nxs::export_instrument!(Sine);

#[cfg(test)]
mod tests {
    use super::*;
    use nxs::Transport;

    const RATE: f32 = 48000.0;
    const STOPPED: Transport = Transport {
        tempo_bpm: 120.0,
        samples_per_quarter: 24000.0,
        position_quarters: None,
    };

    fn render(sine: &mut Sine, params: &[f32], frames: usize) -> Vec<f32> {
        let host = Host::from_values(params, STOPPED);
        let input = vec![0.0; frames];
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        sine.process(
            &host,
            Audio {
                in_left: &input,
                in_right: &input,
                out_left: &mut left,
                out_right: &mut right,
            },
        );
        assert_eq!(left, right);
        left
    }

    /// Level 0 dB, no alias, attack 1 ms, decay 1 ms, sustain 100 %, release 100 ms.
    const PARAMS: [f32; 10] = [0.0, 0.0, 0.001, 0.001, 1.0, 0.1, 0.0, 0.0, 0.0, 0.0];

    #[test]
    fn plays_a_440_hz_sine_and_releases() {
        let params = PARAMS;
        let mut sine = Sine::new(RATE, &Host::from_values(&params, STOPPED));
        sine.note_on(69, 127);
        let out = render(&mut sine, &params, 48000);

        let rising = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((439..=441).contains(&rising), "{rising} Hz");
        let peak = out.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!((peak - 1.0).abs() < 0.01, "peak {peak}");

        sine.note_off(69);
        let tail = render(&mut sine, &params, 12000);
        assert!(tail[tail.len() - 1000..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn steals_the_oldest_voice() {
        let params = PARAMS;
        let mut sine = Sine::new(RATE, &Host::from_values(&params, STOPPED));
        for key in 60..60 + VOICES as u8 + 1 {
            sine.note_on(key, 100);
        }
        assert!(sine.voices.iter().all(|v| v.key != 60), "key 60 was stolen");
    }
}
