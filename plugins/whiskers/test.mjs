// End-to-end tests of the packed dist/whiskers.fmx, run with `make test` (node --test).
// The sound budgets are measured natively in tests/budgets.rs; here we check the real
// wasm: the CPU budget, init time, the host's runtime rules (finite output under every
// control at its extremes), the block-size grid, presets and the display buffers.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/whiskers.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const RATE = 48000
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const idOf = (name) => {
  const p = manifest.params.find((p) => p.name === name)
  assert.ok(p, `no param ${name}`)
  return p.id
}
const choice = (name, label) => manifest.params.find((p) => p.name === name).choices.indexOf(label)

/**
 * CPU budget, set before measuring, as a share of real time at 48 kHz for the wasm in
 * Node's V8, for the worst case: eight Metal whiskers (ten modes each) all plucked at
 * once on every hit (Pattern Chord, Routing All) of a dense loop, Sustain 100 %, Decay
 * 8 s, so all 16 slots (160 modes) ring: eight plucked, eight choking. The test
 * checks that they do (status[5], slots ringing). An effect sits on many tracks: 5 % at block size 4096 and
 * 9 % at block size 1 (Cat-a-pult has 7 / 12 %).
 */
const BUDGET = { 4096: 5, 1: 9 }
/** `init` allocates the bank and builds nothing else; the host may end one over 1 s. */
const INIT_BUDGET_MS = 100

/** Deterministic noise in −gain..gain. */
function noise(n, seed = 1, gain = 0.5) {
  let s = seed
  return Float32Array.from({ length: n }, () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 2 ** 32 - 0.5) * 2 * gain)
}

/** A dense hat loop: a noise burst every `every` samples, decaying in 8 ms. */
function hats(n, every = 3000, seed = 3) {
  const white = noise(n, seed, 1)
  return Float32Array.from(white, (w, i) => w * 0.5 * Math.exp(-(i % every) / (0.008 * RATE)))
}

/** A sine sweep from 20 Hz to 20 kHz over `n` samples, at full scale. */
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
  assert.ok(plugin.exposed.size <= 16, `${plugin.exposed.size} buffers`)
  assert.ok(counts.reduce((a, b) => a + b, 0) <= 2048, `${counts} floats`)
  assert.equal(plugin.buffer("whiskers").length, 8 * 11)
  assert.equal(plugin.buffer("status").length, 6)
})

test("every control at its extremes plays finite audio, for every kind of input", async () => {
  // Each param alone at its min and at its max (the rest default), then everything at
  // its min and everything at its max, then random combinations; each with clicks,
  // dense hats, a full-scale sweep, hot noise, silence and held notes. The harness
  // throws on any non-finite sample and on any runtime rule broken.
  const inputs = {
    clicks: Float32Array.from({ length: RATE / 2 }, (_, i) => (i % 4800 === 10 ? 1 : 0)),
    hats: hats(RATE / 2),
    sweep: sweep(RATE / 2),
    noise: noise(RATE / 2, 5, 1),
    silence: new Float32Array(RATE / 4),
  }
  const settings = []
  for (const p of manifest.params) {
    settings.push({ [p.id]: p.min }, { [p.id]: p.max })
  }
  settings.push(Object.fromEntries(manifest.params.map((p) => [p.id, p.min])))
  settings.push(Object.fromEntries(manifest.params.map((p) => [p.id, p.max])))
  let seed = 7
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff
  for (let k = 0; k < 12; k++) {
    settings.push(Object.fromEntries(manifest.params.map((p) => [p.id, p.min + Math.round(random() * (p.max - p.min) / p.step) * p.step])))
  }
  let worst = 0
  for (const values of settings) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
    plugin.play(0)
    for (const key of [36, 48, 55, 60, 64, 67, 71, 74, 79, 84, 96]) plugin.noteOn(key, 100)
    for (const x of Object.values(inputs)) {
      const [l, r] = plugin.render(x.length, x)
      worst = Math.max(worst, peak(l), peak(r))
    }
    plugin.noteOff(60)
    plugin.stop()
  }
  // Mix 0..1 of a full-scale input plus a soft-limited wet, at Output +12 dB.
  assert.ok(worst < 8, `peak ${worst}`)
})

test("sweeping every continuous control while audio plays stays finite", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.play(0)
  const x = hats(RATE * 3, 1500)
  for (let step = 0; step <= 60; step++) {
    const t = step / 60
    for (const p of manifest.params) {
      if (p.name === "Bypass" || p.name === "Preset") continue
      // Even params rise, odd ones fall: every pair of extremes meets.
      const u = p.id % 2 ? 1 - t : t
      plugin.set(p.id, p.min + u * (p.max - p.min))
    }
    plugin.render(2400, x.subarray(step * 2400, step * 2400 + 2400))
  }
})

test("every preset names real params, leaves Bypass alone and plays finite audio", async () => {
  const names = new Set(manifest.params.map((p) => p.name))
  assert.equal(manifest.params.find((p) => p.name === "Preset").choices.length, manifest.presets.length)
  for (const preset of manifest.presets) {
    assert.ok(!("Bypass" in preset.values), preset.name)
    for (const name of Object.keys(preset.values)) assert.ok(names.has(name), `${preset.name}: ${name}`)
    const values = Object.fromEntries(Object.entries(preset.values).map(([name, v]) => [idOf(name), v]))
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
    const [l] = plugin.render(RATE, hats(RATE))
    assert.ok(peak(l) < 4, `${preset.name}: peak ${peak(l)}`)
  }
})

test("in silence the display settles to exact zeros and stops changing", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [idOf("Decay")]: 8 } })
  plugin.render(RATE, hats(RATE))
  plugin.render(RATE * 90)
  const display = plugin.buffer("whiskers")
  const status = plugin.buffer("status")
  plugin.render(RATE * 2)
  assert.deepEqual(plugin.buffer("whiskers"), display)
  assert.deepEqual(plugin.buffer("status"), status)
  // Keys stay, every mode's amplitude is exactly zero.
  for (let w = 0; w < 8; w++) for (let m = 1; m < 11; m++) assert.equal(display[w * 11 + m], 0)
})

test("Follow plays the held notes and nothing when none are held", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [idOf("Pitch Source")]: choice("Pitch Source", "Follow"), [idOf("Mix")]: 1 } })
  plugin.play(0)
  const [silent] = plugin.render(RATE / 2, hats(RATE / 2))
  assert.equal(peak(silent), 0)
  plugin.noteOn(60, 100)
  plugin.noteOn(64, 100)
  plugin.render(RATE / 2, hats(RATE / 2))
  const shown = plugin.buffer("whiskers")
  assert.deepEqual([shown[0], shown[11], shown[22]], [60, 64, -1])
  // The host releases every note when the transport stops.
  plugin.stop()
  plugin.play(0)
  const [after] = plugin.render(RATE / 2, hats(RATE / 2))
  assert.equal(peak(after), 0)
})

test("Bypass plays the input itself, sample for sample, once faded", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [idOf("Bypass")]: 1 } })
  const x = hats(RATE)
  const [l] = plugin.render(RATE, x)
  for (let i = 0; i < RATE; i++) assert.equal(l[i], x[i])
})

test("the block size doesn't change the sound, even while params move", async () => {
  // The control grid counts samples through block boundaries, so random blocks play
  // bit for bit like blocks of 128. Params move at the same samples in both.
  const script = async (blockSize) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, blockSize })
    const x = hats(RATE / 2, 2000)
    const out = []
    const render = () => out.push(...plugin.render(x.length, x))
    plugin.play(0)
    render()
    for (const [name, value] of [["Root", 3], ["Material", 3], ["Decay", 4], ["Whiskers", 8], ["Pattern", 4], ["Routing", 0], ["Mix", 0.8]]) {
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

/** A bare instance for timing (the harness's checks would dominate the clock). */
async function bareInstance(values) {
  const fmxJson = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(fmxJson.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (a, b, c) => c }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(fmxJson.wasm, "base64")), { env })
  const dsp = instance.exports
  const write = () => {
    const view = new DataView(dsp.memory.buffer)
    for (const p of params) view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), values[p.id] ?? p.default, true)
    view.setFloat64(66048, 120, true)
    view.setFloat64(66072, (RATE * 60) / 120, true)
    view.setInt32(66104, 0, true)
  }
  write()
  const start = performance.now()
  dsp.init(RATE)
  const initMs = performance.now() - start
  const page = dsp.memory.grow(1) * 65536
  return { dsp, write, initMs, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

test("with Exciter on Sidechain, kicks on the sidechain pluck the whiskers", async () => {
  // The harness has no sidechain, so this writes the host's sidechain region and
  // flag itself (contract §3: 98304 left, 114688 right, 131072 the flag).
  const run = async (flag) => {
    const plugin = await bareInstance({ [idOf("Exciter")]: choice("Exciter", "Sidechain"), [idOf("Mix")]: 1 })
    const { dsp, write, buffers } = plugin
    let most = 0
    for (let blk = 0; blk < 375; blk++) {
      write()
      const view = new DataView(dsp.memory.buffer)
      view.setInt32(131072, flag, true)
      const mem = new Float32Array(dsp.memory.buffer)
      for (let i = 0; i < 128; i++) {
        const t = ((blk * 128 + i) % 24000) / RATE
        const kick = 0.5 * Math.sin(2 * Math.PI * (50 * t + (60 * (1 - Math.exp(-t * 30))) / 30)) * Math.exp(-t * 9)
        mem[98304 / 4 + i] = kick
        mem[114688 / 4 + i] = kick
        mem[buffers[0] / 4 + i] = 0
        mem[buffers[1] / 4 + i] = 0
      }
      dsp.process(...buffers, 128)
      const out = new Float32Array(dsp.memory.buffer)
      for (let i = 0; i < 128; i++) most = Math.max(most, Math.abs(out[buffers[2] / 4 + i]))
    }
    return most
  }
  const connected = await run(1)
  const unplugged = await run(0)
  assert.ok(connected > 0.1, `connected: wet peak ${connected}`)
  // Unplugged it falls back to the main input, which is silent here.
  assert.ok(unplugged < 0.01, `unplugged: wet peak ${unplugged}`)
})

/** CPU over `seconds` of a dense loop that runs on through the blocks. */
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

test("the CPU worst case really rings every slot", async () => {
  const plugin = await loadPlugin(fmx, {
    sampleRate: RATE,
    values: {
      [idOf("Material")]: choice("Material", "Metal"),
      [idOf("Whiskers")]: 8,
      [idOf("Pattern")]: choice("Pattern", "Chord"),
      [idOf("Sustain")]: 100,
      [idOf("Decay")]: 8,
      [idOf("Routing")]: choice("Routing", "All"),
    },
  })
  const x = hats(RATE * 2, 1500)
  let most = 0
  for (let k = 0; k < 40; k++) {
    plugin.render(2400, x.subarray(k * 2400, k * 2400 + 2400))
    most = Math.max(most, plugin.buffer("status")[5])
  }
  assert.equal(most, 16)
})

test("CPU and init time stay within budget", async () => {
  const worstCase = {
    [idOf("Material")]: choice("Material", "Metal"),
    [idOf("Whiskers")]: 8,
    [idOf("Pattern")]: choice("Pattern", "Chord"),
    [idOf("Sustain")]: 100,
    [idOf("Decay")]: 8,
    [idOf("Mix")]: 1,
    [idOf("Routing")]: choice("Routing", "All"),
  }
  const cases = [
    ["defaults", {}],
    ["worst case (8 Metal whiskers, Chord, Sustain 100 %, Decay 8 s)", worstCase],
  ]
  const input = hats(RATE * 4, 1500)
  const lines = []
  const failures = []
  let slowestInit = 0
  for (const [name, values] of cases) {
    const plugin = await bareInstance(values)
    slowestInit = Math.max(slowestInit, plugin.initMs)
    lines.push(`  ${name}:`)
    const at = { pos: 0 }
    for (const block of [4096, 1]) {
      cpuPercent(plugin, block, 1.0, input, at) // warm up the JIT and fill the slots
      const measured = Math.min(...[0, 1, 2].map(() => cpuPercent(plugin, block, 1.5, input, at)))
      const limit = cpuLimit(BUDGET[block])
      lines.push(`    block ${block}: ${measured.toFixed(2)} % (budget ${BUDGET[block]} %, limit here ${limit} %)`)
      if (!(measured < limit)) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
  }
  lines.push(`  init: ${slowestInit.toFixed(1)} ms at the slowest (budget ${INIT_BUDGET_MS} ms, limit here ${cpuLimit(INIT_BUDGET_MS)} ms)`)
  if (!(slowestInit < cpuLimit(INIT_BUDGET_MS))) failures.push(`init ${slowestInit.toFixed(0)} ms`)
  const title = "Whiskers CPU (wasm in Node V8, % of real time at 48 kHz)"
  reportCpu(title, lines)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}whiskers-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})
