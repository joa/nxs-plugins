#!/usr/bin/env node
// Reads the probe's records back from a bounce (any format ffmpeg reads):
//
//   node tools/schroedinger/probe/decode.mjs <bounce.wav> [--all]
//
// The probe (Output = Data) sends Manchester-coded records: per bit two halves of
// HALF samples with opposite signs. Only signs are used, so gain, normalising and
// lossy formats don't matter. Records start at fixed multiples of the probe's sample
// counter, so one bit phase fits the whole file.

import { execFileSync } from "node:child_process"
import { fileURLToPath } from "node:url"

export const HALF = 24
const BIT = 2 * HALF
const PREAMBLE_BITS = 16
const SYNC = 0x5c47a3d1
const WORDS = 36

function crc32(words) {
  let crc = 0xffffffff
  for (const w of words) {
    for (const b of [w >>> 24, (w >>> 16) & 255, (w >>> 8) & 255, w & 255]) {
      crc ^= b
      for (let k = 0; k < 8; k++) crc = crc & 1 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1
    }
  }
  return ~crc >>> 0
}

const f64 = (hi, lo) => {
  const v = new DataView(new ArrayBuffer(8))
  v.setUint32(0, hi)
  v.setUint32(4, lo)
  return v.getFloat64(0)
}
const u64 = (hi, lo) => hi * 2 ** 32 + lo
const f32 = (w) => {
  const v = new DataView(new ArrayBuffer(4))
  v.setUint32(0, w)
  return v.getFloat32(0)
}

/** Decodes every intact record in a mono signal. */
export function decode(x) {
  const prefix = new Float64Array(x.length + 1)
  for (let i = 0; i < x.length; i++) prefix[i + 1] = prefix[i] + x[i]
  const half = (s) => prefix[s + HALF] - prefix[s]
  // The bit phase: where the two halves of each bit differ most.
  let best = { score: -1, phase: 0 }
  for (let phase = 0; phase < BIT; phase++) {
    let score = 0
    for (let s = phase; s + BIT <= x.length; s += BIT) score += Math.abs(half(s) - half(s + HALF))
    if (score > best.score) best = { score, phase }
  }
  const bits = []
  for (let s = best.phase; s + BIT <= x.length; s += BIT) bits.push(half(s) - half(s + HALF) > 0 ? 1 : 0)
  const word = (at, invert) => {
    let w = 0
    for (let k = 0; k < 32; k++) w = (w << 1) | (bits[at + k] ^ invert)
    return w >>> 0
  }
  const records = []
  for (let at = 0; at + 32 * (WORDS + 2) <= bits.length; at++) {
    for (const invert of [0, 1]) {
      if (word(at, invert) !== SYNC) continue
      const w = []
      for (let k = 0; k < WORDS + 1; k++) w.push(word(at + 32 * (k + 1), invert))
      if (crc32(w.slice(0, WORDS)) !== w[WORDS]) continue
      records.push({
        wavSample: best.phase + (at - PREAMBLE_BITS) * BIT,
        inverted: !!invert,
        samples: u64(w[0], w[1]),
        position: f64(w[2], w[3]),
        samplesPerQuarter: f64(w[4], w[5]),
        tempo: f64(w[6], w[7]),
        resetAt: u64(w[8], w[9]),
        firstPosition: f64(w[10], w[11]),
        firstAt: u64(w[12], w[13]),
        jumpFrom: f64(w[14], w[15]),
        jumpTo: f64(w[16], w[17]),
        blocks: u64(w[18], w[19]),
        blocksStopped: u64(w[20], w[21]),
        sampleRate: f32(w[22]),
        playing: !!w[23],
        resets: w[24],
        firstPlaying: !!w[25],
        blockMin: w[26],
        blockMax: w[27],
        blockMode: w[28],
        blockDistinct: w[29],
        jumps: w[30],
        sidechainBlocks: w[31],
        pairs: w[32],
        offset: w[33] | 0,
        xcorrLag: w[34] | 0,
        xcorrPeak: f32(w[35]),
      })
    }
  }
  return records
}

/** What a bounce says about the host, from its records. */
export function summarise(records) {
  const first = records[0]
  const last = records.at(-1)
  const spq = first.samplesPerQuarter
  return {
    records: records.length,
    sampleRate: first.sampleRate,
    tempo: first.tempo,
    "first block after the last reset: playing": first.firstPlaying,
    "… at song position (quarters)": first.firstPosition,
    "… samples since load": first.firstAt,
    resets: first.resets,
    "song position at the file's first sample (quarters)": first.playing ? first.position - first.wavSample / spq : null,
    "samples between file start and the first block after reset": first.wavSample - (first.samples - first.firstAt),
    "blocks (min / max / most common / distinct)": `${last.blockMin} / ${last.blockMax} / ${last.blockMode} / ${last.blockDistinct}`,
    "blocks while stopped": last.blocksStopped,
    jumps: last.jumps,
    "last jump (quarters)": last.jumps ? `${last.jumpFrom} -> ${last.jumpTo}` : null,
    "sidechain blocks / pairs / offset": `${last.sidechainBlocks} / ${last.pairs} / ${last.offset}`,
    "sidechain cross-correlation lag / peak": `${last.xcorrLag} / ${last.xcorrPeak.toFixed(3)}`,
  }
}

function readMono(path, rate = null) {
  const resample = rate ? ["-ar", String(rate)] : []
  const raw = execFileSync("ffmpeg", ["-v", "quiet", "-i", path, "-ac", "1", ...resample, "-f", "f32le", "-"], {
    maxBuffer: 1 << 30,
  })
  return new Float32Array(raw.buffer, raw.byteOffset, raw.length / 4)
}

/** Rates a bounce may have been converted from: the probe's symbols are counted in
 * its own samples, so a file exported at another rate is resampled back first. */
const RATES = [48000, 44100, 96000, 88200, 32000]

/** Decodes a file: at its own rate, else at each common rate until records pass
 * their CRC. Returns the records and the rate they were found at (null = as is). */
export function decodeFile(path) {
  for (const rate of [null, ...RATES]) {
    const records = decode(readMono(path, rate))
    if (records.length > 0) return { records, rate }
  }
  return { records: [], rate: null }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { records, rate } = decodeFile(process.argv[2])
  if (records.length === 0) {
    console.log("No records found, at the file's rate or resampled to " + RATES.join(", ") + " Hz.")
    console.log("Was Output set to Data, the probe's track soloed, and nothing else on the master?")
    process.exit(1)
  }
  if (rate) console.log(`(found after resampling the file to ${rate} Hz: the export rate differs from the engine's)`)
  console.log(JSON.stringify(summarise(records), null, 2))
  if (process.argv.includes("--all")) console.log(JSON.stringify(records, null, 1))
}
