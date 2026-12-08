// The Audiotool checks for Marjaryasana (docs/marjaryasana.md, "In Audiotool").
//
//   node tools/marjaryasana/studio-kit.mjs make <dir>        writes click.wav and drums.wav
//   node tools/marjaryasana/studio-kit.mjs read <export.wav>  reads an export of the test
//
// Both tests put two copies of one sound on two tracks, one panned hard left and one
// hard right, and export the mix: one stereo file then holds both copies, so the
// offset between them is the offset between the channels, and the polarity-flipped
// null is left minus right.
//
//   Test A (does Studio compensate?): click.wav (a noise click on every beat) dry on the left, through Floof
//     (Mix 0 %) on the right. An offset of Floof's latency (2560 samples at 44.1 or
//     48 kHz) means Studio compensates nothing; 0 means it does.
//   Test B (does Marjaryasana match?): drums.wav through Floof (Mix 0 %) on the left,
//     through Marjaryasana (Match: Floof) on the right. Offset 0 and a deep null mean
//     the match holds in Studio.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const RATE = 48000

/** 16-bit PCM WAV, mono. */
function writeWav(path, samples, rate = RATE) {
  const data = Buffer.alloc(samples.length * 2)
  samples.forEach((s, i) => data.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(s * 32767))), i * 2))
  const header = Buffer.alloc(44)
  header.write("RIFF", 0)
  header.writeUInt32LE(36 + data.length, 4)
  header.write("WAVEfmt ", 8)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20) // PCM
  header.writeUInt16LE(1, 22) // mono
  header.writeUInt32LE(rate, 24)
  header.writeUInt32LE(rate * 2, 28)
  header.writeUInt16LE(2, 32)
  header.writeUInt16LE(16, 34)
  header.write("data", 36)
  header.writeUInt32LE(data.length, 40)
  writeFileSync(path, Buffer.concat([header, data]))
}

/** Reads PCM (16, 24, 32 bit) or float (32 bit) WAV: { rate, channels: Float64Array[] }. */
function readWav(path) {
  const b = readFileSync(path)
  if (b.toString("ascii", 0, 4) !== "RIFF" || b.toString("ascii", 8, 12) !== "WAVE") throw new Error("not a WAV file")
  let at = 12
  let format = null
  while (at + 8 <= b.length) {
    const id = b.toString("ascii", at, at + 4)
    const size = b.readUInt32LE(at + 4)
    const body = at + 8
    if (id === "fmt ") {
      let tag = b.readUInt16LE(body)
      if (tag === 0xfffe) tag = b.readUInt16LE(body + 24) // WAVE_FORMAT_EXTENSIBLE: the sub-format
      format = { tag, channels: b.readUInt16LE(body + 2), rate: b.readUInt32LE(body + 4), bits: b.readUInt16LE(body + 14) }
    } else if (id === "data") {
      if (!format) throw new Error("data before fmt")
      const { tag, channels, bits } = format
      const step = bits / 8
      const frames = Math.floor(Math.min(size, b.length - body) / (step * channels))
      const out = Array.from({ length: channels }, () => new Float64Array(frames))
      for (let f = 0; f < frames; f++) {
        for (let c = 0; c < channels; c++) {
          const p = body + (f * channels + c) * step
          out[c][f] =
            tag === 3 ? (bits === 32 ? b.readFloatLE(p) : b.readDoubleLE(p))
            : bits === 16 ? b.readInt16LE(p) / 32768
            : bits === 24 ? b.readIntLE(p, 3) / 8388608
            : b.readInt32LE(p) / 2147483648
        }
      }
      return { rate: format.rate, channels: out }
    }
    at = body + size + (size & 1)
  }
  throw new Error("no data chunk")
}

/**
 * A click on every beat at 120 BPM, 8 bars: a burst of noise that dies away in
 * about 10 ms, peaking near −6 dBFS. Noise is broadband, so it survives any
 * resampling, it is clearly audible and visible, and its cross-correlation has one
 * sharp peak.
 */
function clicks() {
  let s = 3
  const white = () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32) * 2 - 1
  const beat = RATE / 2
  const x = new Float64Array(32 * beat)
  for (let k = 0; k < 32; k++) {
    for (let i = 0; i < RATE / 20; i++) x[k * beat + i] = 0.5 * white() * Math.exp(-i / (0.01 * RATE))
  }
  return x
}

/** A drum loop at 120 BPM, peaking near −6 dBFS: kick, hat, snare, 8 bars. */
function drums() {
  let s = 7
  const white = () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32) * 2 - 1
  const beat = RATE / 2
  const x = new Float64Array(32 * beat)
  for (let i = 0; i < x.length; i++) {
    const inBeat = i % beat
    const t = inBeat / RATE
    const eighth = (i % (beat / 2)) / RATE
    const beatNo = Math.floor(i / beat) % 4
    const kick = beatNo % 2 === 0 ? 0.35 * Math.sin(2 * Math.PI * (50 * t + 60 * (1 - Math.exp(-t / 0.03)) * 0.03)) * Math.exp(-t / 0.15) : 0
    const snare = beatNo % 2 === 1 ? 0.2 * white() * Math.exp(-t / 0.06) + 0.1 * Math.sin(2 * Math.PI * 190 * t) * Math.exp(-t / 0.05) : 0
    const hat = 0.06 * white() * Math.exp(-eighth / 0.012)
    x[i] = kick + snare + hat
  }
  return x
}

/** The lag (samples) of `b` behind `a` within ±max, by direct cross-correlation of the loudest stretch. */
function lag(a, b, max) {
  // 2 s from the middle, so the search stays quick.
  const from = Math.max(max, Math.floor(a.length / 2) - RATE)
  const to = Math.min(a.length - max, from + 2 * RATE)
  let best = 0
  let bestValue = -Infinity
  for (let k = -max; k <= max; k++) {
    let r = 0
    for (let n = from; n < to; n++) r += a[n] * b[n + k]
    if (r > bestValue) [best, bestValue] = [k, r]
  }
  return best
}

const db = (x) => 20 * Math.log10(Math.max(x, 1e-30))

const [command, target] = process.argv.slice(2)
if (command === "make" && target) {
  mkdirSync(target, { recursive: true })
  writeWav(join(target, "click.wav"), clicks())
  writeWav(join(target, "drums.wav"), drums())
  console.log(`wrote click.wav and drums.wav (48 kHz, 16 bit, mono, 8 bars at 120 BPM) to ${target}`)
} else if (command === "read" && target) {
  const { rate, channels } = readWav(target)
  if (channels.length < 2) throw new Error("the export must be stereo (one copy left, one right)")
  const [left, right] = channels
  const d = lag(left, right, Math.ceil(rate * 0.25))
  // Polarity-flipped null: left minus right, after lining them up by the lag found.
  let e = 0
  let p = 0
  let worst = 0
  for (let n = Math.max(0, -d); n < left.length && n + d < right.length; n++) {
    const diff = left[n] - right[n + d]
    e += diff * diff
    p += left[n] * left[n]
    worst = Math.max(worst, Math.abs(diff))
  }
  let e0 = 0
  for (let n = 0; n < Math.min(left.length, right.length); n++) e0 += (left[n] - right[n]) ** 2
  console.log(`export: ${rate} Hz, ${left.length} frames`)
  console.log(`right is ${d} samples (${((1000 * d) / rate).toFixed(3)} ms) behind left`)
  console.log(`left − right as exported: ${db(Math.sqrt(e0 / p)).toFixed(1)} dB relative to left`)
  console.log(`left − right lined up by ${d}: ${db(Math.sqrt(e / p)).toFixed(1)} dB relative to left, largest difference ${worst.toExponential(2)}`)
} else {
  console.log("usage: studio-kit.mjs make <dir> | read <export.wav>")
  process.exit(1)
}
