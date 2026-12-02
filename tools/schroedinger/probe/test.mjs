// The probe, checked in the harness before anyone runs it in Studio: every number it
// reports is one the harness set up. Not part of `make check` (it is a throwaway):
//
//   cargo build --release --target wasm32-unknown-unknown -p schroedinger-probe
//   node tools/schroedinger/probe/pack.mjs
//   node --test tools/schroedinger/probe/test.mjs

import assert from "node:assert/strict"
import { test } from "node:test"
import { loadPlugin } from "../../../scripts/harness.mjs"
import { execFileSync } from "node:child_process"
import { mkdtempSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { decode, decodeFile, summarise } from "./decode.mjs"

const FMX = new URL("../../../target/schroedinger-probe.fmx", import.meta.url)
const RATE = 48000
const S = { BLOCKS_STOPPED: 4, RESETS: 14, FIRST_POSITION: 18, BLOCK_MIN: 22, BLOCK_MAX: 23, JUMPS: 27, SC_FLAG: 32, PAIRS: 36, OFFSET: 37, XCORR_LAG: 40, XCORR_PEAK: 41 }

/** Impulses every half second, the first `delay` samples in. */
function clicks(frames, delay) {
  const x = new Float32Array(frames)
  for (let i = delay; i < frames; i += RATE / 2) x[i] = 0.8
  return x
}

test("measures the sidechain offset", async () => {
  for (const offset of [0, 37, -128]) {
    const p = await loadPlugin(FMX, { sampleRate: RATE })
    const main = clicks(RATE * 2, 1000)
    const side = clicks(RATE * 2, 1000 + offset)
    p.render(RATE * 2, main, main, { left: side })
    const b = p.buffer("probe")
    assert.equal(b[S.SC_FLAG], 1)
    assert.ok(b[S.PAIRS] >= 3, `pairs ${b[S.PAIRS]}`)
    assert.equal(b[S.OFFSET], offset)
  }
})

test("cross-correlation finds the offset on busy material", async () => {
  let seed = 7
  const noise = new Float32Array(RATE * 3).map(() => ((seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff - 0.5) * 0.3)
  for (const offset of [0, 300, -64]) {
    const p = await loadPlugin(FMX, { sampleRate: RATE })
    const side = new Float32Array(noise.length)
    for (let i = 0; i < side.length; i++) side[i] = noise[i - offset] ?? 0
    p.render(noise.length, noise, noise, { left: side })
    const b = p.buffer("probe")
    assert.equal(b[S.XCORR_LAG], offset)
    assert.ok(b[S.XCORR_PEAK] > 0.99, `peak ${b[S.XCORR_PEAK]}`)
  }
})

test("no sidechain: the flag is off and the NaN-poisoned region is never read", async () => {
  const p = await loadPlugin(FMX, { sampleRate: RATE })
  p.render(RATE)
  assert.equal(p.buffer("probe")[S.SC_FLAG], 0)
})

test("counts blocks while stopped, resets, jumps and block sizes", async () => {
  const p = await loadPlugin(FMX, { sampleRate: RATE })
  p.render(RATE / 2) // stopped
  assert.ok(p.buffer("probe")[S.BLOCKS_STOPPED + 1] > 0) // low 24 bits of a split counter
  p.stop() // a reset
  p.play(64)
  p.render(RATE / 2)
  p.seek(8)
  p.render(RATE / 4)
  const b = p.buffer("probe")
  assert.equal(b[S.RESETS], 1)
  assert.equal(b[S.FIRST_POSITION], 64)
  assert.equal(b[S.JUMPS], 1)
  assert.ok(b[S.BLOCK_MIN] >= 1 && b[S.BLOCK_MAX] <= 4096)
})

test("the data records decode from the output, also after gain and inversion", async () => {
  const p = await loadPlugin(FMX, { sampleRate: RATE, tempo: 128 })
  p.render(1000) // a little stopped time after load
  p.stop() // as a render starts: reset()
  p.play(64) // render from bar 17
  const [left] = p.render(RATE * 5)
  const spq = (RATE * 60) / 128
  for (const gain of [1, 0.01, -3]) {
    const records = decode(left.map((x) => x * gain))
    assert.ok(records.length >= 3, `${records.length} records at gain ${gain}`)
    const s = summarise(records)
    assert.equal(s["… at song position (quarters)"], 64)
    assert.equal(s["first block after the last reset: playing"], true)
    assert.equal(s["samples between file start and the first block after reset"], 0)
    assert.ok(Math.abs(s["song position at the file's first sample (quarters)"] - 64) < 1e-9)
    assert.equal(s.tempo, 128)
    assert.equal(records[0].samplesPerQuarter, spq)
  }
})

test("a bounce exported at another sample rate still decodes", async () => {
  const p = await loadPlugin(FMX, { sampleRate: RATE, tempo: 128 })
  p.stop()
  p.play(64)
  const [left] = p.render(RATE * 5)
  const dir = mkdtempSync(join(tmpdir(), "probe-"))
  writeFileSync(join(dir, "x.raw"), Buffer.from(left.buffer))
  const wav = join(dir, "x44.wav")
  execFileSync("ffmpeg", ["-v", "quiet", "-y", "-f", "f32le", "-ar", String(RATE), "-ac", "1", "-i", join(dir, "x.raw"), "-ar", "44100", wav])
  const { records, rate } = decodeFile(wav)
  assert.equal(rate, 48000)
  assert.ok(records.length >= 3)
  assert.equal(summarise(records)["… at song position (quarters)"], 64)
})

test("Clicks: one click on the first sample at or after every quarter, louder on every fourth", async () => {
  const p = await loadPlugin(FMX, { sampleRate: RATE, tempo: 133, values: { 0: 1 } })
  const spq = (RATE * 60) / 133
  p.play(0.3)
  const [left] = p.render(Math.ceil(spq * 9))
  const clicks = []
  left.forEach((x, i) => x !== 0 && clicks.push([i, x]))
  // Quarter k starts at song time k: sample ceil((k − 0.3)·spq) of the render.
  const want = [1, 2, 3, 4, 5, 6, 7, 8, 9].map((k) => Math.ceil((k - 0.3) * spq - 1e-9)).filter((i) => i < left.length)
  assert.deepEqual(clicks.map((c) => c[0]), want)
  assert.deepEqual(clicks.map((c) => c[1]), want.map((_, j) => ((j + 1) % 4 === 0 ? 0.5 : 0.25)))
})
