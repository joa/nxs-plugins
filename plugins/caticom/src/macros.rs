//! Macros: per-instrument sequences that a chiptune driver steps through once per
//! tick, as in FamiTracker. Caticom has four: Volume, Arpeggio, Pitch and Duty.
//!
//! A sequence is written as text, values separated by spaces. `|` marks the loop point
//! and `/` the release point:
//!
//! ```text
//!   "15 13 11 | 10 9 / 6 3 0"
//!              ▲       ▲
//!     loop ────┘       └──── release: on note-off, the sequence goes on from here
//! ```
//!
//! FamiTracker's own help gives `|` and `/` as the loop and release markers (Dn-FamiTracker
//! help, "2A03 instruments": <https://github.com/Dn-Programming-Core-Management/Dn-help>).
//! How the two interact here, and that values are space-separated, is Caticom's
//! convention:
//! - Before note-off, the sequence plays up to the release point, then repeats from
//!   the loop point if that lies before the release point, or holds the release value
//!   if not.
//! - After note-off, it plays on past the release point to the end. There it repeats
//!   from the loop point if that lies after the release point, and otherwise holds the
//!   last value.
//! - Without a release point, it loops (or holds its last value) at once.
//!
//! Parsing never allocates: it runs in `Plugin::state_changed`, on the audio thread.

/// Longest sequence, in steps.
pub const MAX_STEPS: usize = 64;

/// The four macros, in the order of everything that lists them (state keys, target
/// params, the `macro-pos` buffer).
pub const VOLUME: usize = 0;
pub const ARPEGGIO: usize = 1;
pub const PITCH: usize = 2;
pub const DUTY: usize = 3;
/// The state keys, in that order.
pub const KEYS: [&str; 4] = ["vol", "arp", "pitch", "duty"];
/// The range each macro's values are clamped to.
pub const RANGES: [(i8, i8); 4] = [(0, 15), (-96, 96), (-127, 127), (0, 3)];

/// One sequence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sequence {
    values: [i8; MAX_STEPS],
    len: usize,
    looping: Option<usize>,
    release: Option<usize>,
}

impl Sequence {
    pub const EMPTY: Sequence = Sequence {
        values: [0; MAX_STEPS],
        len: 0,
        looping: None,
        release: None,
    };

    /// Reads macro text. Unknown characters are skipped, values are clamped to
    /// `range`, and anything past [`MAX_STEPS`] values is dropped.
    pub fn parse(text: &[u8], range: (i8, i8)) -> Sequence {
        let mut s = Sequence::EMPTY;
        let mut i = 0;
        while i < text.len() && s.len < MAX_STEPS {
            match text[i] {
                b'|' => {
                    s.looping = Some(s.len);
                    i += 1;
                }
                b'/' => {
                    s.release = Some(s.len);
                    i += 1;
                }
                b'-' | b'0'..=b'9' => {
                    let negative = text[i] == b'-';
                    if negative {
                        i += 1;
                    }
                    let mut value: i32 = 0;
                    let mut digits = 0;
                    while i < text.len() && text[i].is_ascii_digit() {
                        value = (value * 10 + (text[i] - b'0') as i32).min(1000);
                        i += 1;
                        digits += 1;
                    }
                    if digits > 0 {
                        let value = if negative { -value } else { value };
                        s.values[s.len] = value.clamp(range.0 as i32, range.1 as i32) as i8;
                        s.len += 1;
                    }
                }
                _ => i += 1,
            }
        }
        // A marker after the last value points at nothing.
        if s.looping.is_some_and(|l| l >= s.len) {
            s.looping = None;
        }
        // The release point is the step *before* the "/" (the value that is held).
        s.release = match s.release {
            Some(r) if r > 0 && r <= s.len => Some(r - 1),
            _ => None,
        };
        s
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn value(&self, step: usize) -> i8 {
        self.values[step.min(self.len.saturating_sub(1))]
    }

    /// The step after `step` (see the module documentation for the rules).
    pub fn next(&self, step: usize, released: bool) -> usize {
        if self.len == 0 {
            return 0;
        }
        if !released
            && let Some(r) = self.release
            && step >= r
        {
            return match self.looping {
                Some(l) if l <= r => l,
                _ => r,
            };
        }
        if step + 1 < self.len {
            return step + 1;
        }
        match (self.looping, self.release) {
            (Some(l), None) => l,
            (Some(l), Some(r)) if l > r => l,
            _ => step,
        }
    }

    /// Where a sequence at `step` goes on note-off: past its release point.
    pub fn release_from(&self, step: usize) -> usize {
        match self.release {
            Some(r) if step <= r && r + 1 < self.len => r + 1,
            _ => step,
        }
    }
}

/// A voice's place in one sequence.
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    pub step: usize,
    released: bool,
    /// Ticks until the next step (the arpeggio may step every few ticks).
    wait: u32,
}

impl Player {
    pub fn start(&mut self) {
        *self = Player::default();
    }

    /// The value for this tick, then moves on. `every` is the number of ticks per step.
    pub fn tick(&mut self, sequence: &Sequence, every: u32) -> Option<i8> {
        if sequence.is_empty() {
            return None;
        }
        let value = sequence.value(self.step);
        if self.wait + 1 >= every.max(1) {
            self.wait = 0;
            self.step = sequence.next(self.step, self.released);
        } else {
            self.wait += 1;
        }
        Some(value)
    }

    pub fn release(&mut self, sequence: &Sequence) {
        if !self.released {
            self.released = true;
            self.step = sequence.release_from(self.step);
        }
    }
}

/// One instrument's four sequences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroSet {
    pub sequences: [Sequence; 4],
}

impl MacroSet {
    pub fn parse(texts: [&str; 4]) -> MacroSet {
        let mut sequences = [Sequence::EMPTY; 4];
        for (i, text) in texts.iter().enumerate() {
            sequences[i] = Sequence::parse(text.as_bytes(), RANGES[i]);
        }
        MacroSet { sequences }
    }
}

/// The factory instruments' macros, in the order of the presets in `plugin.json`
/// (a test checks they match). All written for Caticom; none is taken from a game.
/// Eight classic chip instruments, then the same eight as modern, wide and growling
/// versions.
/// Eight classic chip instruments, then the same eight as modern, wide and growling
/// versions.
/// Eight classic chip instruments, then the same eight as modern, wide and growling
/// versions.
/// `[volume, arpeggio, pitch, duty]`.
pub const FACTORY: [[&str; 4]; 25] = [
    // Cat Lead
    ["15 14 13 12 | 11 / 9 7 5 3 1 0", "", "", "2 2 2 1"],
    // Tri Bass
    ["15 13 11 10 | 9 / 0", "", "", "0"],
    // Tri Lead
    ["15 / 0", "", "", ""],
    // Chord Arp
    ["15 14 13 12 | 11 / 8 5 3 1 0", "", "", "1"],
    // Pulse Pluck
    ["15 12 10 8 7 6 5 4 3 3 2 2 1 1 0", "", "", "0 0 1"],
    // Sweep Zap
    ["15 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1 0", "", "", "2"],
    // Kick
    ["15 15 13 10 6 0", "0 -5 -10 -14 -17 -19 -21", "", ""],
    // Tom
    [
        "15 15 14 13 12 11 10 9 8 6 4 2 0",
        "0 -1 -2 -3 -4 -5 -6 -7 -8 -9 -10",
        "",
        "",
    ],
    // Snare
    ["15 14 12 10 8 6 5 4 3 2 1 0", "0 -4 -8 -12 -14", "", ""],
    // Hat
    ["12 8 4 2 0", "", "", ""],
    // Dirty Wide Lead
    [
        "15 14 13 | 12 / 8 4 2 0",
        "12 12 0",
        "",
        "1 1 0 0 1 | 2 2 1 1",
    ],
    // Growl Bass
    ["15 14 13 | 12 / 0", "", "", "1"],
    // Glass Tri
    ["15", "", "", ""],
    // Tri Fuzz
    ["15", "", "", ""],
    // Wide Arp
    ["15 14 13 12 | 11 / 8 5 3 1 0", "", "", "1"],
    // Growl Pluck
    ["15 12 10 8 7 6 5 4 3 3 2 2 1 1 0", "", "", "0 0 1"],
    // Laser Wide
    ["15 15 14 13 12 11 10 9 8 7 6 5 4 3 2 1 0", "", "", "2"],
    // Growl Kick
    ["15 15 13 10 6 0", "0 -5 -10 -14 -17 -19 -21", "", ""],
    // Boom Kick
    [
        "15 15 15 14 13 12 11 10 9 8 6 4 2 0",
        "0 -3 -7 -11 -15 -18 -21 -23 -24",
        "",
        "",
    ],
    // Crush Snare
    ["15 14 12 10 8 6 5 4 3 2 1 0", "0 -4 -8 -12 -14", "", ""],
    // Wide Hat
    ["12 8 4 2 0", "", "", ""],
    // Wobble Bass
    ["15", "", "", ""],
    // PWM Strings
    ["15", "", "", ""],
    // Crushed Bells
    ["15 13 11 9 8 7 6 5 4 3 3 2 2 1 1 0", "24 12 0", "", ""],
    // Noise Riser
    [
        "15",
        "0 0 1 1 2 2 3 3 4 4 5 5 6 6 7 7 8 8 9 9 10 10 11 11 12",
        "",
        "",
    ],
];

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(s: &Sequence, steps: usize, release_at: Option<usize>) -> Vec<i8> {
        let mut p = Player::default();
        (0..steps)
            .map(|i| {
                if Some(i) == release_at {
                    p.release(s);
                }
                p.tick(s, 1).unwrap()
            })
            .collect()
    }

    #[test]
    fn parses_values_loop_and_release() {
        let s = Sequence::parse(b"15 13 11 | 10 9 / 6 3 0", RANGES[VOLUME]);
        assert_eq!(s.len(), 8);
        assert_eq!(s.looping, Some(3));
        assert_eq!(s.release, Some(4)); // the 9 is held
        let s = Sequence::parse(b"0 -12 99 x 7", RANGES[ARPEGGIO]);
        assert_eq!(
            (0..4).map(|i| s.value(i)).collect::<Vec<_>>(),
            [0, -12, 96, 7]
        );
        assert!(Sequence::parse(b"", RANGES[0]).is_empty());
        assert!(Sequence::parse(b"| /", RANGES[0]).is_empty());
        let long = "1 ".repeat(100);
        assert_eq!(Sequence::parse(long.as_bytes(), RANGES[0]).len(), MAX_STEPS);
    }

    #[test]
    fn holds_the_release_value_loops_before_it_and_plays_out_after_note_off() {
        let s = Sequence::parse(b"15 13 | 11 10 / 6 3 0", RANGES[VOLUME]);
        // Loop 11 10 until released, then 6 3 0 and hold 0.
        assert_eq!(walk(&s, 8, None), [15, 13, 11, 10, 11, 10, 11, 10]);
        assert_eq!(walk(&s, 9, Some(5)), [15, 13, 11, 10, 11, 6, 3, 0, 0]);
        // No loop: hold the release value.
        let s = Sequence::parse(b"15 12 / 4 0", RANGES[VOLUME]);
        assert_eq!(walk(&s, 6, Some(4)), [15, 12, 12, 12, 4, 0]);
    }

    #[test]
    fn loops_without_a_release_and_holds_the_last_value_without_a_loop() {
        let s = Sequence::parse(b"0 | 4 7", RANGES[ARPEGGIO]);
        assert_eq!(walk(&s, 7, None), [0, 4, 7, 4, 7, 4, 7]);
        let s = Sequence::parse(b"3 2 1", RANGES[DUTY]);
        assert_eq!(walk(&s, 5, None), [3, 2, 1, 1, 1]);
    }

    #[test]
    fn a_loop_after_the_release_point_runs_after_note_off() {
        let s = Sequence::parse(b"9 / 5 | 4 3", RANGES[VOLUME]);
        assert_eq!(walk(&s, 8, Some(2)), [9, 9, 5, 4, 3, 4, 3, 4]);
    }

    #[test]
    fn steps_every_few_ticks() {
        let s = Sequence::parse(b"0 4 7", RANGES[ARPEGGIO]);
        let mut p = Player::default();
        let got: Vec<i8> = (0..6).map(|_| p.tick(&s, 2).unwrap()).collect();
        assert_eq!(got, [0, 0, 4, 4, 7, 7]);
    }

    #[test]
    fn the_factory_macros_match_plugin_json() {
        let json = include_str!("../plugin.json");
        for (i, set) in FACTORY.iter().enumerate() {
            let needle = format!(
                "\"macros\": {{ \"vol\": \"{}\", \"arp\": \"{}\", \"pitch\": \"{}\", \"duty\": \"{}\" }}",
                set[0], set[1], set[2], set[3]
            );
            assert!(json.contains(&needle), "preset {i}: {needle}");
        }
    }
}
