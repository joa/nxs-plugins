//! A probe for the host facts Schrödinger depends on. Not a plugin: it is loaded
//! once in Studio's dev mode, read off, and thrown away.
//!
//! It measures:
//!
//! - **Sidechain offset.** The same impulse on main and sidechain: the sample (counted
//!   from `init`) where each first crosses a threshold after a quiet stretch. The
//!   difference is the offset; 0 means "same frame index" (contract §3).
//!   Impulses need quiet around them; for any other material (a drum loop on both)
//!   the probe also cross-correlates main and sidechain once a second over
//!   `XCORR_WINDOW` samples at lags up to ±`XCORR_LAGS`, and reports the best lag and
//!   its normalised correlation (1.0 = identical signals).
//! - **Process while stopped.** Blocks and samples processed while the playing flag
//!   is 0.
//! - **Where a render starts.** The host calls `reset()` at the start of an offline
//!   render (contract §4); the first block after a reset records its song position.
//! - **Block sizes.** Smallest, largest, most common, how many distinct sizes.
//! - **Jumps.** Blocks whose start position isn't where the last block ended (loops,
//!   seeks): how many, and the last one's from and to.
//!
//! Counters are never cleared, not even by `reset()`: what happens around a reset is
//! part of what is measured.
//!
//! **Reading it.** Live, the UI shows everything (buffer `probe`). A server render
//! never loads the UI (contract §6), so with Output = Data the same numbers are also
//! sent as audio: records of Manchester-coded bits (a bit is two half-symbols of
//! opposite sign, `+−` for 1, `−+` for 0), each half `HALF` samples long, records
//! back to back at a fixed phase of the sample counter. Only the sign of each half
//! matters, so gain, normalising and a lossy bounce don't break it. `decode.mjs`
//! reads them back from a bounced WAV.
//!
//! ```text
//!  record:  16 × bit 1 (preamble) │ SYNC (32 bits) │ WORDS × 32 bits │ CRC-32
//! ```

use nxs::{Audio, Host, Plugin, SharedBuffer};

pub mod params {
    /// 0 Data (records as audio), 1 Clicks (on every quarter of the song position,
    /// louder on every fourth), 2 Silent.
    pub const OUTPUT: u32 = 0;
}

/// Samples per half bit. 24 at 48 kHz puts the preamble's square wave at 1 kHz,
/// well inside what any bounce format keeps.
pub const HALF: u64 = 24;
pub const BIT: u64 = 2 * HALF;
pub const PREAMBLE_BITS: usize = 16;
pub const SYNC: u32 = 0x5C47_A3D1;
/// Payload words per record (see [`Record`]), then one CRC-32 word.
pub const WORDS: usize = 36;
pub const RECORD_BITS: usize = PREAMBLE_BITS + 32 + 32 * (WORDS + 1);
pub const RECORD_SAMPLES: u64 = RECORD_BITS as u64 * BIT;
/// Output level of the data and click signals.
const LEVEL: f32 = 0.25;

/// Onset detection: a level above `ONSET` after at least `QUIET_SECONDS` below `QUIET`.
const ONSET: f32 = 0.25;
const QUIET: f32 = 0.02;
const QUIET_SECONDS: f32 = 0.05;
/// Onsets on main and sidechain further apart than this aren't the same impulse.
const PAIR_SECONDS: f32 = 1.0;
/// Cross-correlation: window and largest lag, in samples; ring of their sum.
const XCORR_WINDOW: usize = 4096;
const XCORR_LAGS: usize = 1024;
const RING: usize = 8192;

/// Slots of the UI buffer. Counters are split into two floats (high and low 24 bits)
/// so they stay exact; positions into whole quarters and the fraction.
pub mod slot {
    pub const SAMPLES: usize = 0; // 2
    pub const BLOCKS: usize = 2; // 2
    pub const BLOCKS_STOPPED: usize = 4; // 2
    pub const SAMPLES_STOPPED: usize = 6; // 2
    pub const PLAYING: usize = 8;
    pub const POSITION: usize = 9; // 2
    pub const TEMPO: usize = 11;
    pub const SPQ: usize = 12;
    pub const SAMPLE_RATE: usize = 13;
    pub const RESETS: usize = 14;
    pub const RESET_AT: usize = 15; // 2
    pub const FIRST_PLAYING: usize = 17;
    pub const FIRST_POSITION: usize = 18; // 2
    pub const FIRST_AT: usize = 20; // 2
    pub const BLOCK_MIN: usize = 22;
    pub const BLOCK_MAX: usize = 23;
    pub const BLOCK_LAST: usize = 24;
    pub const BLOCK_MODE: usize = 25;
    pub const BLOCK_DISTINCT: usize = 26;
    pub const JUMPS: usize = 27;
    pub const JUMP_FROM: usize = 28; // 2
    pub const JUMP_TO: usize = 30; // 2
    pub const SC_FLAG: usize = 32;
    pub const SC_BLOCKS: usize = 33;
    pub const MAIN_ONSETS: usize = 34;
    pub const SC_ONSETS: usize = 35;
    pub const PAIRS: usize = 36;
    pub const OFFSET: usize = 37;
    pub const MAIN_ONSET_IN_BLOCK: usize = 38;
    pub const SC_ONSET_IN_BLOCK: usize = 39;
    pub const XCORR_LAG: usize = 40;
    pub const XCORR_PEAK: usize = 41;
    pub const LEN: usize = 42;
}

/// Song position, NaN while stopped.
fn position_or_nan(p: Option<f64>) -> f64 {
    p.unwrap_or(f64::NAN)
}

#[derive(Default)]
struct Onsets {
    quiet: u64,
    count: u32,
    last: Option<u64>,
    last_in_block: u32,
}

impl Onsets {
    /// Feeds one sample's level; true on an onset.
    fn tick(&mut self, level: f32, quiet_samples: u64) -> bool {
        let onset = level >= ONSET && self.quiet >= quiet_samples;
        if level < QUIET {
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        onset
    }
}

pub struct Probe {
    sample_rate: f32,
    samples: u64,
    blocks: u64,
    blocks_stopped: u64,
    samples_stopped: u64,
    resets: u32,
    reset_at: u64,
    /// The first block after a reset is still to come.
    after_reset: bool,
    first_playing: bool,
    first_position: f64,
    first_at: u64,
    histogram: Box<[u32; 4097]>,
    block_min: u32,
    block_max: u32,
    block_last: u32,
    expected: Option<f64>,
    jumps: u32,
    jump_from: f64,
    jump_to: f64,
    sc_flag: bool,
    sc_blocks: u32,
    main: Onsets,
    side: Onsets,
    pairs: u32,
    offset: i32,
    transport: nxs::Transport,
    position: f64,
    /// The record being sent and its bits.
    record: [u32; WORDS + 1],
    ui: SharedBuffer,
    last_quarter: Option<i64>,
    /// The last `RING` samples of main and sidechain (mono), and how many in a row
    /// had the sidechain connected.
    main_ring: Box<[f32; RING]>,
    side_ring: Box<[f32; RING]>,
    ring_pos: usize,
    connected_run: usize,
    xcorr_lag: i32,
    xcorr_peak: f32,
}

impl Probe {
    /// The payload of one record, snapshotted at its first sample.
    fn snapshot(&mut self, position: f64) {
        let mut w = [0_u32; WORDS + 1];
        let mut i = 0;
        let mut put64 = |w: &mut [u32; WORDS + 1], bits: u64| {
            w[i] = (bits >> 32) as u32;
            w[i + 1] = bits as u32;
            i += 2;
        };
        put64(&mut w, self.samples); // 0-1 record start, samples since init
        put64(&mut w, position.to_bits()); // 2-3 song position at that sample
        put64(&mut w, self.transport.samples_per_quarter.to_bits()); // 4-5
        put64(&mut w, self.transport.tempo_bpm.to_bits()); // 6-7
        put64(&mut w, self.reset_at); // 8-9
        put64(&mut w, self.first_position.to_bits()); // 10-11
        put64(&mut w, self.first_at); // 12-13
        put64(&mut w, self.jump_from.to_bits()); // 14-15
        put64(&mut w, self.jump_to.to_bits()); // 16-17
        put64(&mut w, self.blocks); // 18-19
        put64(&mut w, self.blocks_stopped); // 20-21
        let rest = [
            self.sample_rate.to_bits(),                        // 22
            self.transport.position_quarters.is_some() as u32, // 23
            self.resets,                                       // 24
            self.first_playing as u32,                         // 25
            self.block_min,                                    // 26
            self.block_max,                                    // 27
            self.block_mode(),                                 // 28
            self.block_distinct(),                             // 29
            self.jumps,                                        // 30
            self.sc_blocks,                                    // 31
            self.pairs,                                        // 32
            self.offset as u32,                                // 33
            self.xcorr_lag as u32,                             // 34
            self.xcorr_peak.to_bits(),                         // 35
        ];
        w[i..i + rest.len()].copy_from_slice(&rest);
        w[WORDS] = crc32(&w[..WORDS]);
        self.record = w;
    }

    /// Bit `n` of the current record (preamble, sync, payload, CRC), MSB first.
    fn bit(&self, n: usize) -> bool {
        if n < PREAMBLE_BITS {
            return true;
        }
        let n = n - PREAMBLE_BITS;
        let word = if n < 32 {
            SYNC
        } else {
            self.record[n / 32 - 1]
        };
        (word >> (31 - n % 32)) & 1 == 1
    }

    /// The lag at which the sidechain best matches main: side[t + lag] ≈ main[t].
    /// About 8 M multiply-adds, once a second: a probe can afford it.
    ///
    /// Samples are addressed by how far back they are (1 = the newest). Main is read
    /// `LAGS + 1 ..= LAGS + WINDOW` back, so `side` at `back − lag` stays within
    /// `1 ..= 2·LAGS + WINDOW` back, inside the ring.
    fn cross_correlate(&mut self) {
        let pos = self.ring_pos;
        let at = |ring: &[f32; RING], back: usize| ring[(pos + RING - back) % RING];
        let main_back = |j: usize| XCORR_LAGS + 1 + j;
        let window_energy = |ring: &[f32; RING], lag: i32| -> f32 {
            (0..XCORR_WINDOW)
                .map(|j| at(ring, (main_back(j) as i32 - lag) as usize).powi(2))
                .sum()
        };
        let mut best = (0_i32, f32::MIN);
        for lag in -(XCORR_LAGS as i32)..=XCORR_LAGS as i32 {
            let sum: f32 = (0..XCORR_WINDOW)
                .map(|j| {
                    let back = main_back(j);
                    at(&self.main_ring, back) * at(&self.side_ring, (back as i32 - lag) as usize)
                })
                .sum();
            if sum > best.1 {
                best = (lag, sum);
            }
        }
        let norm =
            (window_energy(&self.main_ring, 0) * window_energy(&self.side_ring, best.0)).sqrt();
        if norm > 1e-9 {
            self.xcorr_lag = best.0;
            self.xcorr_peak = best.1 / norm;
        }
    }

    fn block_mode(&self) -> u32 {
        let mut best = (0, 0);
        for (size, &count) in self.histogram.iter().enumerate() {
            if count > best.1 {
                best = (size as u32, count);
            }
        }
        best.0
    }

    fn block_distinct(&self) -> u32 {
        self.histogram.iter().filter(|&&c| c > 0).count() as u32
    }

    fn publish(&mut self) {
        let split = |v: u64| [(v >> 24) as f32, (v & 0xFF_FFFF) as f32];
        let quarters = |q: f64| [q.floor() as f32, (q - q.floor()) as f32];
        let (mode, distinct) = (self.block_mode(), self.block_distinct());
        let ui = self.ui.as_mut_slice();
        ui[slot::SAMPLES..slot::SAMPLES + 2].copy_from_slice(&split(self.samples));
        ui[slot::BLOCKS..slot::BLOCKS + 2].copy_from_slice(&split(self.blocks));
        ui[slot::BLOCKS_STOPPED..slot::BLOCKS_STOPPED + 2]
            .copy_from_slice(&split(self.blocks_stopped));
        ui[slot::SAMPLES_STOPPED..slot::SAMPLES_STOPPED + 2]
            .copy_from_slice(&split(self.samples_stopped));
        ui[slot::PLAYING] = self.transport.position_quarters.is_some() as u32 as f32;
        ui[slot::POSITION..slot::POSITION + 2].copy_from_slice(&quarters(self.position));
        ui[slot::TEMPO] = self.transport.tempo_bpm as f32;
        ui[slot::SPQ] = self.transport.samples_per_quarter as f32;
        ui[slot::SAMPLE_RATE] = self.sample_rate;
        ui[slot::RESETS] = self.resets as f32;
        ui[slot::RESET_AT..slot::RESET_AT + 2].copy_from_slice(&split(self.reset_at));
        ui[slot::FIRST_PLAYING] = self.first_playing as u32 as f32;
        ui[slot::FIRST_POSITION..slot::FIRST_POSITION + 2]
            .copy_from_slice(&quarters(self.first_position));
        ui[slot::FIRST_AT..slot::FIRST_AT + 2].copy_from_slice(&split(self.first_at));
        ui[slot::BLOCK_MIN] = self.block_min as f32;
        ui[slot::BLOCK_MAX] = self.block_max as f32;
        ui[slot::BLOCK_LAST] = self.block_last as f32;
        ui[slot::BLOCK_MODE] = mode as f32;
        ui[slot::BLOCK_DISTINCT] = distinct as f32;
        ui[slot::JUMPS] = self.jumps as f32;
        ui[slot::JUMP_FROM..slot::JUMP_FROM + 2].copy_from_slice(&quarters(self.jump_from));
        ui[slot::JUMP_TO..slot::JUMP_TO + 2].copy_from_slice(&quarters(self.jump_to));
        ui[slot::SC_FLAG] = self.sc_flag as u32 as f32;
        ui[slot::SC_BLOCKS] = self.sc_blocks as f32;
        ui[slot::MAIN_ONSETS] = self.main.count as f32;
        ui[slot::SC_ONSETS] = self.side.count as f32;
        ui[slot::PAIRS] = self.pairs as f32;
        ui[slot::OFFSET] = self.offset as f32;
        ui[slot::MAIN_ONSET_IN_BLOCK] = self.main.last_in_block as f32;
        ui[slot::SC_ONSET_IN_BLOCK] = self.side.last_in_block as f32;
        ui[slot::XCORR_LAG] = self.xcorr_lag as f32;
        ui[slot::XCORR_PEAK] = self.xcorr_peak;
    }
}

impl Plugin for Probe {
    const NUM_PARAMS: i32 = 1;

    fn new(sample_rate: f32, _host: &Host) -> Self {
        let (ui, _) = SharedBuffer::expose("probe", slot::LEN);
        Self {
            sample_rate,
            samples: 0,
            blocks: 0,
            blocks_stopped: 0,
            samples_stopped: 0,
            resets: 0,
            reset_at: 0,
            after_reset: true, // the first block after load counts as "first" too
            first_playing: false,
            first_position: f64::NAN,
            first_at: 0,
            histogram: Box::new([0; 4097]),
            block_min: u32::MAX,
            block_max: 0,
            block_last: 0,
            expected: None,
            jumps: 0,
            jump_from: f64::NAN,
            jump_to: f64::NAN,
            sc_flag: false,
            sc_blocks: 0,
            main: Onsets::default(),
            side: Onsets::default(),
            pairs: 0,
            offset: 0,
            transport: nxs::Transport {
                tempo_bpm: 0.0,
                samples_per_quarter: 0.0,
                position_quarters: None,
            },
            position: f64::NAN,
            record: [0; WORDS + 1],
            ui,
            last_quarter: None,
            main_ring: Box::new([0.0; RING]),
            side_ring: Box::new([0.0; RING]),
            ring_pos: 0,
            connected_run: 0,
            xcorr_lag: 0,
            xcorr_peak: 0.0,
        }
    }

    fn process(&mut self, host: &Host, audio: Audio<'_>) {
        let frames = audio.frames();
        let t = host.transport();
        self.transport = t;
        let spq = t.samples_per_quarter;
        let p0 = t.position_quarters;
        self.position = position_or_nan(p0);

        self.blocks += 1;
        self.histogram[frames.min(4096)] += 1;
        self.block_min = self.block_min.min(frames as u32);
        self.block_max = self.block_max.max(frames as u32);
        self.block_last = frames as u32;
        if p0.is_none() {
            self.blocks_stopped += 1;
            self.samples_stopped += frames as u64;
        }
        if self.after_reset {
            self.after_reset = false;
            self.first_playing = p0.is_some();
            self.first_position = self.position;
            self.first_at = self.samples;
        }
        // A jump: the block doesn't start where the last one ended (more than a
        // sample off).
        if let (Some(p), Some(e)) = (p0, self.expected)
            && ((p - e) * spq).abs() > 1.0
        {
            self.jumps += 1;
            self.jump_from = e;
            self.jump_to = p;
        }
        self.expected = p0.map(|p| p + frames as f64 / spq);

        let sidechain = host.sidechain(frames);
        self.sc_flag = sidechain.is_some();
        if self.sc_flag {
            self.sc_blocks += 1;
        }

        let quiet = (QUIET_SECONDS * self.sample_rate) as u64;
        let pair = (PAIR_SECONDS * self.sample_rate) as u64;
        let mode = host.param(params::OUTPUT).round() as i32;
        for i in 0..frames {
            let n = self.samples;
            let main_level = audio.in_left[i].abs().max(audio.in_right[i].abs());
            let mut paired = None;
            if self.main.tick(main_level, quiet) {
                self.main.count += 1;
                self.main.last = Some(n);
                self.main.last_in_block = i as u32;
                paired = self.side.last.map(|s| s as i64 - n as i64);
            }
            if let Some((l, r)) = sidechain {
                let level = l[i].abs().max(r[i].abs());
                if self.side.tick(level, quiet) {
                    self.side.count += 1;
                    self.side.last = Some(n);
                    self.side.last_in_block = i as u32;
                    paired = self.main.last.map(|m| n as i64 - m as i64);
                }
            }
            if let Some(offset) = paired
                && offset.unsigned_abs() <= pair
            {
                self.pairs += 1;
                self.offset = offset as i32;
            }
            self.main_ring[self.ring_pos] = audio.in_left[i] + audio.in_right[i];
            self.side_ring[self.ring_pos] = sidechain.map_or(0.0, |(l, r)| l[i] + r[i]);
            self.ring_pos = (self.ring_pos + 1) % RING;
            self.connected_run = if sidechain.is_some() {
                self.connected_run + 1
            } else {
                0
            };
            if self.connected_run >= RING && n.is_multiple_of(self.sample_rate as u64) {
                self.cross_correlate();
            }

            let phase = n % RECORD_SAMPLES;
            if phase == 0 {
                let at = p0.map(|p| p + i as f64 / spq);
                self.snapshot(position_or_nan(at));
            }
            let out = match mode {
                0 => {
                    let bit = self.bit((phase / BIT) as usize);
                    let first_half = phase % BIT < HALF;
                    if bit == first_half { LEVEL } else { -LEVEL }
                }
                1 => {
                    // A click on the first sample at or after every quarter.
                    let quarter = p0.map(|p| (p + i as f64 / spq).floor() as i64);
                    let click = match (quarter, self.last_quarter) {
                        (Some(q), Some(last)) if q != last => {
                            if q.rem_euclid(4) == 0 {
                                1.0
                            } else {
                                0.5
                            }
                        }
                        _ => 0.0,
                    };
                    self.last_quarter = quarter;
                    click * LEVEL * 2.0
                }
                _ => 0.0,
            };
            audio.out_left[i] = out;
            audio.out_right[i] = out;
            self.samples += 1;
        }
        self.publish();
    }

    fn reset(&mut self) {
        self.resets += 1;
        self.reset_at = self.samples;
        self.after_reset = true;
        self.expected = None;
        self.last_quarter = None;
    }
}

/// CRC-32 (IEEE) over the words, big-endian bytes.
pub fn crc32(words: &[u32]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for w in words {
        for b in w.to_be_bytes() {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
    }
    !crc
}

nxs::export_effect!(Probe);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_standard_check_value() {
        // "123456789" padded is not word-aligned; check a known word instead:
        // CRC-32 of bytes 00 00 00 00 is 0x2144DF1C.
        assert_eq!(crc32(&[0]), 0x2144_DF1C);
    }

    /// A record lasts about a second at 48 kHz, so any bounce of a few seconds holds one.
    const _: () = assert!(RECORD_SAMPLES < 60_000);
}
