// Marjaryasana, end to end: the packed .fmx in the harness (contract rules checked on
// every block). Natively (tests/proof.rs): the null for every block size at three rates,
// the cross-correlation peak, clicks. Here, what needs the packed files:
//   - each Match setting nulls against the real plugin, packed, at 44.1, 48 and 96 kHz;
//   - the wasm null for every block size 1..4096;
//   - Bypass: undelayed input, crossfaded, bit-exact at rest;
//   - typed values survive the trip UI → normalized → host (f32) → plain → snapped;
//   - the typed-text reader; the buffer the UI reads; CPU and memory.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { createRequire } from "node:module"
import { gunzipSync } from "node:zlib"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { cpuLimit, loadPlugin, reportCpu } from "../../scripts/harness.mjs"

const dist = (name) => fileURLToPath(new URL(`../../dist/${name}.fmx`, import.meta.url))
const FMX = dist("marjaryasana")
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const ui = createRequire(import.meta.url)("./marjaryasana.js")

const ID = { BYPASS: 0, UNIT: 1, TIME: 2, SAMPLES: 3, MATCH: 4 }
const MATCH = { Floof: 1, "Final Cat Pro": 2, "Cat-a-pult": 3 }

function report(name, lines) {
  for (const l of lines) console.log(l)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}marjaryasana-${name}.txt`, lines.join("\n") + "\n")
}

function noise(n, seed = 1, gain = 0.5) {
  let s = seed
  return Float32Array.from({ length: n }, () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32 - 0.5) * 2 * gain)
}

/**
 * A drum-like loop: decaying noise hits and a pitched thump, two hits a beat, peaking
 * near −6 dBFS. Kept below full scale so no plugin's level stage (Final Cat Pro's
 * limiter at a 0 dBFS ceiling) has work to do: neutral means nothing processes.
 */
function drums(n, rate) {
  const hiss = noise(n, 3, 1)
  return Float32Array.from({ length: n }, (_, i) => {
    const every = Math.round(rate / 4)
    const k = i % every
    const t = k / rate
    return 0.25 * hiss[i] * Math.exp(-t / 0.02) + 0.3 * Math.sin(2 * Math.PI * 60 * t) * Math.exp(-t / 0.08)
  })
}

const db = (x) => 20 * Math.log10(Math.max(x, 1e-30))
const rms = (x, from = 0) => {
  let s = 0
  for (let i = from; i < x.length; i++) s += x[i] * x[i]
  return Math.sqrt(s / Math.max(1, x.length - from))
}

/** Residual of `a` against `b` shifted by `shift` (a[n] vs b[n + shift]), from `from` on, dB below `b`. */
function nullDepth(a, b, shift, from) {
  let e = 0
  let p = 0
  for (let n = Math.max(from, -shift); n < a.length && n + shift < b.length; n++) {
    const d = a[n] - b[n + shift]
    e += d * d
    p += b[n + shift] * b[n + shift]
  }
  return db(Math.sqrt(e / p))
}

function largestDifference(a, b, from = 0) {
  let worst = 0
  for (let i = from; i < a.length; i++) worst = Math.max(worst, Math.abs(a[i] - b[i]))
  return worst
}

async function render(path, rate, values, left, right = left, blockSize = null) {
  const plugin = await loadPlugin(path, { sampleRate: rate, values, blockSize })
  return plugin.render(left.length, left, right)
}

// ---------- The nulls against the real plugins ----------

/**
 * Each plugin in a setting where its output is its input, delayed by its latency, or
 * as near as it gets (see each case), at three rates. The same signal through
 * Marjaryasana's Match setting must null against it.
 */
const NEUTRAL = {
  // Mix 0: the dry path, which Floof delays by its latency.
  Floof: { file: "floof", values: { 9: 0 } },
  // At rest (Match Depth, Glue, Warmth off; width 1; mono bass off; ceiling 0 dBFS):
  // its own test finds it within 1e-6 of the delayed input.
  "Final Cat Pro": { file: "final-cat-pro", values: { 2: 0, 8: 0, 9: 0, 10: 1, 11: 0, 12: 0 } },
  // Bypass: Cat-a-pult's own bypass path, the input delayed by its latency.
  "Cat-a-pult": { file: "cat-a-pult", values: { 17: 1 } },
}

test("every Match setting nulls against the real plugin at 44.1, 48 and 96 kHz", async () => {
  const lines = []
  for (const rate of [44100, 48000, 96000]) {
    const x = drums(rate * 2, rate)
    const y = noise(rate * 2, 9, 0.3) // a different right channel
    for (const [name, { file, values }] of Object.entries(NEUTRAL)) {
      const [pl, pr] = await render(dist(file), rate, values, x, y)
      const [ml, mr] = await render(FMX, rate, { [ID.MATCH]: MATCH[name] }, x, y)
      // Past the plugin's own start-up (Final Cat Pro's loudness match and gain
      // settle in the first half second), the whole rest of the render.
      const from = Math.round(rate / 2)
      const worst = Math.max(largestDifference(pl, ml, from), largestDifference(pr, mr, from))
      lines.push(`match: ${name} at ${rate} Hz: largest difference ${worst.toExponential(2)} (${worst === 0 ? "exact" : `${db(worst).toFixed(1)} dBFS`})`)
      if (name === "Final Cat Pro") assert.ok(worst < 1e-6, `${name} ${rate}: ${worst}`)
      else assert.equal(worst, 0, `${name} ${rate}`)
    }
  }
  report("match", lines)
})

test("in their working settings, each plugin is best aligned at its Match latency", async () => {
  // A sharper question than the nulls above: with the plugin actually processing,
  // the residual against the delayed input is smallest at the Match latency, among
  // all shifts within ±3 samples. Cat-a-pult at Drive 0 sums its bands through the
  // crossover's allpasses, so it never nulls deeply; Floof at Mix 100 % with nothing
  // on resynthesises the input through its STFT.
  const rate = 48000
  const x = drums(rate * 2, rate)
  const cases = {
    Floof: { file: "floof", values: { 2: 0, 5: 0, 6: 0, 7: 0, 9: 1 }, latency: 2560 },
    "Cat-a-pult": {
      file: "cat-a-pult",
      values: { 2: 1, 3: 0, 4: 0, 5: 0, 6: 1, 7: 0, 8: 0, 9: 0, 10: 1, 11: 0, 12: 0, 13: 0, 14: 1 },
      latency: 46,
    },
  }
  const lines = []
  for (const [name, { file, values, latency }] of Object.entries(cases)) {
    const [p] = await render(dist(file), rate, values, x)
    const from = rate / 2
    const depths = []
    for (let k = -3; k <= 3; k++) depths.push([latency + k, nullDepth(p, x, -(latency + k), from)])
    const best = depths.reduce((a, b) => (b[1] < a[1] ? b : a))
    lines.push(`aligned: ${name} processing: residual ${depths.map(([d, v]) => `${d}:${v.toFixed(1)}`).join(" ")} dB; best at ${best[0]} (Match: ${latency})`)
    assert.equal(best[0], latency, name)
  }
  report("aligned", lines)
})

// ---------- Marjaryasana itself, packed ----------

test("the wasm nulls for every block size from 1 to 4096", async () => {
  const rate = 48000
  const plugin = await loadPlugin(FMX, { sampleRate: rate, values: { [ID.TIME]: 54 } })
  const d = 2592
  const sizes = Array.from({ length: 4096 }, (_, i) => i + 1)
  const total = sizes.reduce((a, b) => a + b, 0)
  const x = noise(total, 5, 0.8)
  const out = new Float32Array(total)
  let at = 0
  for (const n of sizes) {
    plugin.setBlockSize(n)
    const [l] = plugin.render(n, x.subarray(at, at + n))
    out.set(l, at)
    at += n
  }
  for (let i = 0; i < total; i++) {
    const expected = i >= d ? x[i - d] : 0
    if (out[i] - expected !== 0) assert.fail(`sample ${i}: ${out[i]} vs ${expected}`)
  }
})

test("Bypass plays the input undelayed, crossfades over 20 ms, and is exact at rest", async () => {
  const rate = 48000
  const plugin = await loadPlugin(FMX, { sampleRate: rate, values: { [ID.UNIT]: 1, [ID.SAMPLES]: 1000 } })
  plugin.setBlockSize(480)
  const x = noise(rate, 7)
  const [a] = plugin.render(rate / 2, x.subarray(0, rate / 2))
  plugin.set(ID.BYPASS, 1)
  const [b] = plugin.render(rate / 2, x.subarray(rate / 2))
  for (let i = 1000; i < a.length; i++) assert.equal(a[i], x[i - 1000])
  // 20 ms in (960 samples) the fade is over: the output is the input itself.
  for (let i = 960; i < b.length; i++) assert.equal(b[i], x[rate / 2 + i], `${i}`)
  // During it, between the two.
  for (let i = 0; i < 960; i++) {
    const [p, q] = [x[rate / 2 + i - 1000], x[rate / 2 + i]]
    assert.ok(b[i] >= Math.min(p, q) - 1e-7 && b[i] <= Math.max(p, q) + 1e-7, `${i}`)
  }
})

test("the UI's buffer: rate, delay and each Match's latency", async () => {
  for (const [rate, floof, fcp] of [
    [44100, 2560, 145],
    [48000, 2560, 151],
    [96000, 5120, 223],
    [192000, 10240, 367],
  ]) {
    const plugin = await loadPlugin(FMX, { sampleRate: rate, values: { [ID.TIME]: 54 } })
    plugin.render(256)
    assert.deepEqual([...plugin.buffer("delay")], [rate, Math.round((54 * rate) / 1000), floof, fcp, 46])
  }
})

// ---------- What the UI sends ----------

test("typed values survive UI → normalized → host (f32) → plain → snapped", () => {
  // The host stores normalized values (the test host as f32), turns them into plain
  // values and snaps stepped params. Every sample count, and times on a 7-µs grid
  // over the whole range, must come back as typed.
  const spec = (id) => manifest.params.find((p) => p.id === id)
  const through = (p, plain) => {
    const n = Math.fround((plain - p.min) / (p.max - p.min))
    const v = p.min + n * (p.max - p.min)
    return Math.min(p.max, Math.max(p.min, p.min + Math.round((v - p.min) / p.step) * p.step))
  }
  const samples = spec(ID.SAMPLES)
  for (let k = 0; k <= samples.max; k++) {
    if (through(samples, k) !== k) assert.fail(`${k} samples came back as ${through(samples, k)}`)
  }
  const time = spec(ID.TIME)
  for (let us = 0; us <= 2_000_000; us += 7) {
    const ms = us / 1000
    const back = through(time, ms)
    if (Math.abs(back - ms) > 1e-6) assert.fail(`${ms} ms came back as ${back}`)
  }
})

test("the field reads what people type", () => {
  const p = ui.parseDelay
  assert.deepEqual(p("54ms", "samples"), { unit: "time", ms: 54 })
  assert.deepEqual(p(" 54 ms ", "time"), { unit: "time", ms: 54 })
  assert.deepEqual(p("2s", "samples"), { unit: "time", ms: 2000 })
  assert.deepEqual(p("1,5 s", "time"), { unit: "time", ms: 1500 })
  assert.deepEqual(p("2400", "samples"), { unit: "samples", samples: 2400 })
  assert.ok(p("2400", "time").error, "a bare 2400 in Time is 2400 ms, over the maximum")
  assert.deepEqual(p("2400smp", "time"), { unit: "samples", samples: 2400 })
  assert.deepEqual(p("2400 samples", "time"), { unit: "samples", samples: 2400 })
  assert.deepEqual(p("53.3333", "time"), { unit: "time", ms: 53.333 })
  assert.deepEqual(p(".5ms", "samples"), { unit: "time", ms: 0.5 })
  for (const bad of ["", "abc", "-5", "5 parsecs", "2400.5 smp", "384001 smp", "2001 ms", "3 s"]) {
    assert.ok(p(bad, "time").error, `"${bad}" should be refused`)
  }
  assert.equal(ui.formatMs(53.33333), "53.333 ms")
  assert.equal(ui.formatMs(54), "54 ms")
  assert.equal(ui.rulerSpan(2592), 5000)
  assert.equal(ui.rulerSpan(54), 100)
  assert.equal(ui.rulerSpan(0), 1)
})

// ---------- Cost ----------

/**
 * Budgets, set before measuring: ≤ 0.5 % of real time at block 4096 and ≤ 3 % at
 * block 1; init ≤ 50 ms. Timed on the bare wasm (as Floof's test does), so the
 * harness's own per-block checks don't count.
 */
const BUDGET = { 4096: 0.5, 1: 3 }

async function bare(rate, values) {
  const fmx = JSON.parse(readFileSync(FMX, "utf8"))
  const { params } = JSON.parse(fmx.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (a, b, c) => c }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(fmx.wasm, "base64")), { env })
  const dsp = instance.exports
  const view = new DataView(dsp.memory.buffer)
  for (const p of params) view.setFloat32(65536 + 4 * p.id, values[p.id] ?? p.default, true)
  view.setFloat64(66048, 120, true)
  view.setFloat64(66072, (rate * 60) / 120, true)
  const start = performance.now()
  dsp.init(rate)
  const initMs = performance.now() - start
  const page = dsp.memory.grow(1) * 65536
  return { dsp, initMs, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

test("CPU and init time", async () => {
  const rate = 48000
  const { dsp, initMs, buffers } = await bare(rate, { [ID.TIME]: 1000 })
  const x = noise(4096, 11)
  new Float32Array(dsp.memory.buffer).set(x, buffers[0] / 4)
  new Float32Array(dsp.memory.buffer).set(x, buffers[1] / 4)
  const lines = []
  const failures = []
  for (const block of [4096, 1]) {
    const count = Math.ceil((4 * rate) / block)
    for (let i = 0; i < count / 8; i++) dsp.process(...buffers, block) // warm up
    const start = performance.now()
    for (let i = 0; i < count; i++) dsp.process(...buffers, block)
    const share = ((performance.now() - start) / 1000 / ((count * block) / rate)) * 100
    lines.push(`  block ${block}: ${share.toFixed(3)} % of real time (budget ${BUDGET[block]} %, limit here ${cpuLimit(BUDGET[block])} %)`)
    if (!(share <= cpuLimit(BUDGET[block]))) failures.push(`block ${block}: ${share.toFixed(2)} %`)
  }
  lines.push(`  init: ${initMs.toFixed(2)} ms (budget 50 ms)`)
  if (!(initMs <= cpuLimit(50))) failures.push(`init ${initMs} ms`)
  reportCpu("Marjaryasana (48 kHz, 1 s delay)", lines)
  assert.deepEqual(failures, [])
})
