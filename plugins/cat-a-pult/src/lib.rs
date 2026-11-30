//! Cat-a-pult: a three-band distortion with five types.
//!
//! ```text
//!        ┌──────────────────────────── 2× ──────────────────────────┐
//!  in ─ up ─ crossover ─┬─ low  ─ type ─ × match ─ Tone ─ Gain ─┐     │
//!        │   (LR4 ×2)   ├─ mid  ─ type ─ × match ─ Tone ─ Gain ─┼─ Mix ─ down ─ Output ─ out
//!        │              └─ high ─ type ─ × match ─ Tone ─ Gain ─┘  ▲  │
//!        │                 └──── unshaped bands (dry) ─────────────┘  │
//!        │                 level match: Σ dry vs Σ shaped (level.rs)  │
//!        └────────────────────────────────────────────────────────────┘
//! ```
//!
//! Everything between the two halfband filters runs at twice the host rate, so the
//! harmonics the types make up to 48 kHz (at 48 kHz) are filtered instead of folding,
//! and ADAA keeps the ones above from folding much. One interpolator and one
//! decimator per channel serve all three bands: they are linear, so resampling the
//! sum is resampling each band.
//!
//! - **Dry for Mix** is the sum of the unshaped bands, delayed like the shaped ones:
//!   the crossover's own output. Mixing that with the shaped bands can't comb, and at
//!   Drive 0 every Mix setting gives the same flat sum.
//! - **Bypass** plays the input delayed by [`LATENCY`], crossfaded over 20 ms, so a
//!   comparison hears the sound change, not the timing.
//! - **Latency**: [`LATENCY`] samples (46): the halfbands (38.5) and a stage (7.5: the
//!   4× path, to which the 2× types are padded).
//!   NXS can't report latency to the host; it is under a millisecond.
//! - The **display** draws one bar (4 quarter notes; the DSP has no time signature)
//!   around three rings, one per band, input and output, indexed by the song position
//!   so a looping beat stands still, fading behind the write head; plus meters: see
//!   [`display`].

pub mod band;
pub mod curves;
pub mod display;
pub mod level;
pub mod types;

use nxs::{Audio, Host, Plugin};
use nxs_dsp::crossover::Crossover;
use nxs_dsp::halfband::{Decimator, Interpolator};
use nxs_dsp::{Smoothed, db_to_gain};

use band::{Band, BandIo, BandParams};
use display::Display;
use level::LevelMatch;
use types::{Curves, Kind, STAGE_DELAY};

/// Param ids. They must match `plugin.json`.
pub mod params {
    pub const LOW_SPLIT: u32 = 0;
    pub const HIGH_SPLIT: u32 = 1;
    /// First id of each band's block: Type, Gain, Drive, Tone.
    pub const BANDS: [u32; 3] = [2, 6, 10];
    pub const TYPE: u32 = 0;
    pub const GAIN: u32 = 1;
    pub const DRIVE: u32 = 2;
    pub const TONE: u32 = 3;
    pub const MIX: u32 = 14;
    pub const OUTPUT: u32 = 15;
    /// The factory preset last picked; the UI applies it, the DSP ignores it.
    pub const PRESET: u32 = 16;
    /// On: the input, delayed by the latency (AGENTS.md, "Effects have a bypass").
    pub const BYPASS: u32 = 17;
}

/// Total latency in host samples: halfband pair (77 high-rate samples) + a stage (15).
pub const LATENCY: usize = (77 + STAGE_DELAY) / 2;
const _: () = assert!(
    (77 + STAGE_DELAY).is_multiple_of(2),
    "the latency must be whole host samples"
);

/// Bypass crossfade, seconds.
const BYPASS_FADE_SECONDS: f32 = 0.02;
/// Host samples per inner chunk (buffers are sized for it).
const CHUNK: usize = 128;
/// High-rate samples between crossover coefficient updates while the splits glide.
const SPLIT_STEP: usize = 16;
/// Lowest and highest edge of the audible range, for Tone's corners.
const BOTTOM_HZ: f32 = 30.0;
const TOP_HZ: f32 = 16000.0;

pub struct CatAPult {
    rate: f32,
    curves: Curves,
    up: [Interpolator; 2],
    down: [Decimator; 2],
    crossover: [Crossover; 2],
    /// Split frequencies as they glide (log Hz).
    splits: [Smoothed; 2],
    bands: [Band; 3],
    /// Scratch at the high rate: [band][channel][sample], shaped and dry.
    shaped: Box<[[[f32; 2 * CHUNK]; 2]; 3]>,
    dry: Box<[[[f32; 2 * CHUNK]; 2]; 3]>,
    unmatched: Box<[[[f32; 2 * CHUNK]; 2]; 3]>,
    /// The summed bands, dry and unmatched, for the level match: [channel][sample].
    sums: Box<[[[f32; 2 * CHUNK]; 2]; 2]>,
    level: LevelMatch,
    /// The level match's gain the last chunk ended on.
    level_applied: f64,
    mix: Smoothed,
    output: Smoothed,
    /// 1 while bypassed, gliding over 20 ms; and the input delayed by the latency.
    bypass: Smoothed,
    bypass_delay: Box<[[f32; LATENCY]; 2]>,
    bypass_pos: usize,
    display: Display,
    derived: Derived,
    corners_for: (f32, f32),
    corners: [f32; 3],
    split_count: usize,
}

/// Params turned into what the DSP uses (gains from dB, splits as logarithms), worked
/// out again only when a param moved: at a block size of 1 the `powf`s and `ln`s
/// would otherwise cost more than a band.
#[derive(Clone, Copy)]
struct Derived {
    raw: [f32; NUM_PARAMS],
    gains: [f32; 3],
    output: f32,
    splits: [f32; 2],
}

const NUM_PARAMS: usize = params::BYPASS as usize + 1;

impl Derived {
    fn read(host: &Host) -> [f32; NUM_PARAMS] {
        core::array::from_fn(|id| host.param(id as u32))
    }

    fn new(raw: [f32; NUM_PARAMS]) -> Self {
        let gain = |id: u32| db_to_gain(raw[id as usize]);
        Self {
            raw,
            gains: params::BANDS.map(|base| gain(base + params::GAIN)),
            output: gain(params::OUTPUT),
            splits: [
                raw[params::LOW_SPLIT as usize].clamp(20.0, 2000.0).ln(),
                raw[params::HIGH_SPLIT as usize].clamp(500.0, 20000.0).ln(),
            ],
        }
    }

    fn update(&mut self, host: &Host) {
        let raw = Self::read(host);
        if raw != self.raw {
            *self = Self::new(raw);
        }
    }

    fn band(&self, band: usize, corner_hz: f32) -> BandParams {
        let base = params::BANDS[band] as usize;
        BandParams {
            kind: Kind::from_param(self.raw[base + params::TYPE as usize]),
            drive_db: self.raw[base + params::DRIVE as usize].clamp(0.0, types::DRIVE_MAX),
            gain: self.gains[band],
            tone: (self.raw[base + params::TONE as usize] / 100.0).clamp(-1.0, 1.0),
            corner_hz,
        }
    }
}

/// Tone's corner in each band: the geometric middle of the band.
fn corners(low_split: f32, high_split: f32) -> [f32; 3] {
    [
        (BOTTOM_HZ * low_split).sqrt(),
        (low_split * high_split).sqrt(),
        (high_split * TOP_HZ).sqrt(),
    ]
}

impl Plugin for CatAPult {
    const NUM_PARAMS: i32 = NUM_PARAMS as i32;

    fn new(sample_rate: f32, host: &Host) -> Self {
        let curves = Curves::new(sample_rate);
        let high_rate = 2.0 * sample_rate;
        let derived = Derived::new(Derived::read(host));
        let (lo, hi) = (derived.splits[0].exp(), derived.splits[1].exp());
        let c = corners(lo, hi);
        let bands = [0, 1, 2].map(|b| Band::new(high_rate as f64, &derived.band(b, c[b]), &curves));
        Self {
            rate: sample_rate,
            up: [Interpolator::new(), Interpolator::new()],
            down: [Decimator::new(), Decimator::new()],
            crossover: [
                Crossover::new(lo, hi, high_rate),
                Crossover::new(lo, hi, high_rate),
            ],
            splits: [
                Smoothed::new(lo.ln(), 0.03, high_rate / SPLIT_STEP as f32),
                Smoothed::new(hi.ln(), 0.03, high_rate / SPLIT_STEP as f32),
            ],
            bands,
            curves,
            shaped: Box::new([[[0.0; 2 * CHUNK]; 2]; 3]),
            dry: Box::new([[[0.0; 2 * CHUNK]; 2]; 3]),
            unmatched: Box::new([[[0.0; 2 * CHUNK]; 2]; 3]),
            sums: Box::new([[[0.0; 2 * CHUNK]; 2]; 2]),
            level: LevelMatch::new(high_rate as f64),
            level_applied: 1.0,
            mix: Smoothed::new(host.param(params::MIX).clamp(0.0, 1.0), 0.02, sample_rate),
            output: Smoothed::new(db_to_gain(host.param(params::OUTPUT)), 0.02, sample_rate),
            bypass: Smoothed::new(
                if derived.raw[params::BYPASS as usize] >= 0.5 {
                    1.0
                } else {
                    0.0
                },
                BYPASS_FADE_SECONDS / 3.0,
                sample_rate,
            ),
            bypass_delay: Box::new([[0.0; LATENCY]; 2]),
            bypass_pos: 0,
            display: Display::new(sample_rate),
            derived,
            corners_for: (lo.ln(), hi.ln()),
            corners: c,
            split_count: 0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        self.render(host, audio);
    }

    fn reset(&mut self) {
        self.clear();
    }
}

impl CatAPult {
    /// The curves, for measurements that switch a type between 2× and 4×.
    #[doc(hidden)]
    pub fn curves_mut(&mut self) -> &mut Curves {
        &mut self.curves
    }

    /// The display's rings and meters buffers.
    pub fn display(&self) -> &Display {
        &self.display
    }

    fn render(&mut self, host: &Host, audio: Audio<'_>) {
        self.derived.update(host);
        let d = self.derived;
        self.splits[0].set_target(d.splits[0]);
        self.splits[1].set_target(d.splits[1]);
        self.mix
            .set_target(d.raw[params::MIX as usize].clamp(0.0, 1.0));
        self.output.set_target(d.output);
        self.bypass
            .set_target(if d.raw[params::BYPASS as usize] >= 0.5 {
                1.0
            } else {
                0.0
            });
        let high_rate = 2.0 * self.rate;

        let frames = audio.frames();
        self.display.begin(&host.transport());
        let mut start = 0;
        while start < frames {
            let n = CHUNK.min(frames - start);
            // Band params with Tone's corners where the splits are now.
            let now = (self.splits[0].value(), self.splits[1].value());
            if now != self.corners_for {
                self.corners_for = now;
                self.corners = corners(now.0.exp(), now.1.exp());
            }
            let c = self.corners;
            let p = [0, 1, 2].map(|b| d.band(b, c[b]));

            // Up, and split into bands.
            for ch in 0..2 {
                let input = if ch == 0 {
                    audio.in_left
                } else {
                    audio.in_right
                };
                for i in 0..n {
                    let (a, b) = self.up[ch].process(input[start + i]);
                    for (j, x) in [a, b].into_iter().enumerate() {
                        let k = 2 * i + j;
                        // The splits glide one step every SPLIT_STEP high-rate samples,
                        // counted across blocks.
                        if ch == 0 {
                            self.split_count += 1;
                        }
                        if ch == 0 && self.split_count.is_multiple_of(SPLIT_STEP) {
                            let before = (self.splits[0].value(), self.splits[1].value());
                            let now = (self.splits[0].tick(), self.splits[1].tick());
                            if now != before {
                                let (l, h) = (now.0.exp(), now.1.exp());
                                self.crossover[0].set(l, h, high_rate);
                                self.crossover[1].set(l, h, high_rate);
                            }
                        }
                        let bands = self.crossover[ch].tick(x);
                        for b in 0..3 {
                            self.shaped[b][ch][k] = bands[b];
                        }
                    }
                }
            }
            // Shape each band, all with the level match's gain, gliding from where the
            // last chunk ended to where the match is now.
            let level = (self.level_applied, self.level.gain());
            self.level_applied = level.1;
            for b in 0..3 {
                let [shaped_l, shaped_r] = &mut self.shaped[b];
                let [dry_l, dry_r] = &mut self.dry[b];
                let [raw_l, raw_r] = &mut self.unmatched[b];
                let io = BandIo {
                    out: [&mut shaped_l[..2 * n], &mut shaped_r[..2 * n]],
                    dry: [&mut dry_l[..2 * n], &mut dry_r[..2 * n]],
                    unmatched: [&mut raw_l[..2 * n], &mut raw_r[..2 * n]],
                };
                self.bands[b].process(&p[b], &self.curves, io, level);
            }
            // Weigh the summed bands for the next chunk.
            for ch in 0..2 {
                for k in 0..2 * n {
                    self.sums[0][ch][k] = (0..3).map(|b| self.dry[b][ch][k]).sum();
                    self.sums[1][ch][k] = (0..3).map(|b| self.unmatched[b][ch][k]).sum();
                }
            }
            let [dry_sum, wet_sum] = &*self.sums;
            self.level.weigh(
                [&dry_sum[0][..2 * n], &dry_sum[1][..2 * n]],
                [&wet_sum[0][..2 * n], &wet_sum[1][..2 * n]],
            );
            // Mix at the high rate, then down.
            for i in 0..n {
                let mix = self.mix.tick();
                let output = self.output.tick();
                let mut out = [0.0f32; 2];
                for (ch, o) in out.iter_mut().enumerate() {
                    let mut pair = [0.0f32; 2];
                    for (j, v) in pair.iter_mut().enumerate() {
                        let k = 2 * i + j;
                        let (mut wet, mut dry) = (0.0, 0.0);
                        for b in 0..3 {
                            wet += self.shaped[b][ch][k];
                            dry += self.dry[b][ch][k];
                        }
                        *v = dry + mix * (wet - dry);
                    }
                    let y = self.down[ch].process(pair[0], pair[1]) * output;
                    // A last guard: the stages are bounded, but never hand the host a
                    // non-finite sample.
                    *o = if y.is_finite() {
                        y.clamp(-64.0, 64.0)
                    } else {
                        0.0
                    };
                }
                // Bypass: the input, delayed by the latency, crossfaded in.
                let bypass = self.bypass.tick();
                let input = [audio.in_left[start + i], audio.in_right[start + i]];
                for (ch, o) in out.iter_mut().enumerate() {
                    let delayed = self.bypass_delay[ch][self.bypass_pos];
                    self.bypass_delay[ch][self.bypass_pos] = input[ch];
                    // Fully bypassed it is the input itself, bit for bit.
                    *o = if bypass == 1.0 {
                        delayed
                    } else {
                        *o + bypass * (delayed - *o)
                    };
                }
                self.bypass_pos = if self.bypass_pos + 1 == LATENCY {
                    0
                } else {
                    self.bypass_pos + 1
                };
                audio.out_left[start + i] = out[0];
                audio.out_right[start + i] = out[1];
                let k = 2 * i + 1;
                let mono = |x: &[[f32; 2 * CHUNK]; 2]| 0.5 * (x[0][k] + x[1][k]);
                self.display.sample(
                    start + i,
                    [audio.in_left[start + i], audio.in_right[start + i]],
                    out,
                    [0, 1, 2].map(|b| mono(&self.dry[b])),
                    [0, 1, 2].map(|b| mono(&self.shaped[b])),
                );
            }
            start += n;
        }
        self.display.end(frames, self.level.gain_db());
    }

    fn clear(&mut self) {
        for ch in 0..2 {
            self.up[ch].reset();
            self.down[ch].reset();
            self.crossover[ch].reset();
        }
        for b in &mut self.bands {
            b.reset();
        }
        self.level.reset();
        self.level_applied = 1.0;
        *self.bypass_delay = [[0.0; LATENCY]; 2];
        self.display.reset();
    }
}

nxs::export_effect!(CatAPult);
