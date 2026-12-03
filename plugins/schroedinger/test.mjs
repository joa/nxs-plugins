// Schrödinger, end to end: the packed .fmx in the harness (contract rules checked on
// every block). Placement is proven on real music by tools/schroedinger/parity.py
// (docs/schroedinger.md §4, §8); the sound of the bursts natively in tests/proof.rs.
// Here, what only the packed plugin with a host transport can show: where a burst
// lands, that a render and a live play from bar 17 agree (proof 4), reset parity,
// loops, Bypass, block sizes, extremes, presets, memory, CPU and init time.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"
import { cpuLimit, loadPlugin, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/schroedinger.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const RATE = 48000
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const idOf = (name) => {
  const p = manifest.params.find((p) => p.name === name)
  assert.ok(p, `no param ${name}`)
  return p.id
}

/**
 * CPU budget, set before measuring (docs/schroedinger.md §8, 6c): 3 % of real time at
 * block size 4096 and 6 % at block size 1, at 48 kHz, for the wasm in Node's V8,
 * with bursts running on every path. Init: 200 ms. Memory at 192 kHz: 24 MiB.
 */
const BUDGET = { 4096: 3, 1: 6 }
const INIT_BUDGET_MS = 200
const MEMORY_BUDGET_MIB = 24

/** 240 BPM: a quarter is 12000 samples, a bar 48000 (one second). */
const TEMPO = 240
const SPQ = (RATE * 60) / TEMPO
const BAR = 4 * SPQ

/**
 * A song made of bars of noise hits: `levels[b]` is bar b's level. Four hits a bar
 * on the beat lines, decaying in 60 ms, over a soft noise bed. Deterministic.
 */
function song(levels) {
  const out = new Float32Array(levels.length * BAR)
  let s = 7
  for (let i = 0; i < out.length; i++) {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0
    const white = s / 2 ** 32 - 0.5
    const g = levels[Math.floor(i / BAR)]
    out[i] = white * g * (0.3 + 1.4 * Math.exp(-(i % SPQ) / (0.06 * RATE)))
  }
  return out
}
const bars = (pairs) => pairs.flatMap(([n, level]) => new Array(n).fill(level))
/** Calm, a drop at bar 17, calm, a drop at bar 41 (Memory 4: warm-up is 8 bars). */
const SONG = song(bars([[16, 0.05], [8, 0.4], [16, 0.05], [8, 0.4], [4, 0.05]]))
const FAST = { [idOf("Memory")]: 0 }

const firstDifference = (a, b, from = 0) => {
  for (let i = from; i < a.length; i++) if (a[i] !== b[i]) return i
  return -1
}

test("exposed buffers stay within the contract's limits", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const counts = [...plugin.exposed.values()].map((b) => b.floatCount)
  assert.ok(plugin.exposed.size <= 16)
  assert.ok(counts.reduce((a, b) => a + b, 0) <= 2048)
  assert.equal(plugin.buffer("cat").length, 6)
})

test("a drop after calm lands a burst on the next downbeat, and nothing changes before it", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  plugin.play(0)
  const x = SONG.subarray(0, 20 * BAR)
  const [l] = plugin.render(x.length, x)
  // The drop's first beat is beat 64; it ends at beat 65, so the burst lands on beat 68.
  const landing = 68 * SPQ
  const first = firstDifference(l, x)
  assert.ok(first >= landing, `changed at ${first}, before the landing at ${landing}`)
  assert.ok(first !== -1 && first < landing + BAR, `no burst in the bar after the drop (first change ${first})`)
  // Nothing at all in the calm 16 bars the cat slept and charged through.
  assert.equal(firstDifference(l.subarray(0, 16 * BAR), x.subarray(0, 16 * BAR)), -1)
})

test("a render from bar 1 and a live play from bar 17 agree after warm-up (proof 4)", async () => {
  const render = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST, blockSize: 128 })
  render.play(0)
  const [rl, rr] = render.render(SONG.length, SONG)
  const live = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  live.play(16 * 4) // bar 17
  const from = 16 * BAR
  const x = SONG.subarray(from)
  const [ll, lr] = live.render(x.length, x)
  // Memory 4 + the 4-bar nap: from bar 17 + 8 on, bit for bit.
  const settled = 8 * BAR
  assert.equal(firstDifference(ll, rl.subarray(from), settled), -1, "left differs")
  assert.equal(firstDifference(lr, rr.subarray(from), settled), -1, "right differs")
  // And the second drop (bar 41) did burst in both.
  assert.notEqual(firstDifference(rl.subarray(40 * BAR, 42 * BAR), SONG.subarray(40 * BAR, 42 * BAR)), -1)
})

test("reset() leaves the plugin as a fresh instance would be", async () => {
  const head = SONG.subarray(0, 26 * BAR)
  const fresh = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  fresh.play(0)
  const [a] = fresh.render(head.length, head)
  const used = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  used.play(10 * 4)
  used.render(30 * BAR, SONG.subarray(0, 30 * BAR))
  used.stop()
  used.play(0)
  const [b] = used.render(head.length, head)
  assert.equal(firstDifference(a, b), -1)
})

test("a loop shorter than the warm-up never wakes a Restart cat; a Keep cat stays awake", async () => {
  const loop = SONG.subarray(16 * BAR, 20 * BAR) // four loud bars
  for (const [mode, expectQuiet] of [[1, true], [0, false]]) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: { ...FAST, [idOf("On Jump")]: mode } })
    plugin.play(0)
    plugin.render(16 * BAR, SONG.subarray(0, 16 * BAR)) // calm, charged
    plugin.setLoop(64, 80)
    let changed = false
    for (let pass = 0; pass < 6; pass++) {
      const [l] = plugin.render(loop.length, loop)
      if (pass > 0 && firstDifference(l, loop) !== -1) changed = true
    }
    if (expectQuiet) assert.equal(changed, false, "a Restart cat burst inside a 4-bar loop")
    // Keep remembers the bars before the loop: the cat isn't back in warm-up.
    else assert.notEqual(plugin.buffer("cat")[0], 0, "a Keep cat fell asleep in the loop")
  }
})

test("Bypass plays the input itself, sample for sample, even through a drop", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: { ...FAST, [idOf("Bypass")]: 1 } })
  plugin.play(0)
  const x = SONG.subarray(0, 22 * BAR)
  const [l] = plugin.render(x.length, x)
  assert.equal(firstDifference(l, x), -1)
})

test("No dice bursts from the next beat while it is on, and stops on a beat when it is off", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  plugin.play(0)
  // Calm bars: the cat alone would sleep (it is still listening) and never burst.
  const x = SONG.subarray(0, 8 * BAR)
  const half = 2 * BAR + SPQ / 2 // halfway into a beat
  plugin.set(idOf("No Dice"), 1)
  const [a] = plugin.render(half, x.subarray(0, half))
  plugin.set(idOf("No Dice"), 0)
  const [b] = plugin.render(x.length - half, x.subarray(half))
  const y = new Float32Array(x.length)
  y.set(a)
  y.set(b, half)
  // It bursts from the first beat line on (the transport starts on one).
  assert.ok(firstDifference(y, x) < SPQ / 4, `first change at ${firstDifference(y, x)}`)
  assert.notEqual(plugin.buffer("cat")[0], 3, "not bursting once No dice is off")
  // Switched off mid-beat: the burst runs to the next beat line, then (after one 2 ms
  // seam) the output is the input again.
  const back = 3 * SPQ + Math.ceil(0.002 * RATE) + 1
  let last = -1
  for (let i = half; i < x.length; i++) if (y[i] !== x[i]) last = i
  assert.ok(last >= 2 * BAR + SPQ - 1 && last < 2 * BAR + back - SPQ, `last change at ${last}`)
})

test("the block size doesn't change the sound", async () => {
  const run = async (blockSize) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST, blockSize })
    plugin.play(0)
    const x = SONG.subarray(0, 26 * BAR)
    return plugin.render(x.length, x)
  }
  const fixed = await run(128)
  for (const blockSize of [null, 1, 4096]) {
    const other = await run(blockSize)
    for (const c of [0, 1]) assert.equal(firstDifference(fixed[c], other[c]), -1, `block size ${blockSize ?? "random"}`)
  }
})

test("every control at its extremes plays finite audio through drops, sidechain and silence", async () => {
  const x = SONG.subarray(0, 26 * BAR)
  for (const extreme of ["min", "max"]) {
    const values = {}
    for (const p of manifest.params) if (p.name !== "Bypass") values[p.id] = p[extreme]
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values })
    plugin.play(0)
    const [l, r] = plugin.render(x.length, x, x, { left: x })
    assert.ok(l.every(Number.isFinite) && r.every(Number.isFinite), extreme)
    plugin.render(4 * BAR)
  }
})

test("every preset names real params, leaves Bypass alone and plays finite audio", async () => {
  const names = new Set(manifest.params.map((p) => p.name))
  for (const preset of manifest.presets) {
    for (const name of Object.keys(preset.values)) assert.ok(names.has(name), `${preset.name}: ${name}`)
    assert.ok(!("Bypass" in preset.values) && !("Preset" in preset.values) && !("No Dice" in preset.values), preset.name)
    const values = Object.fromEntries(Object.entries(preset.values).map(([n, v]) => [idOf(n), v]))
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values })
    plugin.play(0)
    const x = SONG.subarray(0, 30 * BAR)
    const [l] = plugin.render(x.length, x)
    assert.ok(l.every(Number.isFinite), preset.name)
  }
  assert.equal(manifest.presets.length, manifest.params[idOf("Preset")].choices.length)
})

test("stopped, the input passes and the display rests", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: TEMPO, values: FAST })
  const x = SONG.subarray(0, 20 * BAR)
  const [l] = plugin.render(x.length, x)
  assert.equal(firstDifference(l, x), -1)
  assert.equal(plugin.buffer("cat")[0], 0, "asleep")
})

test(`memory at 192 kHz stays under ${MEMORY_BUDGET_MIB} MiB`, async () => {
  const { dsp } = await bareInstance({}, 192000)
  const mib = dsp.memory.buffer.byteLength / 2 ** 20
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}schroedinger-memory.txt`, `Schroedinger memory: ${mib.toFixed(1)} MiB at 192 kHz (budget ${MEMORY_BUDGET_MIB} MiB)\n`)
  assert.ok(mib <= MEMORY_BUDGET_MIB, `${mib.toFixed(1)} MiB`)
})

/** A bare instance for timing (the harness's checks would dominate the clock), playing. */
async function bareInstance(values, rate = RATE) {
  const fmxJson = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(fmxJson.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (a, b, c) => c }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(fmxJson.wasm, "base64")), { env })
  const dsp = instance.exports
  const spq = (rate * 60) / TEMPO
  let samples = 0
  const write = (frames) => {
    const view = new DataView(dsp.memory.buffer)
    for (const p of params) view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), values[p.id] ?? p.default, true)
    view.setFloat64(66048, TEMPO, true)
    view.setFloat64(66056, samples / spq, true)
    view.setFloat64(66072, spq, true)
    view.setInt32(66104, 1, true)
    view.setInt32(131072, 0, true)
    samples += frames
  }
  write(0)
  const start = performance.now()
  dsp.init(rate)
  const initMs = performance.now() - start
  const page = dsp.memory.grow(1) * 65536
  return { dsp, write, initMs, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

/** Plays `frames` of the looped input from `at.pos` in blocks of `block`; returns % of real time. */
function play({ dsp, write, buffers }, block, frames, input, at, onBlock) {
  const blocks = Math.ceil(frames / block)
  const start = performance.now()
  for (let i = 0; i < blocks; i++) {
    write(block)
    const mem = new Float32Array(dsp.memory.buffer)
    // The input's length is a multiple of every block size used here, so it loops cleanly.
    if (at.pos + block > input.length) at.pos = 0
    const x = input.subarray(at.pos, at.pos + block)
    at.pos += block
    mem.set(x, buffers[0] / 4)
    mem.set(x, buffers[1] / 4)
    dsp.process(...buffers, block)
    onBlock?.(x, new Float32Array(dsp.memory.buffer, buffers[2], block), at.played)
    at.played += block
  }
  return ((performance.now() - start) / 1000 / ((blocks * block) / RATE)) * 100
}

/**
 * Where a case bursts: the spans (in samples since start) where its output differs
 * from its input, gaps under a beat closed, found on a probe instance in steps of PROBE samples. The plugin is
 * deterministic, so a fresh instance bursts in the same spans.
 */
const PROBE = 512
async function burstSpans(values, input, seconds) {
  const plugin = await bareInstance(values)
  const spans = []
  play(plugin, PROBE, seconds * RATE, input, { pos: 0, played: 0 }, (x, y, at) => {
    const differs = y.some((v, j) => v !== x[j])
    const last = spans.at(-1)
    if (!differs) return
    // Open gate steps and a stutter's first slice equal the input, so stretches less
    // than a beat apart belong to one burst.
    if (last && at - last[1] < SPQ) last[1] = at + PROBE
    else spans.push([at, at + PROBE])
  })
  return spans
}

test("CPU and init time stay within budget, with bursts on every path", async () => {
  const KINDS = ["Stutter", "Tape", "Sprint", "Crush", "Flanger", "Chorus", "Gate"]
  const only = (...on) => ({ ...FAST, [idOf("Appetite")]: 2, ...Object.fromEntries(KINDS.map((k) => [idOf(k), on.includes(k) ? 1 : 0])) })
  const cases = [["defaults", {}], ...KINDS.map((k) => [k.toLowerCase(), only(k)]), ["crushed flanger", only("Crush", "Flanger")], ["all, uncertain", { ...only(...KINDS), [idOf("Uncertainty")]: 1 }]]
  // Calm and loud in turns of 8 bars: the cat bursts after the loud turns.
  const input = song(bars([[8, 0.05], [8, 0.4], [8, 0.05], [8, 0.4]]))
  const lines = []
  const failures = []
  let slowestInit = 0
  const worst = { 4096: 0, 1: 0 }
  for (const [name, values] of cases) {
    // Time the bursts themselves: the first two, each on a fresh instance played
    // (untimed) up to the burst's start, then timed across it. Live passthrough costs
    // far less, so a window of mostly calm would hide a slow kind.
    const spans = (await burstSpans(values, input, 64)).slice(0, 2)
    if (spans.length === 0) failures.push(`${name}: no burst to time`)
    const row = []
    for (const block of [4096, 1]) {
      let measured = Infinity
      for (const [from, to] of spans) {
        const plugin = await bareInstance(values)
        slowestInit = Math.max(slowestInit, plugin.initMs)
        const at = { pos: 0, played: 0 }
        play(plugin, PROBE, from, input, at)
        measured = Math.min(measured, play(plugin, block, to - from, input, at))
      }
      worst[block] = Math.max(worst[block], measured)
      row.push(`block ${block}: ${measured.toFixed(2)} %`)
      if (!(measured < cpuLimit(BUDGET[block]))) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
    const burst = spans.map(([from, to]) => ((to - from) / RATE).toFixed(1) + " s").join(" + ")
    lines.push(`  ${name}: ${row.join(", ")} (timed over bursts of ${burst})`)
  }
  for (const block of [4096, 1]) lines.push(`  worst at block ${block}: ${worst[block].toFixed(2)} % (budget ${BUDGET[block]} %, limit here ${cpuLimit(BUDGET[block])} %)`)
  lines.push(`  init: ${slowestInit.toFixed(1)} ms at the slowest (budget ${INIT_BUDGET_MS} ms, limit here ${cpuLimit(INIT_BUDGET_MS)} ms)`)
  if (!(slowestInit < cpuLimit(INIT_BUDGET_MS))) failures.push(`init ${slowestInit.toFixed(0)} ms`)
  const title = "Schroedinger CPU (wasm in Node V8, % of real time at 48 kHz)"
  reportCpu(title, lines)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}schroedinger-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})
