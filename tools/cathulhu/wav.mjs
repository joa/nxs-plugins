// A minimal WAV reader and writer (PCM 16/24/32-bit and float 32), mono mixdown.
import { readFileSync, writeFileSync } from "node:fs"

export function readWav(path) {
  const b = readFileSync(path)
  if (b.toString("ascii", 0, 4) !== "RIFF" || b.toString("ascii", 8, 12) !== "WAVE") throw new Error(`${path}: not a WAV file`)
  let at = 12
  let format = null
  while (at + 8 <= b.length) {
    const id = b.toString("ascii", at, at + 4)
    const size = b.readUInt32LE(at + 4)
    const body = at + 8
    if (id === "fmt ") {
      format = { code: b.readUInt16LE(body), channels: b.readUInt16LE(body + 2), rate: b.readUInt32LE(body + 4), bits: b.readUInt16LE(body + 14) }
    } else if (id === "data") {
      const { code, channels, rate, bits } = format
      const bytes = bits / 8
      const frames = Math.floor(size / (bytes * channels))
      const out = new Float32Array(frames)
      for (let i = 0; i < frames; i++) {
        let sum = 0
        for (let c = 0; c < channels; c++) {
          const p = body + (i * channels + c) * bytes
          sum += code === 3 ? b.readFloatLE(p) : bits === 16 ? b.readInt16LE(p) / 32768 : bits === 24 ? b.readIntLE(p, 3) / 8388608 : b.readInt32LE(p) / 2147483648
        }
        out[i] = sum / channels
      }
      return { samples: out, rate }
    }
    at = body + size + (size & 1)
  }
  throw new Error(`${path}: no data chunk`)
}

export function writeWav(path, samples, rate) {
  const b = Buffer.alloc(44 + samples.length * 2)
  b.write("RIFF", 0)
  b.writeUInt32LE(36 + samples.length * 2, 4)
  b.write("WAVEfmt ", 8)
  b.writeUInt32LE(16, 16)
  b.writeUInt16LE(1, 20)
  b.writeUInt16LE(1, 22)
  b.writeUInt32LE(rate, 24)
  b.writeUInt32LE(rate * 2, 28)
  b.writeUInt16LE(2, 32)
  b.writeUInt16LE(16, 34)
  b.write("data", 36)
  b.writeUInt32LE(samples.length * 2, 40)
  for (let i = 0; i < samples.length; i++) b.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(samples[i] * 32767))), 44 + 2 * i)
  writeFileSync(path, b)
}
