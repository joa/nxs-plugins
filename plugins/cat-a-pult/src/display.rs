//! What the UI shows: each band's signal wrapped around its own ring, and meters.
//!
//! **The rings.** One bar (4 quarter notes; the DSP has no time signature) runs once
//! around the circle, the downbeat at 12 o'clock. Each band has a ring: low inside,
//! mid, high outside. Each of the N = 128 slots per ring keeps the lowest and highest
//! sample of that band's input (dry) and output (wet) that fell into it, about 190
//! samples per slot at 120 BPM and 48 kHz, so a short click still shows. Dry and wet
//! are taken at the same point of the band (the dry band is delayed like the shaped
//! one), so they line up without a delay of their own.
//!
//! **What keeps it still: a window tied to the tempo, not to the pitch.** A scope
//! that locks to a pitch period stands still for one steady note, but a distortion
//! mostly sees drums, bass lines and whole mixes, where there is no single period and
//! a locked trace would jump with every hit. Here the angle is the position in the
//! bar, read from the song position every sample, so loops and seeks land where they
//! should and a beat that repeats every bar draws the same shape at the same angle on
//! every pass: the kick sits where the kick is. While the transport is stopped there
//! is no position, and a free-running counter at the same tempo takes its place.
//!
//! **Fading.** Every slot shrinks towards its ring line with a time constant of one
//! bar, and the slot being written starts afresh: the newest sweep is drawn at full
//! size and older ones fade into the ring behind it. After a full turn a slot is at
//! 37 % when the head comes round to it again.
//!
//! **Nothing moves in silence.** When input and output stay below −100 dBFS the head
//! stops; the slots keep fading until the largest is below −60 dBFS, are then set to
//! exactly zero, and from then on nothing is written and no buffer changes.
//!
//! Buffers: `rings` = [band][dry min, dry max, wet min, wet max][slot] (1536 floats);
//! `meters` = see [`meter`] (12 floats). 1548 of the 2048 floats allowed.

use nxs::{SharedBuffer, Transport};

/// Slots per ring.
pub const SLOTS: usize = 128;
/// Quarter notes per turn.
const QUARTERS: f64 = 4.0;
const SILENCE: f32 = 1e-5;
/// Below this the faded rings are cleared to exactly zero.
const GONE: f32 = 1e-3;
/// Meter ballistics: peaks fall back with this time constant, levels average over it.
const PEAK_SECONDS: f32 = 0.5;
const LEVEL_SECONDS: f32 = 0.3;
/// Samples between updates of the meters and the fade.
const UPDATE: usize = 64;

/// Indices into the `meters` buffer (linear amplitudes; the UI makes dB of them).
pub mod meter {
    pub const IN_PEAK: usize = 0;
    pub const IN_LEVEL: usize = 1; // RMS × √2: a sine's peak
    pub const OUT_PEAK: usize = 2;
    pub const OUT_LEVEL: usize = 3;
    /// Each band's output: peak at 4 + 2·band, level at 5 + 2·band.
    pub const BAND: usize = 4;
    pub const HEAD: usize = 10; // write position 0..1
    pub const MATCH: usize = 11; // the level match's gain, dB
    pub const LEN: usize = 12;
}

#[derive(Clone, Copy, Default)]
struct Meter {
    peak: f32,
    square: f32,
    block_peak: f32,
    block_square: f32,
}

impl Meter {
    #[inline]
    fn feed(&mut self, x: f32) {
        self.block_peak = self.block_peak.max(x.abs());
        self.block_square += x * x;
    }

    /// (peak with a falling hold, level as RMS × √2), both snapped to exact zero in
    /// silence so the buffer stops changing.
    fn end(&mut self, frames: usize, fall: f32, level_k: f32) -> (f32, f32) {
        self.peak = self.block_peak.max(self.peak * fall);
        self.square += level_k * (self.block_square / frames.max(1) as f32 - self.square);
        if self.peak < SILENCE {
            self.peak = 0.0;
        }
        if self.square < SILENCE * SILENCE {
            self.square = 0.0;
        }
        self.block_peak = 0.0;
        self.block_square = 0.0;
        (self.peak, (2.0 * self.square).sqrt())
    }
}

pub struct Display {
    rate: f32,
    rings: SharedBuffer,
    meters: SharedBuffer,
    /// Position of the free-running counter, quarter notes.
    free: f64,
    /// Where this block started and how far one sample moves, quarter notes.
    position: f64,
    per_sample: f64,
    playing: bool,
    last_slot: usize,
    loud: bool,
    faded: bool,
    io: [Meter; 2],
    bands: [Meter; 3],
    /// Samples since the meters and the fade were last worked out, and whether any
    /// of them were loud.
    pending: usize,
    loud_pending: bool,
}

impl Display {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            rate: sample_rate,
            rings: SharedBuffer::expose("rings", 3 * 4 * SLOTS).0,
            meters: SharedBuffer::expose("meters", meter::LEN).0,
            free: 0.0,
            position: 0.0,
            per_sample: 1.0 / 24000.0,
            playing: false,
            last_slot: usize::MAX,
            loud: false,
            faded: true,
            io: [Meter::default(); 2],
            bands: [Meter::default(); 3],
            pending: 0,
            loud_pending: false,
        }
    }

    pub fn reset(&mut self) {
        self.last_slot = usize::MAX;
    }

    /// The rings buffer (for tests).
    pub fn rings(&self) -> &[f32] {
        self.rings.as_slice()
    }

    /// The meters buffer (for tests).
    pub fn meters(&self) -> &[f32] {
        self.meters.as_slice()
    }

    /// Starts a block: where it sits in the bar.
    pub fn begin(&mut self, transport: &Transport) {
        self.per_sample = 1.0 / transport.samples_per_quarter.max(1.0);
        self.playing = transport.position_quarters.is_some();
        self.position = transport.position_quarters.unwrap_or(self.free);
        self.loud = false;
    }

    /// One host sample: the input and output (both channels), and each band's dry and
    /// shaped signal (mono). `index` is the sample's place in the block.
    #[inline]
    pub fn sample(
        &mut self,
        index: usize,
        input: [f32; 2],
        output: [f32; 2],
        dry: [f32; 3],
        wet: [f32; 3],
    ) {
        for ch in 0..2 {
            self.io[0].feed(input[ch]);
            self.io[1].feed(output[ch]);
        }
        for (m, &w) in self.bands.iter_mut().zip(&wet) {
            m.feed(w);
        }
        let loud = input.iter().chain(&output).any(|s| s.abs() > SILENCE);
        if !loud {
            return;
        }
        self.loud = true;
        self.faded = false;
        let position = (self.position + index as f64 * self.per_sample).rem_euclid(QUARTERS);
        let slot = ((position / QUARTERS * SLOTS as f64) as usize).min(SLOTS - 1);
        let rings = self.rings.as_mut_slice();
        let fresh = slot != self.last_slot;
        self.last_slot = slot;
        for b in 0..3 {
            for (r, v) in [(0, dry[b]), (2, wet[b])] {
                let (lo, hi) = ((b * 4 + r) * SLOTS + slot, (b * 4 + r + 1) * SLOTS + slot);
                if fresh {
                    rings[lo] = v;
                    rings[hi] = v;
                } else {
                    rings[lo] = rings[lo].min(v);
                    rings[hi] = rings[hi].max(v);
                }
            }
        }
    }

    /// Ends a block of `frames` samples. The meters and the fade are worked out at
    /// most every [`UPDATE`] samples: at a block size of 1 they would otherwise cost
    /// more than the sound.
    pub fn end(&mut self, frames: usize, level_match_db: f32) {
        let meters = self.meters.as_mut_slice();
        if self.loud {
            let end = self.position + frames as f64 * self.per_sample;
            if !self.playing {
                self.free = end.rem_euclid(QUARTERS);
            }
            meters[meter::HEAD] = (end.rem_euclid(QUARTERS) / QUARTERS) as f32;
            meters[meter::MATCH] = level_match_db;
        }
        self.pending += frames;
        self.loud_pending |= self.loud;
        if self.pending < UPDATE {
            return;
        }
        let (frames, loud) = (self.pending, self.loud_pending);
        self.pending = 0;
        self.loud_pending = false;
        let fall = (-(frames as f32) / (PEAK_SECONDS * self.rate)).exp();
        let level_k = 1.0 - (-(frames as f32) / (LEVEL_SECONDS * self.rate)).exp();
        for (i, m) in self.io.iter_mut().enumerate() {
            let (peak, level) = m.end(frames, fall, level_k);
            meters[2 * i] = peak;
            meters[2 * i + 1] = level;
        }
        for (b, m) in self.bands.iter_mut().enumerate() {
            let (peak, level) = m.end(frames, fall, level_k);
            meters[meter::BAND + 2 * b] = peak;
            meters[meter::BAND + 2 * b + 1] = level;
        }
        // Fade the rings: one bar's time constant.
        if !self.faded {
            let bar = (QUARTERS / self.per_sample) as f32;
            let k = (-(frames as f32) / bar).exp();
            let rings = self.rings.as_mut_slice();
            let mut largest = 0.0f32;
            for v in rings.iter_mut() {
                *v *= k;
                largest = largest.max(v.abs());
            }
            if !loud && largest < GONE {
                rings.fill(0.0);
                self.faded = true;
            }
        }
    }
}
