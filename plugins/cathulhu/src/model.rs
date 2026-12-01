//! The learned model: what the UI's analyser leaves in the custom state, decoded into
//! buffers that are allocated once (docs/cathulhu/design.md §5).
//!
//! The state holds `"model": "<base64>"`. Decoding never allocates, checks every count
//! against fixed capacities, and refuses anything truncated, corrupt or of another
//! version; the plugin then keeps the model it has. The encoder is `encode` in
//! `learn.js`; a node test decodes every encoder output here (through the wasm).
//!
//! Bitstream (little-endian):
//!
//! ```text
//! header 32 B   "CTH" version tier S L NB F(u16) root(u16, ¼ cent over MIDI 0)
//!               hold0(u16) hold1(u16) refVelocity flags duration_ms(u16) 0…
//! S × 6 B       K, 0, B (u16 log code), source root (u16, ¼ cent)
//! L × 4 B       base frequency (u16, 1/4096 octave over C0), moving flag, 0
//! F × 1 B       Δt in ms (the first is the first breakpoint's time)
//! F × frame     gain (u8, ½ dB over −120 dB)
//!               per source: f0 (i16, 1/10 cent re the source root; −32768 unvoiced),
//!                           K amplitudes (u8, ½ dB under the gain; 255 silent)
//!               per lane:   amplitude (u8), and if moving a frequency step (i8 × 8
//!                           codes; −128 escapes to an absolute u16)
//!               NB noise band levels (u8, as amplitudes)
//! ```

/// The longest base64 text the state can hold for the model (64 KiB less the rest).
pub const MAX_TEXT: usize = 64_000;
/// The longest model in bytes.
pub const MAX_BYTES: usize = 48_000;
pub const MAX_FRAMES: usize = 4096;
pub const MAX_SOURCES: usize = 6;
pub const MAX_LANES: usize = 96;
/// Oscillators per voice: harmonics of all sources, or lanes.
pub const MAX_HARMONICS: usize = 128;
/// Noise bands.
pub const NB: usize = 20;
/// Silence, in dB.
pub const FLOOR_DB: f32 = -120.0;
/// Every stored amplitude or lane frequency takes at least a byte, so this bounds them.
const MAX_VALUES: usize = MAX_BYTES;
const VERSION: u8 = 1;
const SILENT: u8 = 255;
const LANE_BASE_HZ: f64 = 16.351_597_831_287_414;
const MIDI0_HZ: f64 = 8.175_798_915_643_707;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    /// One pitched note.
    Harmonic,
    /// Free partials: bells, mallets.
    Inharmonic,
    /// A chord taken apart into harmonic sources.
    Chord,
    /// A hit: noise with a few modes.
    Noisy,
    /// Anything else: tracked sinusoids and noise.
    Generic,
    /// A chord kept as one sound (lanes).
    ChordAsOne,
}

impl Tier {
    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Tier::Harmonic,
            1 => Tier::Inharmonic,
            2 => Tier::Chord,
            3 => Tier::Noisy,
            4 => Tier::Generic,
            5 => Tier::ChordAsOne,
            _ => return None,
        })
    }
}

/// One harmonic source (a note): its harmonic count, inharmonicity and where its
/// amplitudes start in [`Model::amps`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Source {
    pub k: usize,
    pub b: f32,
    pub root_hz: f64,
    pub amp_at: usize,
}

/// The decoded model. Amplitudes are dB of a sinusoid's amplitude; noise bands are dB
/// of the band's RMS. Frequencies are Hz; times are seconds.
pub struct Model {
    pub tier: Tier,
    pub root_hz: f64,
    pub ref_velocity: f32,
    pub duration: f32,
    pub hold: (f32, f32),
    pub frames: usize,
    pub times: Box<[f32]>,
    pub sources: [Source; MAX_SOURCES],
    pub source_count: usize,
    /// f0 of source `s` at breakpoint `f`: `f0[s * MAX_FRAMES + f]`, 0 when unvoiced.
    pub f0: Box<[f64]>,
    pub amps: Box<[f32]>,
    pub lanes: usize,
    pub lane_at: usize,
    /// Lane `l` at breakpoint `f`: `lane_freq[f * lanes + l]`.
    pub lane_freq: Box<[f64]>,
    /// The lanes' amplitudes pooled into the noise bands, per breakpoint: the
    /// spectral envelope that the lane formant rule reads.
    pub lane_env: Box<[f32]>,
    pub noise: Box<[f32]>,
    /// 10^(a/10) for every level a decoded amplitude can take (−120 dB + n/2, see
    /// [`level_power`]). `state_changed` runs on the audio thread, and a full model
    /// would otherwise take up to 40 000 `powf` to pool its lanes.
    level_power: [f32; LEVELS],
}

/// Steps of ½ dB above the floor a decoded amplitude can sit on (gain ≤ 254, q ≥ 0).
const LEVELS: usize = 256;

/// Why a model was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotBase64,
    Truncated,
    NotAModel,
    Version,
    TooBig,
}

/// Noise band edges in Hz: 20 bands evenly spaced on the ERB-number scale from 40 Hz
/// to 20 kHz (as `BAND_EDGES` in learn.js).
pub fn band_edges() -> [f32; NB + 1] {
    let erb = |f: f64| 21.4 * (1.0 + 0.00437 * f).log10();
    let inverse = |e: f64| (10f64.powf(e / 21.4) - 1.0) / 0.00437;
    let (lo, hi) = (erb(40.0), erb(20000.0));
    core::array::from_fn(|i| inverse(lo + (hi - lo) * i as f64 / NB as f64) as f32)
}

impl Model {
    /// Empty buffers at full capacity (call in `Plugin::new`), holding the built-in model.
    pub fn new() -> Self {
        let mut model = Self {
            tier: Tier::Harmonic,
            root_hz: 261.625_565_300_598_6,
            ref_velocity: 100.0,
            duration: 0.0,
            hold: (0.0, 0.0),
            frames: 0,
            times: vec![0.0; MAX_FRAMES].into_boxed_slice(),
            sources: [Source::default(); MAX_SOURCES],
            source_count: 0,
            f0: vec![0.0; MAX_SOURCES * MAX_FRAMES].into_boxed_slice(),
            amps: vec![FLOOR_DB; MAX_VALUES].into_boxed_slice(),
            lanes: 0,
            lane_at: 0,
            lane_freq: vec![0.0; MAX_VALUES].into_boxed_slice(),
            lane_env: vec![FLOOR_DB; MAX_FRAMES * NB].into_boxed_slice(),
            noise: vec![FLOOR_DB; MAX_FRAMES * NB].into_boxed_slice(),
            level_power: core::array::from_fn(|n| power_of(FLOOR_DB + n as f32 / 2.0)),
        };
        model.load_default();
        model
    }

    /// The built-in sound, for a device whose UI never learned one (empty state is
    /// normal: the contract's §5): a soft plucked string at middle C. Its brighter
    /// harmonics die away first, and a little noise marks the pluck.
    pub fn load_default(&mut self) {
        const K: usize = 40;
        const TIMES: [f32; 5] = [0.0, 0.004, 0.06, 1.2, 3.0];
        self.tier = Tier::Harmonic;
        self.root_hz = 261.625_565_300_598_6;
        self.ref_velocity = 100.0;
        self.frames = TIMES.len();
        self.duration = TIMES[TIMES.len() - 1];
        self.hold = (0.3, 0.9);
        self.times[..TIMES.len()].copy_from_slice(&TIMES);
        self.source_count = 1;
        self.sources[0] = Source {
            k: K,
            b: 1e-5,
            root_hz: self.root_hz,
            amp_at: 0,
        };
        self.lanes = 0;
        self.lane_at = K * TIMES.len();
        for (f, &t) in TIMES.iter().enumerate() {
            self.f0[f] = self.root_hz;
            for k in 0..K {
                let harmonic = (k + 1) as f32;
                // A string plucked near its end: about 1/k, each harmonic decaying
                // faster the higher it is.
                let start = -6.0 - 20.0 * harmonic.log10() - if f == 0 { 12.0 } else { 0.0 };
                let decay = t * (8.0 + 4.0 * harmonic);
                self.amps[f * K + k] = if f == TIMES.len() - 1 {
                    FLOOR_DB
                } else {
                    (start - decay).max(FLOOR_DB)
                };
            }
            for b in 0..NB {
                let level = match f {
                    0 | 1 => -54.0 - b as f32,
                    2 => -80.0,
                    _ => FLOOR_DB,
                };
                self.noise[f * NB + b] = level;
            }
        }
        self.pool_lane_envelopes();
    }

    /// Decodes base64 `text` into this model, using `scratch` (at least
    /// [`MAX_BYTES`]) for the bytes. On error the model's contents are unspecified;
    /// decode into a spare and swap on success.
    pub fn decode_text(&mut self, text: &[u8], scratch: &mut [u8]) -> Result<(), Refused> {
        let n = base64(text, scratch)?;
        self.decode(&scratch[..n])
    }

    /// Decodes model bytes (see the module docs).
    pub fn decode(&mut self, bytes: &[u8]) -> Result<(), Refused> {
        let mut r = Reader { bytes, at: 0 };
        if bytes.len() < 32 || &bytes[..3] != b"CTH" {
            return Err(Refused::NotAModel);
        }
        if bytes[3] != VERSION {
            return Err(Refused::Version);
        }
        r.at = 4;
        let tier = Tier::from_code(r.u8()?).ok_or(Refused::NotAModel)?;
        let s_count = r.u8()? as usize;
        let lanes = r.u8()? as usize;
        let bands = r.u8()? as usize;
        let frames = r.u16()? as usize;
        let root_hz = quarter_cents(r.u16()?);
        let hold = (r.u16()? as usize, r.u16()? as usize);
        let ref_velocity = r.u8()?;
        r.u8()?;
        r.u16()?;
        if bands != NB
            || s_count > MAX_SOURCES
            || lanes > MAX_LANES
            || frames == 0
            || frames > MAX_FRAMES
        {
            return Err(Refused::NotAModel);
        }
        r.at = 32;
        let mut amp_at = 0;
        for source in self.sources.iter_mut().take(s_count) {
            let k = r.u8()? as usize;
            r.u8()?;
            let b = b_code(r.u16()?);
            let root = quarter_cents(r.u16()?);
            if k == 0 || k > MAX_HARMONICS / s_count.max(1) {
                return Err(Refused::NotAModel);
            }
            *source = Source {
                k,
                b,
                root_hz: root,
                amp_at,
            };
            amp_at += k * frames;
        }
        let lane_at = amp_at;
        if lane_at + lanes * frames > MAX_VALUES || lanes * frames > MAX_VALUES {
            return Err(Refused::TooBig);
        }
        let mut codes = [0_i32; MAX_LANES];
        let mut moving = [false; MAX_LANES];
        // Each lane's frequency for the code it last had: a lane that keeps its code
        // (every static lane, most moving ones) needs no new `powf`.
        let mut hz = [0.0_f64; MAX_LANES];
        let mut hz_code = [-1_i32; MAX_LANES];
        for l in 0..lanes {
            codes[l] = r.u16()? as i32;
            moving[l] = r.u8()? != 0;
            r.u8()?;
        }
        let mut ms = 0_u32;
        for f in 0..frames {
            ms += r.u8()? as u32;
            self.times[f] = ms as f32 / 1000.0;
        }
        for f in 0..frames {
            let gain = FLOOR_DB + r.u8()? as f32 / 2.0;
            let level = |q: u8| {
                if q == SILENT {
                    FLOOR_DB
                } else {
                    gain - q as f32 / 2.0
                }
            };
            for s in 0..s_count {
                let source = self.sources[s];
                let code = r.i16()?;
                self.f0[s * MAX_FRAMES + f] = if code == i16::MIN {
                    0.0
                } else {
                    (source.root_hz * 2f64.powf(code as f64 / 12000.0)).clamp(1.0, 30000.0)
                };
                for k in 0..source.k {
                    self.amps[source.amp_at + f * source.k + k] = level(r.u8()?);
                }
            }
            for l in 0..lanes {
                self.amps[lane_at + f * lanes + l] = level(r.u8()?);
                if moving[l] {
                    let step = r.u8()?;
                    if step == 128 {
                        codes[l] = r.u16()? as i32;
                    } else {
                        codes[l] = (codes[l] + (step as i8 as i32) * 8).clamp(0, 65535);
                    }
                }
                if codes[l] != hz_code[l] {
                    hz_code[l] = codes[l];
                    hz[l] = LANE_BASE_HZ * 2f64.powf(codes[l] as f64 / 4096.0);
                }
                self.lane_freq[f * lanes + l] = hz[l];
            }
            for b in 0..NB {
                self.noise[f * NB + b] = level(r.u8()?);
            }
        }
        self.tier = tier;
        self.source_count = s_count;
        self.lanes = lanes;
        self.lane_at = lane_at;
        self.frames = frames;
        self.root_hz = root_hz;
        self.ref_velocity = ref_velocity.max(1) as f32;
        self.duration = self.times[frames - 1];
        self.hold = (
            self.times[hold.0.min(frames - 1)],
            self.times[hold.1.min(frames - 1)],
        );
        self.pool_lane_envelopes();
        Ok(())
    }

    /// Per breakpoint, the lanes' power summed into the noise bands (dB), with empty
    /// bands filled from their neighbours, as `laneEnvelopes` in learn.js.
    fn pool_lane_envelopes(&mut self) {
        let edges = band_edges();
        let lanes = self.lanes;
        for f in 0..self.frames {
            let row = &mut self.lane_env[f * NB..(f + 1) * NB];
            let mut power = [0.0_f32; NB];
            for l in 0..lanes {
                let a = self.amps[self.lane_at + f * lanes + l];
                if a <= FLOOR_DB {
                    continue;
                }
                if let Some(b) = band_of(&edges, self.lane_freq[f * lanes + l] as f32) {
                    power[b] += level_power(&self.level_power, a);
                }
            }
            for b in 0..NB {
                row[b] = if power[b] > 0.0 {
                    10.0 * power[b].log10()
                } else {
                    FLOOR_DB
                };
            }
            fill_gaps(row);
        }
    }

    /// The breakpoint at or before `t` and the fraction towards the next.
    pub fn locate(&self, t: f32) -> (usize, f32) {
        let times = &self.times[..self.frames];
        let j = times.partition_point(|&x| x <= t).saturating_sub(1);
        if j + 1 < self.frames {
            let span = times[j + 1] - times[j];
            (j, ((t - times[j]) / span).clamp(0.0, 1.0))
        } else {
            (j, 0.0)
        }
    }
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// A level's power, 10^(a/10).
fn power_of(a: f32) -> f32 {
    10f32.powf(a / 10.0)
}

/// [`power_of`] from the table when `a` sits on the decoder's ½ dB grid (always, for
/// decoded lanes: −120 + n/2 is exact in f32), so the result is the same bits.
fn level_power(table: &[f32; LEVELS], a: f32) -> f32 {
    let n = (a - FLOOR_DB) * 2.0;
    if n >= 0.0 && n < LEVELS as f32 && n.fract() == 0.0 {
        table[n as usize]
    } else {
        power_of(a)
    }
}

/// The band holding `hz`, if any.
pub fn band_of(edges: &[f32; NB + 1], hz: f32) -> Option<usize> {
    if !(hz >= edges[0] && hz < edges[NB]) {
        return None;
    }
    Some(edges[1..].partition_point(|&e| e <= hz).min(NB - 1))
}

/// Fills silent bands by linear interpolation between known neighbours (or by the
/// nearest one at the ends).
fn fill_gaps(row: &mut [f32]) {
    let known = |b: usize| row[b] > FLOOR_DB;
    if !(0..row.len()).any(known) {
        return;
    }
    for b in 0..row.len() {
        if row[b] > FLOOR_DB {
            continue;
        }
        let before = (0..b).rev().find(|&i| row[i] > FLOOR_DB);
        let after = (b + 1..row.len()).find(|&i| row[i] > FLOOR_DB);
        row[b] = match (before, after) {
            (Some(i), Some(j)) => row[i] + (row[j] - row[i]) * (b - i) as f32 / (j - i) as f32,
            (Some(i), None) => row[i],
            (None, Some(j)) => row[j],
            (None, None) => FLOOR_DB,
        };
    }
}

fn quarter_cents(code: u16) -> f64 {
    MIDI0_HZ * 2f64.powf(code as f64 / 4800.0)
}

fn b_code(code: u16) -> f32 {
    if code == 0 {
        0.0
    } else {
        (1e-7 * 10f64.powf(code as f64 / 10000.0)).min(0.05) as f32
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8, Refused> {
        let v = *self.bytes.get(self.at).ok_or(Refused::Truncated)?;
        self.at += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16, Refused> {
        Ok(self.u8()? as u16 | (self.u8()? as u16) << 8)
    }
    fn i16(&mut self) -> Result<i16, Refused> {
        Ok(self.u16()? as i16)
    }
}

/// Standard base64 (RFC 4648) into `out`; whitespace is skipped, decoding stops at
/// `=`. Returns the byte count.
pub fn base64(text: &[u8], out: &mut [u8]) -> Result<usize, Refused> {
    let mut written = 0;
    let mut buffer = 0_u32;
    let mut bits = 0;
    for &c in text {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err(Refused::NotBase64),
        };
        buffer = (buffer << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            *out.get_mut(written).ok_or(Refused::TooBig)? = (buffer >> bits) as u8;
            written += 1;
        }
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_known_text() {
        let mut out = [0_u8; 16];
        let n = base64(b"Q1RIAQ==", &mut out).unwrap();
        assert_eq!(&out[..n], &[b'C', b'T', b'H', 1]);
        assert_eq!(base64(b"Q1R*", &mut out), Err(Refused::NotBase64));
    }

    #[test]
    fn band_edges_span_40_hz_to_20_khz() {
        let e = band_edges();
        assert!((e[0] - 40.0).abs() < 1e-3 && (e[NB] - 20000.0).abs() < 0.5);
        assert!(e.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(band_of(&e, 39.0), None);
        assert_eq!(band_of(&e, 41.0), Some(0));
        assert_eq!(band_of(&e, 19999.0), Some(NB - 1));
    }

    #[test]
    fn refuses_garbage_without_panicking() {
        let mut model = Model::new();
        let mut state = 0x1234_5678_u32;
        let mut bytes = [0_u8; 600];
        for round in 0..2000 {
            for b in bytes.iter_mut() {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *b = state as u8;
            }
            // Half the rounds look like a model header, so decoding goes deeper.
            if round % 2 == 0 {
                bytes[..4].copy_from_slice(b"CTH\x01");
                bytes[7] = NB as u8;
                bytes[5] %= 3;
                bytes[6] %= 8;
                bytes[9] = 0;
            }
            let len = (state as usize) % bytes.len();
            let _ = model.decode(&bytes[..len]);
            assert!(
                model
                    .f0
                    .iter()
                    .chain(model.lane_freq.iter())
                    .all(|v| v.is_finite())
            );
            for v in model.amps.iter() {
                assert!(v.is_finite());
            }
        }
    }

    #[test]
    fn the_level_table_gives_the_same_bits_as_powf() {
        let model = Model::new();
        for gain in 0..=254_u8 {
            for q in 0..=254_u8 {
                // As `decode` computes a level.
                let a = (FLOOR_DB + gain as f32 / 2.0) - q as f32 / 2.0;
                assert_eq!(
                    level_power(&model.level_power, a).to_bits(),
                    power_of(a).to_bits(),
                    "gain {gain}, q {q}"
                );
            }
        }
        assert_eq!(level_power(&model.level_power, -3.25), power_of(-3.25));
    }

    #[test]
    fn the_default_model_is_a_decaying_note() {
        let model = Model::new();
        assert_eq!(model.tier, Tier::Harmonic);
        assert!(model.amps[0] < model.amps[40], "the pluck rises over 4 ms");
        assert!(model.amps[3 * 40] < model.amps[40] - 10.0, "and decays");
    }
}
