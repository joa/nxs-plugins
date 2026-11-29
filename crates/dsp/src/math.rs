//! Small conversions used everywhere.

/// Decibels at or below this are treated as silence by [`db_to_gain`].
pub const SILENCE_DB: f32 = -60.0;

/// Converts decibels to a linear gain factor. `0 dB` is `1.0`.
///
/// Anything at or below [`SILENCE_DB`] returns exactly `0.0`, so a level knob turned
/// all the way down is truly silent.
pub fn db_to_gain(db: f32) -> f32 {
    if db <= SILENCE_DB {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Converts a MIDI key (69 = A4) to a frequency in Hz, in 12-tone equal temperament.
pub fn midi_to_hz(key: f32) -> f32 {
    440.0 * 2.0_f32.powf((key - 69.0) / 12.0)
}

/// Linear interpolation: `t = 0` gives `a`, `t = 1` gives `b`.
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decibels() {
        assert_eq!(db_to_gain(0.0), 1.0);
        assert!((db_to_gain(-6.0) - 0.501).abs() < 1e-3);
        assert_eq!(db_to_gain(-60.0), 0.0);
        assert_eq!(db_to_gain(-200.0), 0.0);
    }

    #[test]
    fn pitch() {
        assert!((midi_to_hz(69.0) - 440.0).abs() < 1e-3);
        assert!((midi_to_hz(81.0) - 880.0).abs() < 1e-2);
        assert!((midi_to_hz(60.0) - 261.626).abs() < 1e-2);
    }
}
