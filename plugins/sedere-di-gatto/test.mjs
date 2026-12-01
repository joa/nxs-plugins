// End-to-end tests of the packed dist/sedere-di-gatto.fmx, run with `make test`
// (node --test). The sound budgets are measured natively in tests/budgets.rs; here we
// check the real wasm: the CPU budget, the host's runtime rules, presets and buffers.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/sedere-di-gatto.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const RATE = 48000

/**
 * CPU ceilings, as a share of real time at 48 kHz for the wasm in Node's V8, with all
 * six voices playing the five-saw supersaw through chorus I and Crema. Written before
 * the engine: block size 4096 must stay under 8 %, block size 1 (every call pays the
 * per-call overhead) under 12 %.
 */
const CEILING = { 4096: 8, 1: 12 }
/**
 * The worst case Unison allows: six voices of 16 oscillators, each a saw and a pulse,
 * through chorus I and Crema. Written before the unison engine: under 16 % at block
 * size 4096 and 20 % at block size 1.
 */
const WORST_CEILING = { 4096: 16, 1: 20 }

/**
 * A lean host loop for timing: the harness's memory checks would cost more than the
 * plugin at block size 1. Params and transport are written before every block, as the
 * host does, but as one prepared byte image of their region (65536..66112): looking
 * every param up by name in JS on every call cost 6 % of real time by itself at block
 * size 1 (measured with 43 params), which is the test's cost, not the plugin's.
 */
async function bareInstance(values) {
  const file = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(file.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (k, l, d) => d }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(file.wasm, "base64")), { env })
  const dsp = instance.exports
  const REGION = [65536, 66112]
  const image = new Uint8Array(REGION[1] - REGION[0])
  const view = new DataView(image.buffer)
  for (const p of params) {
    assert.ok(p.id < 64, "this loop only images the first param page")
    view.setFloat32(4 * p.id, values[p.name] ?? p.default, true)
  }
  view.setFloat64(66048 - REGION[0], 120, true)
  view.setFloat64(66072 - REGION[0], RATE / 2, true)
  view.setInt32(66104 - REGION[0], 0, true)
  let memory = null
  let target = null
  const write = () => {
    if (memory !== dsp.memory.buffer) {
      memory = dsp.memory.buffer
      target = new Uint8Array(memory, REGION[0], image.length)
    }
    target.set(image)
  }
  write()
  dsp.init(RATE)
  const page = dsp.memory.grow(1) * 65536
  return { dsp, write, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

function cpuPercent({ dsp, write, buffers }, block, seconds) {
  const blocks = Math.ceil((seconds * RATE) / block)
  const start = performance.now()
  for (let i = 0; i < blocks; i++) {
    write()
    dsp.process(...buffers, block)
  }
  const elapsed = (performance.now() - start) / 1000
  return (elapsed / ((blocks * block) / RATE)) * 100
}

async function measureCpu(values) {
  const measured = {}
  for (const block of [4096, 1]) {
    const plugin = await bareInstance(values)
    for (const key of [48, 52, 55, 60, 64, 67]) plugin.dsp.noteOn(key, 100)
    cpuPercent(plugin, block, 0.5) // warm up the JIT
    // The best of three runs: other tests share the machine.
    measured[block] = Math.min(...[0, 1, 2].map(() => cpuPercent(plugin, block, 1.5)))
  }
  return measured
}

test("CPU: the default and the worst case stay under their ceilings at block sizes 1 and 4096", async () => {
  const title = "Sedere di Gatto CPU (wasm in Node V8, % of real time at 48 kHz), chorus I, Crema 30 %"
  const lines = []
  const cases = [
    ["6 voices × 5 saws (Supersaw, Unison 5)", { "Osc Mode": 3, Chorus: 1, Sustain: 1 }, CEILING],
    ["6 voices × 16 saw+pulse (Unison 16, the worst case)", { "Osc Mode": 2, Unison: 16, Chorus: 1, Sustain: 1 }, WORST_CEILING],
  ]
  const failures = []
  for (const [name, values, ceiling] of cases) {
    const measured = await measureCpu(values)
    lines.push(`  ${name}`)
    for (const block of [4096, 1]) {
      const limit = cpuLimit(ceiling[block])
      lines.push(`    block ${block}: ${measured[block].toFixed(2)} % (ceiling ${ceiling[block]} %, limit here ${limit} %)`)
      if (!(measured[block] < limit)) failures.push(`${name}, block ${block}: ${measured[block].toFixed(2)} %`)
    }
  }
  reportCpu(title, lines)
  const dir = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
  mkdirSync(dir, { recursive: true })
  writeFileSync(`${dir}sedere-di-gatto-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})

test("every preset names real params and stays in range", () => {
  const byName = new Map(loadParams().map((p) => [p.name, p]))
  const names = manifest.params.find((p) => p.name === "Preset").choices
  assert.deepEqual(manifest.presets.map((p) => p.name), names, "the Preset choices are the presets, in order")
  assert.deepEqual(manifest.presets[0].values, {}, "the first preset is the defaults")
  for (const preset of manifest.presets) {
    for (const [name, value] of Object.entries(preset.values)) {
      const p = byName.get(name)
      assert.ok(p, `${preset.name}: no param "${name}"`)
      assert.ok(value >= p.min && value <= p.max, `${preset.name}: ${name} ${value} outside ${p.min}..${p.max}`)
      assert.ok(!["Volume", "Preset"].includes(name), `${preset.name} must not set ${name}`)
    }
  }
})

function loadParams() {
  return JSON.parse(JSON.parse(readFileSync(fmx, "utf8")).metadata).params
}

const valuesOf = (preset) => {
  const byName = new Map(loadParams().map((p) => [p.name, p.id]))
  return Object.fromEntries(Object.entries(preset.values).map(([name, v]) => [byName.get(name), v]))
}

test("every preset plays chords in random block sizes within the runtime rules", async () => {
  const lines = ["headroom: each preset, 6 voices held at velocity 110 plus two steals, Volume 0 dB"]
  for (const preset of manifest.presets) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: valuesOf(preset) })
    for (const key of [48, 55, 60, 63, 67, 70, 72, 75]) plugin.noteOn(key, 110) // 8 notes: two steals
    const [left, right] = plugin.render(RATE) // throws on faults, host writes, growth, non-finite
    for (const key of [48, 55, 60, 63, 67, 70, 72, 75]) plugin.noteOff(key)
    plugin.render(RATE / 2)
    const loudest = Math.max(peak(left), peak(right))
    lines.push(`  ${preset.name}: peak ${(20 * Math.log10(loudest)).toFixed(1)} dBFS`)
    assert.ok(peak(left) > 0.01 && peak(right) > 0.01, `${preset.name} is audible`)
    assert.ok(loudest < 1, `${preset.name} clips: ${loudest.toFixed(2)}`)
  }
  console.log(lines.join("\n"))
  writeFileSync(fileURLToPath(new URL("../../target/budgets/sedere-di-gatto-headroom.txt", import.meta.url)), lines.join("\n") + "\n")
})

test("the buffers: telemetry and an 8-band spectrum, inside the host's limits", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const total = [...plugin.exposed.values()].reduce((n, b) => n + b.floatCount, 0)
  assert.ok(plugin.exposed.size <= 16 && total <= 2048, `${plugin.exposed.size} buffers, ${total} floats`)
  assert.equal(plugin.buffer("spectrum").length, 8)
  plugin.noteOn(60, 100)
  plugin.noteOn(64, 100)
  plugin.noteOn(67, 100)
  plugin.render(RATE / 2)
  const t = plugin.buffer("telemetry")
  assert.equal(t[0], 3, "three voices")
  assert.ok(t[1] > 0 && t[2] > 0, "peaks")
  assert.equal(t[6], 1, "sounding")
  assert.ok(plugin.buffer("spectrum").some((band) => band > 0))
})

const LIVE = ["telemetry", "spectrum", "env-20", "env-29", "lfo-39", "modulation"]
const idOf = (name) => loadParams().find((p) => p.name === name).id

test("silence is still: once the notes have died away every buffer stops changing", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 4)
  plugin.noteOff(60)
  plugin.render(RATE * 4) // release (0.25 s) and every meter's decay to exact zero
  const before = LIVE.map((name) => plugin.buffer(name))
  plugin.render(RATE)
  const after = LIVE.map((name) => plugin.buffer(name))
  assert.deepEqual(after, before, "bit-identical buffers")
  assert.equal(after[0][0], 0, "no voices")
  assert.equal(after[0][6], 0, "not sounding")
  for (const view of after.slice(2, 4)) assert.ok(view.every((x) => x === 0), "no envelope markers")
  assert.deepEqual([after[5][0], after[5][2]], [-1, -1], "no modulation shown")
})

test("the envelope views show each voice's stage; a looping envelope never holds", async () => {
  const values = { [idOf("Filter Loop")]: 1, [idOf("Filter Attack")]: 0.01, [idOf("Filter Decay")]: 0.05 }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
  plugin.noteOn(60, 100)
  plugin.noteOn(64, 100)
  const seen = { amp: new Set(), filter: new Set() }
  for (let i = 0; i < 60; i++) {
    plugin.render(RATE / 100) // 10 ms steps through 0.6 s
    seen.amp.add(plugin.buffer("env-20")[0])
    seen.filter.add(plugin.buffer("env-29")[0])
    const second = plugin.buffer("env-20").slice(3, 6)
    assert.ok(second[0] >= 1, "the second voice shows too")
  }
  // Amp: attack, decay, then sustain. Filter (looping): attack and decay, over and over.
  assert.ok(seen.amp.has(3), `amp stages ${[...seen.amp]}`)
  assert.deepEqual([...seen.filter].sort(), [1, 2], `filter stages ${[...seen.filter]}`)
  plugin.noteOff(60)
  plugin.noteOff(64)
  plugin.render(RATE / 50)
  assert.equal(plugin.buffer("env-29")[0], 4, "released")
})

test("LFO: synced rates follow the tempo, and Retrigger restarts each voice's phase", async () => {
  // Synced to 1/4 at 120 BPM: 2 Hz, so a quarter of a second is half a cycle.
  const synced = await loadPlugin(fmx, {
    sampleRate: RATE, tempo: 120,
    values: { [idOf("LFO Sync")]: 1, [idOf("LFO Rate (sync)")]: 7, [idOf("LFO Retrigger")]: 1 },
  })
  synced.noteOn(60, 100)
  synced.render(RATE / 4)
  const phase = synced.buffer("lfo-39")[1]
  assert.ok(Math.abs(phase - 0.5) < 0.01, `phase ${phase} after 0.25 s at 2 Hz`)
  // A second note starts its own LFO at 0 while the first runs on.
  synced.noteOn(67, 100)
  synced.render(RATE / 100)
  const view = synced.buffer("lfo-39") // per voice: sounding, phase, output
  const phases = [1, 4].map((i) => view[i]).sort((a, b) => a - b)
  assert.ok(phases[0] < 0.03 && phases[1] > 0.5, `phases ${phases}`)
})

test("LFO: nothing during the delay, a linear fade-in after it, and S&H holds a level per cycle", async () => {
  // Square at 2 Hz (±1, so the output is the depth), delayed 0.2 s, faded in over 0.2 s.
  const plugin = await loadPlugin(fmx, {
    sampleRate: RATE,
    values: { [idOf("LFO Rate")]: 2, [idOf("LFO Shape")]: 2, [idOf("LFO Delay")]: 0.2, [idOf("LFO Fade In")]: 0.2, [idOf("LFO Retrigger")]: 1 },
  })
  plugin.noteOn(60, 100)
  plugin.render(RATE * 0.15)
  assert.equal(plugin.buffer("lfo-39")[2], 0, "silent during the delay")
  plugin.render(RATE * 0.15) // 0.3 s: half way through the fade
  const half = Math.abs(plugin.buffer("lfo-39")[2])
  assert.ok(Math.abs(half - 0.5) < 0.05, `half depth: ${half}`)
  plugin.render(RATE * 0.15)
  assert.ok(Math.abs(Math.abs(plugin.buffer("lfo-39")[2]) - 1) < 1e-6, "full depth")

  // Sample & hold at 1 Hz: the same level all through a cycle, a new one in the next.
  const sh = await loadPlugin(fmx, {
    sampleRate: RATE,
    values: { [idOf("LFO Rate")]: 1, [idOf("LFO Shape")]: 5, [idOf("LFO Retrigger")]: 1 },
  })
  sh.noteOn(60, 100)
  const levels = []
  for (let i = 0; i < 6; i++) {
    sh.render(RATE * 0.3)
    levels.push(sh.buffer("lfo-39")[2])
  }
  // 0.3, 0.6, 0.9 s are in the first cycle; 1.2, 1.5, 1.8 s in the second.
  assert.equal(levels[0], levels[2], `held through the first cycle: ${levels}`)
  assert.equal(levels[3], levels[5], `held through the second: ${levels}`)
  assert.notEqual(levels[0], levels[3], "a new level each cycle")
})

test("the modulation view shows the cutoff the newest voice plays", async () => {
  // Cutoff 1000 Hz, the filter envelope at full sustain 2 octaves up, no key tracking.
  const values = {
    [idOf("Cutoff")]: 1000, [idOf("Env Range")]: 2, [idOf("Key Track")]: 0,
    [idOf("Filter Attack")]: 0.001, [idOf("Filter Sustain")]: 1,
  }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 5)
  const m = plugin.buffer("modulation")
  assert.equal(m[0], idOf("Cutoff"))
  assert.ok(Math.abs(m[1] - 4000) < 40, `cutoff now ${m[1]} Hz`)
  assert.equal(m[2], idOf("Pulse Width"))
  assert.ok(Math.abs(m[3] - 50) < 0.01, "no PWM, so the width is the knob's")
})

test("reset silences every voice", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  for (const key of [48, 52, 55]) plugin.noteOn(key, 100)
  plugin.render(RATE / 4)
  plugin.reset()
  const [left] = plugin.render(RATE / 10)
  // The chorus and decimator are cleared too, so nothing rings on.
  assert.ok(peak(left) < 1e-6, `${peak(left)}`)
})

/** The largest difference between two stereo renders, in dBFS (−Infinity: identical). */
function worstDb(a, b) {
  let worst = 0
  for (let c = 0; c < 2; c++) for (let i = 0; i < a[c].length; i++) worst = Math.max(worst, Math.abs(a[c][i] - b[c][i]))
  return 20 * Math.log10(worst)
}

test("a synced LFO moves inside long host blocks: random block sizes play like blocks of 32", async () => {
  // A sine synced to 1/16 at 120 BPM (8 Hz) on the filter and pitch at full depth, the
  // transport running. The host gives the song position at block start only; read once
  // per block, the LFO stood still through a block and jumped at the next (−14 dBFS
  // apart before the fix). Now each control chunk reads it at its own sample.
  const values = {
    [idOf("LFO Sync")]: 1, [idOf("LFO Rate (sync)")]: 13, [idOf("LFO Shape")]: 1,
    [idOf("LFO Filter")]: 1, [idOf("Vibrato")]: 50, [idOf("Tail Wiggle")]: 1,
  }
  const run = async (blockSize) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, blockSize, values })
    plugin.play(0)
    plugin.noteOn(48, 100)
    return plugin.render(RATE)
  }
  const db = worstDb(await run(32), await run(undefined))
  assert.ok(db <= -120, `random blocks differ from blocks of 32 by ${db.toFixed(1)} dBFS`)
})

test("after reset() the LFO plays like a fresh instance's: S&H, Retrigger, Sync", async () => {
  // The determinism suite plays the defaults, where the LFO has no depth. Here it has,
  // in each of its modes; a used instance, reset, must match a fresh one exactly.
  const modes = [
    { [idOf("LFO Shape")]: 5 },
    { [idOf("LFO Shape")]: 5, [idOf("LFO Retrigger")]: 1 },
    { [idOf("LFO Shape")]: 1, [idOf("LFO Sync")]: 1, [idOf("LFO Rate (sync)")]: 13 },
  ]
  const depth = { [idOf("LFO Filter")]: 1, [idOf("Vibrato")]: 50, [idOf("PWM")]: 1, [idOf("Tail Wiggle")]: 1, [idOf("LFO Rate")]: 6 }
  const script = (plugin) => {
    plugin.play(0)
    plugin.noteOn(60, 100)
    const a = plugin.render(RATE / 2)
    plugin.noteOn(67, 90)
    const b = plugin.render(RATE / 2)
    return [0, 1].map((c) => Float32Array.from([...a[c], ...b[c]]))
  }
  for (const mode of modes) {
    const values = { ...depth, ...mode }
    const fresh = script(await loadPlugin(fmx, { sampleRate: RATE, blockSize: 128, values }))
    const used = await loadPlugin(fmx, { sampleRate: RATE, blockSize: 128, values })
    used.play(7.3)
    for (const key of [40, 52, 64]) used.noteOn(key, 70)
    used.render(33605) // not a whole number of control chunks: stops mid-chunk
    used.stop()
    const db = worstDb(fresh, script(used))
    assert.equal(db, -Infinity, `${JSON.stringify(mode)}: differs by ${db.toFixed(1)} dBFS`)
  }
})
