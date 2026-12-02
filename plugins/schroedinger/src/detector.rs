//! The cat's energy: when the music jumps after a calm stretch, it bursts.
//!
//! Everything here is per beat, and a beat's numbers come from that beat's samples
//! alone (docs/schroedinger.md §5):
//!
//! ```text
//!   beat k ─► K-weighted, framed power ─► L(k) dB        (filters restart each beat)
//!   score(k)  = L(k) − mean L(k−W·b … k−1)                (W bars of b beats)
//!   trigger   = score(k) ≥ Appetite
//!   burst     = trigger, and no trigger in the nap before it (R bars, less one beat
//!               per treat in that nap, never under one bar)
//! ```
//!
//! The beat's power is measured as the feature study measured it (and as the
//! operating point was chosen): Hann frames of about 21 ms, half overlapping, that
//! fit wholly inside the beat. In the time domain that is a weight per sample, the
//! sum of the squared windows covering it, so the beat's edges (a kick on the line)
//! count less than its body. `tools/schroedinger/parity.py` checks the plugin lands
//! where the study's detector does.
//!
//! Beats come in the order they were played. Only beats played whole count: a beat
//! cut by a jump (a loop, a seek) is dropped. Too few beats for a window counts as
//! a trigger, so after a load, a reset or (with Restart) a jump the cat sleeps for
//! W + R bars. Since the state is a function of the last W + R bars, two runs agree
//! once both have played that long from a common point.

use nxs_dsp::KWeighting;

/// The nap after any trigger, bars (agreed: docs/schroedinger.md §4).
pub const NAP_BARS: usize = 4;
/// The longest Memory, bars, and the most beats a bar may have.
pub const MAX_WINDOW_BARS: usize = 16;
pub const MAX_BEATS_PER_BAR: usize = 8;
/// Beats the ring holds: the longest window and nap, and the beat being scored.
pub const RING: usize = (MAX_WINDOW_BARS + NAP_BARS) * MAX_BEATS_PER_BAR + 1;
/// A beat's mean square never counts as quieter than this (−100 dB): silence then
/// has a finite loudness, and silence into music is a jump like any other.
const FLOOR: f64 = 1e-10;
/// Treats (sidechain onsets): frame length, the rise that counts (+6 dB over the last
/// frame), the level a frame must reach (−50 dBFS mean square), and the most per beat.
const TREAT_FRAME_SECONDS: f32 = 0.005;
const TREAT_RISE: f64 = 4.0;
const TREAT_FLOOR: f64 = 1e-5;
const MAX_TREATS_PER_BEAT: u8 = 4;
/// The study's frames: 1024 samples at 48 kHz (scaled with the rate), half overlapping.
const FRAME_SECONDS: f32 = 1024.0 / 48000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Appetite: the jump in dB that triggers.
    pub threshold_db: f32,
    pub window_bars: usize,
    pub beats_per_bar: usize,
    /// Keep the window across a jump (true) or start a new warm-up (false).
    pub keep_on_jump: bool,
    pub treats: bool,
}

impl Settings {
    fn window_beats(&self) -> usize {
        self.window_bars * self.beats_per_bar
    }
    fn nap_beats(&self) -> usize {
        NAP_BARS * self.beats_per_bar
    }
}

/// One played beat, as the ring keeps it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Entry {
    loudness: f32,
    trigger: bool,
    treats: u8,
}

/// What a beat that just ended says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Verdict {
    /// The song index of the beat that ended.
    pub beat: i64,
    /// Its jump over the window, dB; `None` while the window is incomplete.
    pub score: Option<f32>,
    pub trigger: bool,
    /// The cat bursts: land on the next downbeat.
    pub burst: bool,
    /// 0 just after a trigger (or asleep in warm-up), 1 when the nap is over.
    pub energy: f32,
}

#[derive(Clone, Debug)]
pub struct Detector {
    weighting: KWeighting,
    /// The beat in progress: its index, and whether it started at its line.
    beat: Option<i64>,
    sum: f64,
    count: u32,
    /// The beat's length in samples (from its line to the next), and how many whole
    /// frames fit in it.
    length: u32,
    frames: u32,
    /// The squared Hann window of one frame.
    window: Box<[f32]>,
    // Treats: the frame in progress (restarting at each beat line) and the last
    // whole one.
    frame_len: u32,
    frame_sum: f64,
    frame_count: u32,
    last_frame: Option<f64>,
    treats: u8,
    ring: [Entry; RING],
    /// Next slot to write, and how many slots hold played beats.
    head: usize,
    len: usize,
}

impl Detector {
    pub fn new(sample_rate: f32) -> Self {
        let n = ((FRAME_SECONDS * sample_rate / 2.0).round().max(8.0) as usize) * 2;
        // numpy's hanning: symmetric, 0.5 − 0.5 cos(2π i / (n − 1)).
        let window = (0..n)
            .map(|i| {
                let h = 0.5 - 0.5 * (2.0 * core::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
                (h * h) as f32
            })
            .collect();
        Self {
            weighting: KWeighting::new(sample_rate as f64),
            beat: None,
            sum: 0.0,
            count: 0,
            length: 0,
            frames: 0,
            window,
            frame_len: (TREAT_FRAME_SECONDS * sample_rate).round().max(16.0) as u32,
            frame_sum: 0.0,
            frame_count: 0,
            last_frame: None,
            treats: 0,
            ring: [Entry::default(); RING],
            head: 0,
            len: 0,
        }
    }

    /// The beat in progress ended exactly where the song jumped (a loop on beat lines):
    /// it was played whole, so it counts. Call before [`jumped`](Self::jumped).
    pub fn end(&mut self, settings: &Settings) -> Option<Verdict> {
        let verdict = match self.beat {
            Some(beat) if self.count > 0 => Some(self.close(beat, settings)),
            _ => None,
        };
        self.beat = None;
        verdict
    }

    /// The position jumped: the beat in progress is lost; with Restart, so is the window.
    pub fn jumped(&mut self, settings: &Settings) {
        self.beat = None;
        self.last_frame = None;
        if !settings.keep_on_jump {
            self.len = 0;
        }
    }

    /// A beat line: closes the beat in progress (if it was played whole) and opens
    /// `beat`, which lasts `length` samples (to the next line, at the current tempo).
    pub fn line(&mut self, beat: i64, length: u64, settings: &Settings) -> Option<Verdict> {
        let verdict = match self.beat {
            Some(previous) if previous + 1 == beat && self.count > 0 => {
                Some(self.close(previous, settings))
            }
            _ => None,
        };
        self.beat = Some(beat);
        self.sum = 0.0;
        self.count = 0;
        self.length = length.min(u32::MAX as u64) as u32;
        let (n, hop) = (self.window.len() as u32, self.window.len() as u32 / 2);
        self.frames = if self.length >= n {
            (self.length - n) / hop + 1
        } else {
            0
        };
        self.weighting.reset();
        // Treat frames restart at the line, but the last whole frame stays: a kick on
        // the line is a rise over the end of the beat before. That one frame (5 ms)
        // is all the memory that crosses a beat line.
        self.frame_sum = 0.0;
        self.frame_count = 0;
        self.treats = 0;
        verdict
    }

    /// One sample: the input's mid (L + R) / 2, and the sidechain's, if any.
    #[inline]
    pub fn push(&mut self, mid: f32, sidechain: Option<f32>) {
        if self.beat.is_none() {
            return;
        }
        let y = self.weighting.tick(mid as f64);
        self.sum += y * y * self.weight(self.count) as f64;
        self.count += 1;
        if let Some(s) = sidechain {
            let s = s as f64;
            self.frame_sum += s * s;
            self.frame_count += 1;
            if self.frame_count == self.frame_len {
                let power = self.frame_sum / self.frame_len as f64;
                if let Some(last) = self.last_frame
                    && power > TREAT_FLOOR
                    && power > TREAT_RISE * last
                    && self.treats < MAX_TREATS_PER_BEAT
                {
                    self.treats += 1;
                }
                self.last_frame = Some(power);
                self.frame_sum = 0.0;
                self.frame_count = 0;
            }
        }
    }

    /// Sample `i` of the beat: the squared windows of the whole frames covering it
    /// (1 for every sample of a beat too short for a frame).
    #[inline]
    fn weight(&self, i: u32) -> f32 {
        if self.frames == 0 {
            return 1.0;
        }
        let hop = self.window.len() as u32 / 2;
        let f = i / hop;
        let mut w = 0.0;
        if f < self.frames {
            w += self.window[(i - f * hop) as usize];
        }
        if f >= 1 && f - 1 < self.frames {
            w += self.window[(i - (f - 1) * hop) as usize];
        }
        w
    }

    fn close(&mut self, beat: i64, settings: &Settings) -> Verdict {
        let per = if self.frames == 0 {
            self.count
        } else {
            self.frames * self.window.len() as u32
        };
        let loudness = (10.0 * (self.sum / per as f64).max(FLOOR).log10()) as f32;
        let window = settings.window_beats();
        let score = (self.len >= window).then(|| {
            let mean = (1..=window).map(|back| self.at(back).loudness).sum::<f32>() / window as f32;
            loudness - mean
        });
        // An incomplete window counts as a trigger: the cat sleeps through warm-up.
        let trigger = score.is_none_or(|s| s >= settings.threshold_db);
        let nap = settings.nap_beats();
        let treats = if settings.treats {
            (1..=nap.min(self.len))
                .map(|back| self.at(back).treats as usize)
                .sum::<usize>()
        } else {
            0
        };
        let nap = nap
            .saturating_sub(treats)
            .max(settings.beats_per_bar)
            .min(nap);
        // Beats since the last trigger, looking back over the nap; missing beats
        // count as triggers.
        let calm = (1..=nap)
            .take_while(|&back| back <= self.len && !self.at(back).trigger)
            .count();
        let burst = trigger && calm == nap;
        let energy = if trigger {
            0.0
        } else {
            (calm + 1).min(nap) as f32 / nap as f32
        };
        self.ring[self.head] = Entry {
            loudness,
            trigger,
            treats: if settings.treats { self.treats } else { 0 },
        };
        self.head = (self.head + 1) % RING;
        self.len = (self.len + 1).min(RING - 1);
        Verdict {
            beat,
            score,
            trigger,
            burst,
            energy,
        }
    }

    /// The entry `back` beats before the newest pushed one (1 = the newest).
    fn at(&self, back: usize) -> Entry {
        self.ring[(self.head + RING - back) % RING]
    }

    pub fn reset(&mut self) {
        let rate_len = self.frame_len;
        self.weighting.reset();
        self.beat = None;
        self.sum = 0.0;
        self.count = 0;
        self.frame_len = rate_len;
        self.frame_sum = 0.0;
        self.frame_count = 0;
        self.last_frame = None;
        self.treats = 0;
        self.head = 0;
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;
    const BEAT: usize = 24000;

    fn settings() -> Settings {
        Settings {
            threshold_db: 4.0,
            window_bars: 8,
            beats_per_bar: 4,
            keep_on_jump: true,
            treats: true,
        }
    }

    /// Plays `levels` (one gain per beat, noise) and returns every verdict.
    fn play(levels: &[f32], sidechain: Option<&dyn Fn(usize) -> f32>) -> Vec<Verdict> {
        let s = settings();
        let mut d = Detector::new(RATE);
        let mut out = vec![];
        let mut seed = 1u32;
        for (k, &g) in levels.iter().enumerate() {
            out.extend(d.line(k as i64, BEAT as u64, &s));
            for i in 0..BEAT {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = (seed as f32 / u32::MAX as f32 - 0.5) * g;
                d.push(x, sidechain.map(|f| f(k * BEAT + i)));
            }
        }
        out.extend(d.line(levels.len() as i64, BEAT as u64, &s));
        out
    }

    #[test]
    fn a_jump_after_calm_bursts_once_and_warm_up_sleeps() {
        // 40 calm bars, then 6 dB louder.
        let mut levels = vec![0.1; 160];
        levels.extend(vec![0.2; 32]);
        let v = play(&levels, None);
        let bursts: Vec<i64> = v.iter().filter(|v| v.burst).map(|v| v.beat).collect();
        assert_eq!(bursts, vec![160]);
        // Warm-up: no score for the first W bars, and every beat triggers.
        assert!(v[..32].iter().all(|v| v.score.is_none() && v.trigger));
        assert!(v[40..160].iter().all(|v| !v.trigger));
        assert!((v[159].energy - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_small_rise_does_not_trigger() {
        let mut levels = vec![0.1; 160];
        levels.extend(vec![0.14; 32]); // +2.9 dB
        assert!(play(&levels, None).iter().all(|v| !v.burst));
    }

    #[test]
    fn silence_into_music_is_finite_and_bursts() {
        let mut levels = vec![0.0; 100];
        levels.extend(vec![0.3; 32]);
        let v = play(&levels, None);
        assert!(v.iter().all(|v| v.score.is_none_or(f32::is_finite)));
        assert_eq!(v.iter().filter(|v| v.burst).count(), 1);
    }

    #[test]
    fn a_trigger_in_the_nap_holds_the_burst_back_and_treats_shorten_it() {
        // A one-beat jump at beat 160, then another 8 beats later (inside the 16-beat
        // nap). A held jump would keep triggering while the window catches up.
        let mut levels = vec![0.1; 160];
        levels.push(0.2);
        levels.extend(vec![0.1; 7]);
        levels.extend(vec![0.5; 32]);
        let v = play(&levels, None);
        assert_eq!(v.iter().filter(|v| v.burst).count(), 1);
        // A sidechain hit at the start of every beat: 1 treat a beat, the nap shrinks
        // to one bar, so the second jump bursts too.
        let hits = |i: usize| if i % BEAT < 240 { 0.5 } else { 0.0 };
        let v = play(&levels, Some(&hits));
        let bursts: Vec<i64> = v.iter().filter(|v| v.burst).map(|v| v.beat).collect();
        assert_eq!(bursts, vec![160, 168]);
    }

    #[test]
    fn a_cut_beat_is_dropped_and_restart_forgets() {
        let s = settings();
        let mut d = Detector::new(RATE);
        for k in 0..40 {
            d.line(k, 100, &s);
            for _ in 0..100 {
                d.push(0.1, None);
            }
        }
        assert_eq!(d.len, 39);
        d.jumped(&s);
        assert!(
            d.line(7, 100, &s).is_none(),
            "the beat cut by the jump is dropped"
        );
        assert_eq!(d.len, 39);
        d.jumped(&Settings {
            keep_on_jump: false,
            ..s
        });
        assert_eq!(d.len, 0);
    }
}
