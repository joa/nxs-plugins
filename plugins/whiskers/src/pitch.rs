//! Which notes the whiskers are tuned to, and in which order hits pluck them.
//!
//! - **Follow**: the notes held on the device's note input, lowest first. The host
//!   delivers them at block start and releases them all when the transport stops.
//!   With nothing held, nothing is plucked; whiskers already ringing ring out.
//! - **Chord**: a chord on Root, stacked upwards an octave at a time until there are
//!   as many notes as whiskers.
//! - **Scale**: the scale's degrees from Root upwards, one per whisker.

pub const MAX_WHISKERS: usize = 8;

/// A set of notes, lowest first, at most [`MAX_WHISKERS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    keys: [u8; MAX_WHISKERS],
    len: usize,
}

impl Notes {
    pub fn as_slice(&self) -> &[u8] {
        &self.keys[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn push(&mut self, key: i32) {
        if self.len < MAX_WHISKERS && (0..=127).contains(&key) {
            self.keys[self.len] = key as u8;
            self.len += 1;
        }
    }

    fn sort(&mut self) {
        self.keys[..self.len].sort_unstable();
    }
}

pub const CHORDS: [(&str, &[i32]); 10] = [
    ("Major", &[0, 4, 7]),
    ("Minor", &[0, 3, 7]),
    ("Sus2", &[0, 2, 7]),
    ("Sus4", &[0, 5, 7]),
    ("Maj7", &[0, 4, 7, 11]),
    ("Min7", &[0, 3, 7, 10]),
    ("Dom7", &[0, 4, 7, 10]),
    ("Min9", &[0, 3, 7, 10, 14]),
    ("Add9", &[0, 4, 7, 14]),
    ("Power", &[0, 7]),
];

pub const SCALES: [(&str, &[i32]); 9] = [
    ("Major", &[0, 2, 4, 5, 7, 9, 11]),
    ("Minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("Dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("Phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("Lydian", &[0, 2, 4, 6, 7, 9, 11]),
    ("Mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("Major Pentatonic", &[0, 2, 4, 7, 9]),
    ("Minor Pentatonic", &[0, 3, 5, 7, 10]),
    ("Harmonic Minor", &[0, 2, 3, 5, 7, 8, 11]),
];

/// Steps (in semitones from the root) repeated an octave higher until `count` notes.
fn stacked(root: i32, steps: &[i32], count: usize) -> Notes {
    let mut notes = Notes::default();
    // Steps can pass the octave (a 9th); keep the stack rising and without repeats.
    let mut octave = 0;
    while notes.len() < count.min(MAX_WHISKERS) {
        for &s in steps {
            let key = root + 12 * octave + s;
            if notes.len() < count && notes.as_slice().last().is_none_or(|&k| key > k as i32) {
                notes.push(key);
            }
        }
        octave += 1;
        if octave > 10 {
            break;
        }
    }
    notes
}

pub fn chord(root: i32, chord: usize, count: usize) -> Notes {
    stacked(root, CHORDS[chord.min(CHORDS.len() - 1)].1, count)
}

pub fn scale(root: i32, scale: usize, count: usize) -> Notes {
    stacked(root, SCALES[scale.min(SCALES.len() - 1)].1, count)
}

/// The notes held on the note input.
#[derive(Clone, Copy, Debug)]
pub struct Held {
    held: [bool; 128],
}

impl Default for Held {
    fn default() -> Self {
        Self { held: [false; 128] }
    }
}

impl Held {
    pub fn press(&mut self, key: u8) {
        self.held[key as usize & 127] = true;
    }
    pub fn release(&mut self, key: u8) {
        self.held[key as usize & 127] = false;
    }
    pub fn clear(&mut self) {
        self.held = [false; 128];
    }
    /// The lowest [`MAX_WHISKERS`] held notes.
    pub fn notes(&self) -> Notes {
        let mut notes = Notes::default();
        for (key, _) in self.held.iter().enumerate().filter(|(_, h)| **h) {
            notes.push(key as i32);
        }
        notes.sort();
        notes
    }
}

/// How each hit picks the whisker(s) it plucks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// Every whisker of the group, at once.
    Chord,
    Up,
    Down,
    UpDown,
    Random,
}

impl Pattern {
    pub fn from_param(v: f32) -> Self {
        [
            Pattern::Chord,
            Pattern::Up,
            Pattern::Down,
            Pattern::UpDown,
            Pattern::Random,
        ][v.round().clamp(0.0, 4.0) as usize]
    }
}

/// A walk through `n` whiskers: one step per hit.
#[derive(Clone, Copy, Debug)]
pub struct Arp {
    step: u32,
    random: u32,
    last: usize,
}

/// The random pattern's seed: fixed, so every run (and every render) plays the same.
const SEED: u32 = 0x2545_f491;

impl Default for Arp {
    fn default() -> Self {
        Self {
            step: 0,
            random: SEED,
            last: 0,
        }
    }
}

impl Arp {
    /// The whisker (0 = lowest of `n`) this hit plucks, and moves on.
    pub fn next(&mut self, pattern: Pattern, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        let s = self.step as usize;
        self.step = self.step.wrapping_add(1);
        let w = match pattern {
            Pattern::Chord | Pattern::Up => s % n,
            Pattern::Down => n - 1 - s % n,
            Pattern::UpDown => {
                if n == 1 {
                    self.last = 0;
                    return 0;
                }
                let period = 2 * (n - 1);
                let p = s % period;
                if p < n { p } else { period - p }
            }
            Pattern::Random => {
                // xorshift32; never the same whisker twice in a row.
                self.random ^= self.random << 13;
                self.random ^= self.random >> 17;
                self.random ^= self.random << 5;
                if n == 1 {
                    0
                } else {
                    (self.last + 1 + self.random as usize % (n - 1)) % n
                }
            }
        };
        self.last = w;
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_stack_upwards() {
        assert_eq!(chord(48, 1, 6).as_slice(), &[48, 51, 55, 60, 63, 67]);
        assert_eq!(
            chord(48, 7, 8).as_slice(),
            &[48, 51, 55, 58, 62, 63, 67, 70]
        );
        assert_eq!(scale(57, 7, 6).as_slice(), &[57, 60, 62, 64, 67, 69]);
    }

    #[test]
    fn up_down_turns_without_repeating_the_ends() {
        let mut arp = Arp::default();
        let walk: Vec<usize> = (0..8).map(|_| arp.next(Pattern::UpDown, 4)).collect();
        assert_eq!(walk, [0, 1, 2, 3, 2, 1, 0, 1]);
    }

    #[test]
    fn random_never_repeats() {
        let mut arp = Arp::default();
        let mut last = usize::MAX;
        for _ in 0..1000 {
            let w = arp.next(Pattern::Random, 5);
            assert!(w < 5 && w != last);
            last = w;
        }
    }
}
