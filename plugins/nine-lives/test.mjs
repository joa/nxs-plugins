// Nine Lives, end to end: the packed .fmx in the harness (contract rules checked on
// every block). The sound itself is proven natively in tests/proof.rs; here, what
// only the packed plugin can show: timing at the host's tempo, extremes, presets,
// Bypass, block sizes, memory at 192 kHz, CPU and init time.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"
import { cpuLimit, loadPlugin, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/nine-lives.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const RATE = 48000
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const idOf = (name) => {
  const p = manifest.params.find((p) => p.name === name)
  assert.ok(p, `no param ${name}`)
  return p.id
}
const LIVES = manifest.params.find((p) => p.name === "Echo 1").choices
const path = (life) => Object.fromEntries([...Array(9).keys()].map((n) => [idOf(`Echo ${n + 1}`), LIVES.indexOf(life)]))

/**
 * CPU budget, set before measuring (docs/nine-lives.md): 7 % of real time at block
 * size 4096 and 12 % at block size 1, at 48 kHz, for the wasm in Node's V8, on the
 * worst path. Every path is measured; the worst sets the verdict.
 */
const BUDGET = { 4096: 7, 1: 12 }
/** `init` allocates the line and nine taps of nine lives each. */
const INIT_BUDGET_MS = 400
/** Linear memory at 192 kHz after init (the line rounds up to a power of two). */
const MEMORY_BUDGET_MIB = 48

function noise(n, seed = 1, gain = 0.5) {
  let s = seed
  return Float32Array.from({ length: n }, () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32 - 0.5) * 2 * gain)
}

/** A loop of noise hits every `every` samples, decaying in 30 ms. */
function hits(n, every = 6000, seed = 3) {
  const white = noise(n, seed, 1)
  return Float32Array.from(white, (w, i) => w * 0.5 * Math.exp(-(i % every) / (0.03 * RATE)))
}

function sweep(n) {
  let phase = 0
  return Float32Array.from({ length: n }, (_, i) => {
    phase += (2 * Math.PI * 20 * Math.pow(1000, i / n)) / RATE
    return Math.sin(phase)
  })
}

test("exposed buffers stay within the contract's limits", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const counts = [...plugin.exposed.values()].map((b) => b.floatCount)
  assert.ok(plugin.exposed.size <= 16)
  assert.ok(counts.reduce((a, b) => a + b, 0) <= 2048)
  assert.equal(plugin.buffer("echoes").length, 9)
})

test("echoes land on the beat at the song's tempo, one per tap, falling by Feedback", async () => {
  // All Clean, Mix 100 % (no dry), 1/8 at 120 BPM = 250 ms = 12000 samples.
  const values = { ...path("Clean"), [idOf("Mix")]: 1, [idOf("Time (sync)")]: manifest.params[idOf("Time (sync)")].choices.indexOf("1/8"), [idOf("Feedback")]: 0.8 }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values, tempo: 120 })
  const x = new Float32Array(RATE * 3)
  x[0] = 1
  const [l] = plugin.render(x.length, x)
  for (let n = 1; n <= 9; n++) {
    const at = n * 12000
    assert.ok(Math.abs(l[at] - 0.8 ** n) < 1e-5, `echo ${n}: ${l[at]} at ${at}, expected ${0.8 ** n}`)
    // Nothing else nearby (±1 sample timing).
    assert.ok(Math.abs(l[at - 1]) < 1e-6 && Math.abs(l[at + 1]) < 1e-6, `echo ${n} smeared`)
  }
  assert.ok(Math.abs(l[10 * 12000]) < 1e-6, "a tenth echo")
})

test("lives with latency still land on the beat (Saturate's peak, Ghost's onset)", async () => {
  // Rebirth 100 %, Mix 100 %: only the life is heard. Echo 1 at 12000 samples.
  for (const life of ["Saturate", "Ghost"]) {
    const values = { ...path(life), [idOf("Rebirth")]: 1, [idOf("Mix")]: 1, [idOf("Time (sync)")]: manifest.params[idOf("Time (sync)")].choices.indexOf("1/8") }
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values, tempo: 120 })
    const x = new Float32Array(RATE)
    x[0] = 0.25
    const [l] = plugin.render(x.length, x)
    const window = l.subarray(11000, 20000)
    const peak = window.reduce((m, v) => Math.max(m, Math.abs(v)), 0)
    // Saturate: where the impulse peaks. Ghost: where its first reflection starts.
    const at = 11000 + (life === "Saturate" ? window.findIndex((v) => Math.abs(v) === peak) : window.findIndex((v) => Math.abs(v) > 1e-3 * peak))
    assert.ok(Math.abs(at - 12000) <= 1, `${life}: echo 1 at ${at}, expected 12000 ± 1`)
  }
})

test("every control at its extremes plays finite audio, on every life", async () => {
  const inputs = [hits(RATE), sweep(RATE), new Float32Array(RATE).fill(1)]
  for (const life of LIVES) {
    for (const extreme of ["min", "max"]) {
      const values = { ...path(life) }
      for (const p of manifest.params) {
        if (p.name.startsWith("Echo ") || p.name === "Bypass") continue
        values[p.id] = p[extreme]
      }
      const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
      plugin.play(0)
      for (const x of inputs) {
        const [l, r] = plugin.render(x.length, x)
        for (let i = 0; i < l.length; i++) assert.ok(Number.isFinite(l[i]) && Number.isFinite(r[i]), `${life} ${extreme}`)
      }
    }
  }
})

test("every journey names real params, leaves Bypass alone and plays finite audio", async () => {
  const names = new Set(manifest.params.map((p) => p.name))
  for (const preset of manifest.presets) {
    for (const name of Object.keys(preset.values)) assert.ok(names.has(name), `${preset.name}: ${name}`)
    assert.ok(!("Bypass" in preset.values) && !("Preset" in preset.values), preset.name)
    const values = Object.fromEntries(Object.entries(preset.values).map(([n, v]) => [idOf(n), v]))
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
    plugin.play(0)
    const x = hits(RATE * 2)
    const [l] = plugin.render(x.length, x)
    assert.ok(l.every(Number.isFinite), preset.name)
  }
  assert.equal(manifest.presets.length, manifest.params[idOf("Preset")].choices.length)
})

test("in silence the display settles to exact zeros", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.play(0)
  plugin.render(RATE, hits(RATE))
  // Nine echoes of 375 ms and the ghost's 1.5 s tail, then the match's last trims.
  plugin.render(RATE * 12, new Float32Array(RATE * 12))
  assert.deepEqual([...plugin.buffer("echoes")], new Array(9).fill(0))
})

test("Bypass plays the input itself, sample for sample, once faded", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [idOf("Bypass")]: 1 } })
  const x = hits(RATE)
  const [l] = plugin.render(RATE, x)
  for (let i = 0; i < RATE; i++) assert.equal(l[i], x[i])
})

test("the block size doesn't change the sound, even while params move", async () => {
  const script = async (blockSize) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, blockSize })
    const x = hits(RATE / 2, 3000)
    const out = []
    const render = () => out.push(...plugin.render(x.length, x))
    plugin.play(0)
    render()
    for (const [name, value] of [["Echo 1", 3], ["Echo 4", 8], ["Feedback", 0.9], ["Rebirth", 1], ["Restart", 1], ["Vowel", 2], ["Whisker Note", 5], ["Time (sync)", 3]]) {
      plugin.set(idOf(name), value)
    }
    render()
    for (const p of manifest.params) plugin.set(p.id, p.default)
    render()
    return out
  }
  const fixed = await script(128)
  for (const blockSize of [null, 1, 100]) {
    const other = await script(blockSize)
    let worst = 0
    fixed.forEach((channel, c) => channel.forEach((v, i) => (worst = Math.max(worst, Math.abs(v - other[c][i])))))
    assert.equal(worst, 0, `block size ${blockSize ?? "random"}: differs by up to ${worst}`)
  }
})

test(`memory at 192 kHz stays under ${MEMORY_BUDGET_MIB} MiB`, async () => {
  const { dsp } = await bareInstance({}, 192000)
  const mib = dsp.memory.buffer.byteLength / 2 ** 20
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}nine-lives-memory.txt`, `Nine Lives memory: ${mib.toFixed(1)} MiB at 192 kHz (budget ${MEMORY_BUDGET_MIB} MiB)\n`)
  assert.ok(mib <= MEMORY_BUDGET_MIB, `${mib.toFixed(1)} MiB`)
})

/** A bare instance for timing (the harness's checks would dominate the clock). */
async function bareInstance(values, rate = RATE) {
  const fmxJson = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(fmxJson.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (a, b, c) => c }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(fmxJson.wasm, "base64")), { env })
  const dsp = instance.exports
  const write = () => {
    const view = new DataView(dsp.memory.buffer)
    for (const p of params) view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), values[p.id] ?? p.default, true)
    view.setFloat64(66048, 120, true)
    view.setFloat64(66072, (rate * 60) / 120, true)
    view.setInt32(66104, 0, true)
  }
  write()
  const start = performance.now()
  dsp.init(rate)
  const initMs = performance.now() - start
  const page = dsp.memory.grow(1) * 65536
  return { dsp, write, initMs, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

function cpuPercent({ dsp, write, buffers }, block, seconds, input, at) {
  const blocks = Math.ceil((seconds * RATE) / block)
  const start = performance.now()
  for (let i = 0; i < blocks; i++) {
    write()
    const mem = new Float32Array(dsp.memory.buffer)
    if (at.pos + block > input.length) at.pos = 0
    const x = input.subarray(at.pos, at.pos + block)
    at.pos += block
    mem.set(x, buffers[0] / 4)
    mem.set(x, buffers[1] / 4)
    dsp.process(...buffers, block)
  }
  return ((performance.now() - start) / 1000 / ((blocks * block) / RATE)) * 100
}

test("CPU and init time stay within budget, on every path", async () => {
  const cases = [["defaults (the Nine Lives journey)", {}], ...LIVES.map((life) => [`all ${life}`, { ...path(life), [idOf("Restart")]: 1 }])]
  const input = hits(RATE * 4, 3000)
  const lines = []
  const failures = []
  let slowestInit = 0
  const worst = { 4096: 0, 1: 0 }
  for (const [name, values] of cases) {
    const plugin = await bareInstance(values)
    slowestInit = Math.max(slowestInit, plugin.initMs)
    const at = { pos: 0 }
    const row = []
    // Warm up until all nine echoes sound (echo 9 is 9 × 0.375 s in at the default
    // 1/8D): with taps still reading silence, a measure flatters every life.
    cpuPercent(plugin, 4096, 4, input, at)
    for (const block of [4096, 1]) {
      cpuPercent(plugin, block, 0.5, input, at)
      const measured = Math.min(...[0, 1].map(() => cpuPercent(plugin, block, 1.0, input, at)))
      worst[block] = Math.max(worst[block], measured)
      row.push(`block ${block}: ${measured.toFixed(2)} %`)
      if (!(measured < cpuLimit(BUDGET[block]))) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
    lines.push(`  ${name}: ${row.join(", ")}`)
  }
  for (const block of [4096, 1]) lines.push(`  worst at block ${block}: ${worst[block].toFixed(2)} % (budget ${BUDGET[block]} %, limit here ${cpuLimit(BUDGET[block])} %)`)
  lines.push(`  init: ${slowestInit.toFixed(1)} ms at the slowest (budget ${INIT_BUDGET_MS} ms, limit here ${cpuLimit(INIT_BUDGET_MS)} ms)`)
  if (!(slowestInit < cpuLimit(INIT_BUDGET_MS))) failures.push(`init ${slowestInit.toFixed(0)} ms`)
  const title = "Nine Lives CPU (wasm in Node V8, % of real time at 48 kHz)"
  reportCpu(title, lines)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}nine-lives-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})
