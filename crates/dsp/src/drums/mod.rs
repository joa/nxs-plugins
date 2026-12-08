//! Drum voices shared by the drum machines: Boots & Cats Machine's kick (Boots) and
//! snare (Cats), and the pieces every drum uses ([`parts`]: decays, slots that fade a
//! cut hit). They moved here from Boots & Cats Machine unchanged, so a second machine
//! (Hot Tin Roof) plays the same drums instead of a third engine; the sources of
//! their numbers are in `docs/boots-and-cats-machine.md`.
//!
//! Two additions, both neutral for Boots & Cats (its render is bit-identical, checked
//! by hash when they moved): a per-hit noise `seed` in the settings, so a hit sounds
//! the same whatever played before it (a sequencer that must render a jump exactly as
//! a straight run), and the snare's `pitch` factor.

pub mod boots;
pub mod cats;
pub mod parts;
