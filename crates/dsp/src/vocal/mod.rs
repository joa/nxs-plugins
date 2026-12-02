//! A singing voice's filters: the vocal tract (a formant cascade with a nasal
//! pole–zero pair and fricative bands) and the phoneme table that aims it.
//!
//! Nyan Vocalist sings through them; Nine Lives' Vowel life feeds an echo through
//! the tract set to one vowel. The acoustic numbers live in `data/vocal/targets.csv`,
//! with their sources (see `data/vocal/README.md`).

pub mod phonemes;
pub mod tract;
