// End-to-end tests of the packed dist/nyan-vocalist.fmx, run with `make test` (node --test).
// They run the real wasm in scripts/harness.mjs, which also enforces the runtime rules:
// finite output, no writes to host memory, no memory growth after init, custom state
// read only inside onStateChanged.

import assert from "node:assert/strict"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

import { cpuLimit, loadPlugin, reportCpu, rms } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/nyan-vocalist.fmx", import.meta.url))
const RATE = 48000
// Param ids (plugin.json).
const PHONEME = 1, TENSENESS = 2, MODE = 10, PHRASE = 14, STEP = 15
const POLY = 2, AUTO = 2, STEP_MODE = 1
// Telemetry buffer "voice" (src/lib.rs, TELEMETRY_LEN).
const T_STEP = 16, T_SOUNDING = 17, T_PHRASE_LEN = 19

/**
 * CPU budget, as a share of real time at 48 kHz, for the wasm in Node's V8.
 *
 * Measured on the development machine (see docs/phase0-report.md): 0.30 % for one held
 * voice, 0.69 % for four, 1.07 % for four voices while every phoneme and the tenseness
 * move. The budget is the baseline the plugin replaces (Nyan Vocalist v32, measured
 * the same way: 0.69 %, 1.71 %, 1.74 %) less a little, which leaves room for slower
 * machines and parallel test runs while still proving the plugin beats it.
 */
const BUDGET = { one: 0.6, four: 1.6, fourMoving: 1.7 }

/** Share of real time `seconds` of audio take to render, in %. */
function cpuPercent(plugin, seconds) {
  plugin.render(RATE) // warm up the JIT
  const start = performance.now()
  plugin.render(seconds * RATE)
  return ((performance.now() - start) / (seconds * 1000)) * 100
}

test("a note sings at a sensible level, mono and finite", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60, 100)
  const [left, right] = plugin.render(RATE)
  assert.deepEqual(left, right)
  const level = rms(left.subarray(RATE / 2))
  // About −18 dBFS RMS at Level 0 dB for one voice (src/lib.rs, OUTPUT_TRIM).
  assert.ok(level > 0.05 && level < 0.3, `rms ${level}`)
})

test("every phoneme sounds, at every test pitch", async () => {
  for (let phoneme = 0; phoneme <= 10; phoneme++) {
    for (const key of [48, 60, 72, 84]) {
      const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHONEME]: phoneme } })
      plugin.noteOn(key, 100)
      const [left] = plugin.render(RATE / 2)
      assert.ok(rms(left.subarray(RATE / 4)) > 0.03, `phoneme ${phoneme} at key ${key}`)
    }
  }
})

test("CPU stays within budget: one voice, four voices, four voices moving", async () => {
  const one = await loadPlugin(fmx, { sampleRate: RATE })
  one.noteOn(60, 100)
  const four = await loadPlugin(fmx, { sampleRate: RATE, values: { [MODE]: POLY } })
  for (const key of [60, 64, 67, 71]) four.noteOn(key, 100)
  const moving = await loadPlugin(fmx, { sampleRate: RATE, values: { [MODE]: POLY } })
  for (const key of [60, 64, 67, 71]) moving.noteOn(key, 100)

  const measured = { one: cpuPercent(one, 5), four: cpuPercent(four, 5) }
  // Moving: a new phoneme every 50 ms and the tenseness sweeping.
  moving.render(RATE)
  let ms = 0
  for (let i = 0; i < 100; i++) {
    moving.set(PHONEME, [0, 2, 4][i % 3])
    moving.set(TENSENESS, 2.7 * (0.3 / 2.7) ** ((i % 40) / 39))
    const start = performance.now()
    moving.render(RATE / 20)
    ms += performance.now() - start
  }
  measured.fourMoving = (ms / 5000) * 100
  reportCpu(
    "Nyan Vocalist CPU (wasm in Node V8, % of real time at 48 kHz)",
    Object.keys(BUDGET).map((k) => `  ${k}: ${measured[k].toFixed(2)} % (budget ${BUDGET[k]} %, limit here ${cpuLimit(BUDGET[k])} %)`),
  )
  for (const k of Object.keys(BUDGET)) assert.ok(measured[k] < cpuLimit(BUDGET[k]), `${k}: ${measured[k].toFixed(2)} %`)
})

test("a phrase in custom state advances one step per note, on the audio thread", async () => {
  const phrase = ["NN-AA", "MM-OO", "ZZ-EE"]
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: AUTO }, state: { phrase } })
  plugin.render(128) // telemetry is written while processing
  assert.equal(plugin.buffer("voice")[T_PHRASE_LEN], 3)
  const steps = []
  for (let i = 0; i < 5; i++) {
    plugin.noteOn(60, 100)
    plugin.render(RATE / 10)
    steps.push(plugin.buffer("voice")[T_STEP])
    plugin.noteOff(60)
    plugin.render(RATE / 10)
  }
  assert.deepEqual(steps, [0, 1, 2, 0, 1])
})

test("reset stops every voice and restarts the phrase at the selected step", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: AUTO, [STEP]: 1 }, state: { phrase: ["AA", "EE", "OO"] } })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 10)
  plugin.noteOn(62, 100)
  plugin.render(RATE / 10)
  plugin.reset()
  const [silence] = plugin.render(RATE / 10)
  assert.equal(rms(silence), 0)
  plugin.noteOn(60, 100)
  plugin.render(RATE / 10)
  assert.equal(plugin.buffer("voice")[T_STEP], 1)
})

test("the Step param selects a step in Step mode", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: STEP_MODE, [STEP]: 2 }, state: { phrase: ["AA", "EE", "OO"] } })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 10)
  assert.equal(plugin.buffer("voice")[T_STEP], 2)
  plugin.set(STEP, 0)
  plugin.render(RATE / 10)
  assert.equal(plugin.buffer("voice")[T_STEP], 0)
})

test("state changes never grow memory, even thousands of them", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: AUTO } })
  for (let i = 0; i < 2000; i++) {
    // The harness throws if onStateChanged grows memory.
    plugin.setState({ phrase: i % 2 ? ["NN-AA", "AA"] : ["EE", "OO", "MM-OO", "VV-AY", "OY"] })
    if (i % 100 === 0) plugin.render(128)
  }
  plugin.setState(undefined) // state reset to empty: back to the default phrase
  plugin.render(128)
  assert.equal(plugin.buffer("voice")[T_PHRASE_LEN], 4)
})

test("exposed buffers stay within the host's limits", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const total = [...plugin.exposed.values()].reduce((sum, b) => sum + b.floatCount, 0)
  assert.ok(plugin.exposed.size <= 16, `${plugin.exposed.size} buffers`)
  assert.ok(total <= 2048, `${total} floats`)
})

test("telemetry comes to rest when nothing sounds", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 4)
  plugin.noteOff(60)
  plugin.render(RATE * 2)
  const a = plugin.buffer("voice")
  plugin.render(RATE / 2)
  const b = plugin.buffer("voice")
  assert.equal(a[T_SOUNDING], 0)
  assert.deepEqual(a, b, "the UI only redraws when the buffer changes")
})

/**
 * What the UI's ◀, ▶ and chip clicks do in a phrase: aim the next note at step `want` by
 * moving Step by the distance from the step the DSP reports as next (telemetry 20).
 * Adding the phrase length keeps the step the same, so the value stays in 0..31.
 */
function aim(plugin, want, length) {
  const next = plugin.buffer("voice")[T_NEXT]
  const delta = (((want - next) % length) + length) % length
  if (delta === 0) return // already next: nothing to change
  let value = plugin.stepValue + delta
  while (value > 31) value -= length
  plugin.stepValue = value
  plugin.set(STEP, value)
  plugin.render(128)
}
const T_NEXT = 20

test("◀ and ▶ in Auto move the next step, even back to the Step value already set", async () => {
  const phrase = ["AA", "EE", "OO", "EH"]
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: AUTO }, state: { phrase } })
  plugin.stepValue = 0
  const sing = () => {
    plugin.noteOn(60, 100)
    plugin.render(RATE / 20)
    plugin.noteOff(60)
    plugin.render(RATE / 20)
    return plugin.buffer("voice")[T_STEP]
  }
  assert.deepEqual([sing(), sing(), sing()], [0, 1, 2])
  plugin.render(128)
  aim(plugin, plugin.buffer("voice")[T_NEXT] - 1, 4) // ◀
  aim(plugin, plugin.buffer("voice")[T_NEXT] - 1, 4) // ◀
  assert.equal(sing(), 1)
})

test("clicking a chip in Auto makes the next note sing that step", async () => {
  const phrase = ["AA", "EE", "OO", "EH"]
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [PHRASE]: AUTO }, state: { phrase } })
  plugin.stepValue = 0
  for (let i = 0; i < 2; i++) {
    plugin.noteOn(60, 100)
    plugin.render(RATE / 20)
    plugin.noteOff(60)
    plugin.render(RATE / 20)
  }
  aim(plugin, 0, 4)
  plugin.noteOn(60, 100)
  plugin.render(RATE / 20)
  assert.equal(plugin.buffer("voice")[T_STEP], 0)
})

test("after reset() a phrase in Auto sings exactly what a fresh instance sings", async () => {
  // Breath, jitter and shimmer draw from each voice's noise, and Auto counts notes:
  // all of it must start over, or the next play differs from a render.
  const BREATH = 3, JITTER = 4, SHIMMER = 5
  const options = {
    sampleRate: RATE,
    blockSize: 128,
    values: { [PHRASE]: AUTO, [MODE]: POLY, [BREATH]: 0.3, [JITTER]: 2, [SHIMMER]: 5 },
    state: { phrase: ["NN-AA", "ZZ-EE", "OO"] },
  }
  const sing = (plugin) => {
    plugin.noteOn(60, 100)
    const a = plugin.render(RATE / 3)
    plugin.noteOn(64, 90)
    plugin.noteOff(60)
    const b = plugin.render(RATE / 3)
    plugin.noteOff(64)
    const c = plugin.render(RATE / 2)
    return [...a, ...b, ...c]
  }
  const fresh = sing(await loadPlugin(fmx, options))
  const used = await loadPlugin(fmx, options)
  used.set(TENSENESS, 2.2)
  used.set(BREATH, 0)
  for (const key of [48, 55, 62, 69]) used.noteOn(key, 80)
  used.render(RATE / 4)
  used.set(TENSENESS, 1)
  used.set(BREATH, 0.3) // back where the fresh one is, and stopped before a block sees it
  used.stop()
  const again = sing(used)
  let worst = 0
  for (let c = 0; c < fresh.length; c++) for (let i = 0; i < fresh[c].length; i++) worst = Math.max(worst, Math.abs(fresh[c][i] - again[c][i]))
  assert.equal(worst, 0)
})
