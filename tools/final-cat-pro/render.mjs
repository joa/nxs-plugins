// Renders a stereo WAV through any .fmx effect, as the host would, and writes a WAV.
//
//   node tools/final-cat-pro/render.mjs plugin.fmx in.wav out.wav '{"2":0}' [block]
//
// Params are plain values by id; the rest use their defaults. Blocks vary from 1 to
// 4096 samples (a fixed seed, so renders repeat) unless a fixed block size is given.
// Exposed buffers are written next to the output as <out>.buffers.json, sampled
// every 100 ms, so meters can be compared with offline measurements.
//
// This is a measurement tool for Final Cat Pro and its predecessor; the runtime
// rules are checked by scripts/harness.mjs and the test host.

import { readFileSync, writeFileSync } from "node:fs"
import { gunzipSync } from "node:zlib"

const [fmxPath, inPath, outPath, valuesJson = "{}", fixedBlock] = process.argv.slice(2)
const values = JSON.parse(valuesJson)

function readWav(path) {
  const b = readFileSync(path)
  const view = new DataView(b.buffer, b.byteOffset, b.byteLength)
  let pos = 12
  let fmt
  while (pos + 8 <= b.length) {
    const id = b.toString("latin1", pos, pos + 4)
    const len = view.getUint32(pos + 4, true)
    const body = pos + 8
    if (id === "fmt ") {
      fmt = { format: view.getUint16(body, true), channels: view.getUint16(body + 2, true), rate: view.getUint32(body + 4, true), bits: view.getUint16(body + 14, true) }
      if (fmt.format === 0xfffe) fmt.format = view.getUint16(body + 24, true)
    } else if (id === "data") {
      const frames = Math.floor(len / (fmt.channels * fmt.bits / 8))
      const ch = [new Float32Array(frames), new Float32Array(frames)]
      for (let i = 0; i < frames; i++) {
        for (let c = 0; c < 2; c++) {
          const src = Math.min(c, fmt.channels - 1)
          const at = body + (i * fmt.channels + src) * (fmt.bits / 8)
          ch[c][i] = fmt.format === 3 ? view.getFloat32(at, true) : view.getInt16(at, true) / 32768
        }
      }
      return { rate: fmt.rate, left: ch[0], right: ch[1] }
    }
    pos = body + len + (len & 1)
  }
  throw new Error("no data chunk")
}

function writeWav(path, rate, left, right) {
  const n = left.length
  const b = Buffer.alloc(44 + n * 8)
  b.write("RIFF", 0, "latin1"); b.writeUInt32LE(36 + n * 8, 4); b.write("WAVE", 8, "latin1")
  b.write("fmt ", 12, "latin1"); b.writeUInt32LE(16, 16); b.writeUInt16LE(3, 20); b.writeUInt16LE(2, 22)
  b.writeUInt32LE(rate, 24); b.writeUInt32LE(rate * 8, 28); b.writeUInt16LE(8, 32); b.writeUInt16LE(32, 34)
  b.write("data", 36, "latin1"); b.writeUInt32LE(n * 8, 40)
  for (let i = 0; i < n; i++) { b.writeFloatLE(left[i], 44 + 8 * i); b.writeFloatLE(right[i], 48 + 8 * i) }
  writeFileSync(path, b)
}

const fmx = JSON.parse(readFileSync(fmxPath, "utf8"))
const { params } = typeof fmx.metadata === "string" ? JSON.parse(fmx.metadata) : fmx.metadata
const input = readWav(inPath)
const exposed = new Map()
let dsp
const env = {
  abort: () => { throw new Error("plugin called abort") },
  hostExposeBuffer: (namePtr, nameLen, ptr, count) => {
    exposed.set(Buffer.from(dsp.memory.buffer, namePtr, nameLen).toString("utf8"), { ptr, count })
    return 1
  },
  getStateString: () => -1,
  getStateInt: (k, l, fallback) => fallback,
}
dsp = (await WebAssembly.instantiate(gunzipSync(Buffer.from(fmx.wasm, "base64")), { env })).instance.exports
const snap = (v, p) => (p.stepped || p.choices?.length ? p.min + Math.round((v - p.min) / p.step) * p.step : v)
function writeHost() {
  const view = new DataView(dsp.memory.buffer)
  for (const p of params) {
    const v = Math.min(p.max, Math.max(p.min, snap(values[p.id] ?? p.default, p)))
    view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), v, true)
  }
  view.setFloat64(66048, 120, true)
  view.setFloat64(66072, (input.rate * 60) / 120, true)
  view.setInt32(66104, 0, true)
}
writeHost()
dsp.init(input.rate)
const page = dsp.memory.grow(1) * 65536
const [inL, inR, outL, outR] = [0, 1, 2, 3].map((i) => page + i * 16384)
const n = input.left.length
const left = new Float32Array(n), right = new Float32Array(n)
let seed = 1
const nextBlock = () => (fixedBlock ? Number(fixedBlock) : ((seed = (seed * 1103515245 + 12345) & 0x7fffffff), 1 + (seed % 4096)))
const snapshots = []
let nextSnapshot = 0
for (let pos = 0; pos < n; ) {
  const len = Math.min(nextBlock(), n - pos)
  writeHost()
  const mem = new Float32Array(dsp.memory.buffer)
  mem.set(input.left.subarray(pos, pos + len), inL / 4)
  mem.set(input.right.subarray(pos, pos + len), inR / 4)
  dsp.process(inL, inR, outL, outR, len)
  const out = new Float32Array(dsp.memory.buffer)
  left.set(out.subarray(outL / 4, outL / 4 + len), pos)
  right.set(out.subarray(outR / 4, outR / 4 + len), pos)
  pos += len
  if (pos >= nextSnapshot) {
    const shot = { t: pos / input.rate }
    for (const [name, { ptr, count }] of exposed) shot[name] = Array.from(new Float32Array(dsp.memory.buffer, ptr, count))
    snapshots.push(shot)
    nextSnapshot += Math.round(input.rate / 10)
  }
}
for (let i = 0; i < n; i++) if (!Number.isFinite(left[i]) || !Number.isFinite(right[i])) throw new Error(`non-finite output at ${i}`)
writeWav(outPath, input.rate, left, right)
writeFileSync(outPath + ".buffers.json", JSON.stringify(snapshots))
