//! Phrases: a list of sung steps, stored in the device's custom state.
//!
//! The UI saves `{ "phrase": ["NN-AA", "AA", "MM-OO", …] }`. Each step is a nucleus
//! (any phoneme) with an optional consonant onset before it, joined by `-`. The DSP
//! reads it in `onStateChanged`, which the host calls at most about once a second,
//! so the phrase itself never changes in the middle of a note: stepping through it
//! (on each note, or with the Step param) happens here on the audio thread.
//!
//! Parsing works on a fixed buffer and a fixed array: no allocation.

use crate::phonemes::Phoneme;

/// Steps a phrase can hold; the Step param covers exactly this range.
pub const MAX_STEPS: usize = 32;
/// Bytes of state text we read (32 steps of "NN-AA" in JSON is under 300).
pub const STATE_BYTES: usize = 1024;

/// One sung step: an optional consonant, then the sound held for the note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub onset: Option<Phoneme>,
    pub nucleus: Phoneme,
}

#[derive(Clone, Copy, Debug)]
pub struct Phrase {
    steps: [Step; MAX_STEPS],
    len: usize,
}

impl Default for Phrase {
    /// The phrase a new device sings before the UI ever saved one: "nya nya nya nya".
    fn default() -> Self {
        let nya = Step {
            onset: Some(Phoneme::NN),
            nucleus: Phoneme::AA,
        };
        Self {
            steps: [nya; MAX_STEPS],
            len: 4,
        }
    }
}

impl Phrase {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Step `index`, wrapping around the phrase.
    pub fn step(&self, index: usize) -> Option<Step> {
        (self.len > 0).then(|| self.steps[index % self.len])
    }

    /// Parses the JSON text of the `phrase` value: an array of step strings. Anything
    /// that isn't a valid step is skipped, so a typo never silences the voice.
    pub fn parse(text: &[u8]) -> Self {
        let mut phrase = Self {
            steps: [Step {
                onset: None,
                nucleus: Phoneme::AA,
            }; MAX_STEPS],
            len: 0,
        };
        let mut i = 0;
        while i < text.len() && phrase.len < MAX_STEPS {
            // A token is a run of letters and dashes.
            if !is_token_byte(text[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < text.len() && is_token_byte(text[i]) {
                i += 1;
            }
            if let Some(step) = parse_step(&text[start..i]) {
                phrase.steps[phrase.len] = step;
                phrase.len += 1;
            }
        }
        phrase
    }
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'-'
}

fn parse_step(token: &[u8]) -> Option<Step> {
    let mut parts = token.split(|&b| b == b'-');
    let first = Phoneme::from_code(parts.next()?)?;
    match parts.next() {
        None => Some(Step {
            onset: None,
            nucleus: first,
        }),
        Some(second) => {
            let nucleus = Phoneme::from_code(second)?;
            (first.is_consonant() && parts.next().is_none()).then_some(Step {
                onset: Some(first),
                nucleus,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps_with_and_without_onsets() {
        let p = Phrase::parse(br#"["NN-AA","ee","MM-OO","bogus","AA-EE","ZZ"]"#);
        assert_eq!(p.len(), 4);
        assert_eq!(
            p.step(0),
            Some(Step {
                onset: Some(Phoneme::NN),
                nucleus: Phoneme::AA
            })
        );
        assert_eq!(
            p.step(1),
            Some(Step {
                onset: None,
                nucleus: Phoneme::EE
            })
        );
        assert_eq!(
            p.step(3),
            Some(Step {
                onset: None,
                nucleus: Phoneme::ZZ
            })
        );
        assert_eq!(p.step(4), p.step(0), "wraps");
    }

    #[test]
    fn caps_at_max_steps_and_handles_empty() {
        let long = "\"AA\",".repeat(100);
        assert_eq!(Phrase::parse(long.as_bytes()).len(), MAX_STEPS);
        let empty = Phrase::parse(b"[]");
        assert!(empty.is_empty() && empty.step(3).is_none());
    }
}
