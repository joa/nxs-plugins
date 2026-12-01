// End-to-end tests of the packed dist/cathulhu.fmx (node --test), plus the analyser
// and metric gates on synthetic signals (tests/*.mjs). None of them needs data outside
// the repo; the NSynth gates live in tools/cathulhu.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu, rms } from "../../scripts/harness.mjs"
import { harmonic, midiHz, mix, partials, randomAmps, rng, shapedNoise } from "./tests/signals.mjs"

import "./tests/metrics.mjs"
import "./tests/analyser.mjs"

await import(new URL("./metrics.js", import.meta.url).href)
await import(new URL("./learn.js", import.meta.url).href)
const L = globalThis.CathulhuLearn

const fmx = fileURLToPath(new URL("../../dist/cathulhu.fmx", import.meta.url))
const RATE = 48000
const ID = { volume: 0, tone: 1, bright: 2, follow: 3, shift: 4, stretch: 5, snap: 6, speed: 7, position: 10, hold: 11, blur: 12 }

const stateOf = (bytes) => ({ cathulhu: 1, model: L.toBase64(bytes) })
const db = (x) => 20 * Math.log10(x)

/** Plays `key` held for `seconds` through the wasm, Volume 0 dB, Hold off. */
async function play(bytes, key, seconds, values = {}) {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(bytes), values: { [ID.volume]: 0, [ID.hold]: 0, ...values } })
  plugin.noteOn(key, 100)
  return plugin.render(Math.round(seconds * RATE))[0]
}

const sounds = {
  note: () => harmonic({ f0: 220, amps: randomAmps(rng(1), 30), seconds: 1, decayDb: 6 }),
  bell: () => partials([1, 2.76, 5.4, 8.93].map((r, j) => ({ freq: 300 * r, amp: 0.3 / (j + 1), decayDb: 5 + 5 * j })), { seconds: 1 }),
  breath: () => mix(harmonic({ f0: 330, amps: randomAmps(rng(2), 10), seconds: 1 }), shapedNoise({ edges: L.BAND_EDGES, bandDb: L.BAND_EDGES.slice(1).map((_, b) => -40 - b), seconds: 1 })),
}

test("parity: the wasm plays what learn.js's reference synth renders (within −60 dB)", async () => {
  const report = []
  for (const [name, make] of Object.entries(sounds)) {
    const learned = await L.learn(make(), RATE, { passes: 1 })
    const model = learned.model
    for (const [semitones, params] of [
      [0, {}],
      [7, { follow: 0.2, bright: 3, blur: 0.3 }],
      [-12, { follow: 1, shift: 0.3, stretch: 0.4, tone: -0.3, snap: 0.5 }],
    ]) {
      // Play the key nearest the root, transposed; the reference gets the same ratio.
      const key = Math.round(69 + 12 * Math.log2(model.rootHz / 440)) + semitones
      const ratio = midiHz(key) / model.rootHz
      const values = Object.fromEntries(Object.entries(params).map(([k, v]) => [ID[k], v]))
      const wasm = await play(learned.bytes, key, 0.6, values)
      const reference = L.render(model, { rate: RATE, ratio, seconds: 0.6, params: { ...params, hold: 0 } })
      // Skip the shared ADSR's 1 ms attack, which the reference doesn't have.
      const from = Math.round(0.002 * RATE)
      const a = reference.subarray(from)
      const difference = a.map((s, i) => s - wasm[from + i])
      const level = db(rms(difference) / rms(a))
      report.push(`${name} ${semitones >= 0 ? "+" : ""}${semitones}: ${level.toFixed(1)} dB`)
      assert.ok(level < -60, `${name} at ${semitones} semitones: the difference is ${level.toFixed(1)} dB`)
    }
  }
  console.log(report.join("\n"))
})

test("with no state, the built-in pluck plays", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60, 100)
  const [left] = plugin.render(RATE / 2)
  assert.ok(peak(left) > 0.05, `peak ${peak(left)}`)
})

test("a corrupt or truncated model keeps the current sound and never faults", async () => {
  const learned = await L.learn(sounds.note(), RATE, { passes: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(learned.bytes), values: { [ID.volume]: 0 } })
  plugin.noteOn(57, 100)
  const [before] = plugin.render(RATE / 4)
  const random = rng(5)
  for (let i = 0; i < 200; i++) {
    const bytes = learned.bytes.slice(0, Math.floor(random() * learned.bytes.length))
    if (i % 2) for (let j = 0; j < 20; j++) bytes[Math.floor(random() * bytes.length)] = Math.floor(random() * 256)
    plugin.setState(i % 3 ? stateOf(bytes) : { model: "not base64 at all!" })
    plugin.render(64)
  }
  plugin.setState({})
  plugin.noteOn(57, 100)
  const [after] = plugin.render(RATE / 4)
  assert.ok(peak(before) > 0.05 && peak(after) > 0.05, `${peak(before)}, ${peak(after)}`)
})

test("a new model fades sounding voices and then plays", async () => {
  const note = await L.learn(sounds.note(), RATE, { passes: 0 })
  const bell = await L.learn(sounds.bell(), RATE, { passes: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(note.bytes), values: { [ID.volume]: 0 } })
  plugin.noteOn(57, 100)
  plugin.render(RATE / 4)
  plugin.setState(stateOf(bell.bytes))
  const [fade] = plugin.render(RATE / 50)
  assert.ok(peak(fade.subarray(fade.length - 64)) < 1e-6, "the old note is gone 20 ms later")
  plugin.noteOn(60, 100)
  const [next] = plugin.render(RATE / 4)
  assert.ok(peak(next) > 0.05)
})

test("the saved state stays under 64 KiB for 10 s of white noise and a dense 10 s mix", async () => {
  const random = rng(9)
  const white = Float32Array.from({ length: 10 * 44100 }, () => random() * 2 - 1)
  const dense = mix(
    ...Array.from({ length: 8 }, (_, i) => harmonic({ f0: midiHz(40 + 5 * i), amps: randomAmps(rng(i), 25), seconds: 10, rate: 44100, vibrato: { cents: 20 + i, hz: 3 + i * 0.4 } })),
    shapedNoise({ edges: L.BAND_EDGES, bandDb: L.BAND_EDGES.slice(1).map(() => -45), seconds: 10, rate: 44100 }),
  )
  for (const [name, x] of [["white noise", white], ["mix", dense]]) {
    const learned = await L.learn(x, 44100, { passes: 0 })
    const text = JSON.stringify({ cathulhu: 1, tier: learned.model.tier, model: L.toBase64(learned.bytes), about: { bytes: learned.bytes.length } })
    const size = new TextEncoder().encode(text).length
    console.log(`${name}: tier ${learned.model.tier}, ${learned.bytes.length} B model, ${size} B state, ε ${learned.epsilon} dB`)
    assert.ok(size <= 65536, `${name}: ${size} bytes`)
  }
})

// ── CPU (design §9 C, E6) ──────────────────────────────────────────────────────

const CEILING = { 4096: 12, 1: 18 }

/** The heaviest legal models, built directly: every oscillator and band in use. */
function heaviest(kind) {
  const times = Float64Array.from([0, 10])
  const noise = new Float64Array(2 * L.NB).fill(-50)
  const base = { rootHz: 100, refVelocity: 100, duration: 10, times, noise, hold: [2, 8] }
  if (kind === "H") {
    const K = L.MAX_HARMONICS
    return { ...base, tier: "H", sources: [{ K, B: 1e-4, rootHz: 100, f0: Float64Array.from([100, 101]), amp: new Float64Array(2 * K).fill(-30) }], lanes: null }
  }
  const lanes = L.MAX_LANES
  const freq = Float64Array.from({ length: 2 * lanes }, (_, i) => 60 * 1.06 ** (i % lanes) * (i >= lanes ? 1.01 : 1))
  return { ...base, tier: "G", sources: [], lanes: { L: lanes, freq, amp: new Float64Array(2 * lanes).fill(-30), moving: new Uint8Array(lanes).fill(1) } }
}

/**
 * A lean host loop for timing (as Sedere's): the harness's memory checks would cost
 * more than the plugin at block size 1. Params are written as one prepared image.
 */
async function bareInstance(bytes, values) {
  const file = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(file.metadata)
  const text = Buffer.from(L.toBase64(bytes))
  let dsp
  const env = {
    abort: () => {
      throw new Error("abort")
    },
    hostExposeBuffer: () => 1,
    getStateString: (keyPtr, keyLen, outPtr, outCap) => {
      const key = Buffer.from(dsp.memory.buffer, keyPtr, keyLen).toString()
      if (key !== "model") return -1
      const n = Math.min(outCap, text.length)
      new Uint8Array(dsp.memory.buffer, outPtr, n).set(text.subarray(0, n))
      return n
    },
    getStateInt: (k, l, d) => d,
  }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(file.wasm, "base64")), { env })
  dsp = instance.exports
  const REGION = [65536, 66112]
  const image = new Uint8Array(REGION[1] - REGION[0])
  const view = new DataView(image.buffer)
  for (const p of params) view.setFloat32(4 * p.id, values[p.name] ?? p.default, true)
  view.setFloat64(66048 - REGION[0], 120, true)
  view.setFloat64(66072 - REGION[0], RATE / 2, true)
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
  dsp.onStateChanged()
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
  return ((performance.now() - start) / 1000 / ((blocks * block) / RATE)) * 100
}

test("CPU: 8 voices on the heaviest models stay under 12 % (block 4096) and 18 % (block 1)", async () => {
  const title = "Cathulhu CPU (wasm in Node V8, % of real time at 48 kHz), 8 voices, Blur on, Hold on"
  const lines = []
  const failures = []
  for (const [name, kind] of [
    ["H: 128 harmonics + 20 noise bands per voice", "H"],
    ["G: 96 moving lanes + 20 noise bands per voice", "G"],
  ]) {
    const bytes = L.encode(heaviest(kind))
    lines.push(`  ${name}`)
    for (const block of [4096, 1]) {
      const plugin = await bareInstance(bytes, { Blur: 0.5, Hold: 1, "Formant Follow": 0.5, Brightness: 2 })
      for (const key of [36, 40, 43, 47, 50, 53, 57, 60]) plugin.dsp.noteOn(key, 100)
      cpuPercent(plugin, block, 0.5) // warm up the JIT
      const measured = Math.min(...[0, 1, 2].map(() => cpuPercent(plugin, block, 1.5)))
      const limit = cpuLimit(CEILING[block])
      lines.push(`    block ${block}: ${measured.toFixed(2)} % (ceiling ${CEILING[block]} %, limit here ${limit} %)`)
      if (!(measured < limit)) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
  }
  reportCpu(title, lines)
  const dir = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
  mkdirSync(dir, { recursive: true })
  writeFileSync(`${dir}cathulhu-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})

// ── Instrument basics, Hold, swaps and the format's bound ──────────────────────

test("a corrupt state arriving while a new model waits keeps the old model and never faults", async () => {
  const note = await L.learn(sounds.note(), RATE, { passes: 0 })
  const bell = await L.learn(sounds.bell(), RATE, { passes: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(note.bytes), values: { [ID.volume]: 0 } })
  plugin.noteOn(57, 100)
  plugin.render(RATE / 4)
  plugin.setState(stateOf(bell.bytes)) // valid: waits for the voice to fade
  plugin.setState(stateOf(bell.bytes.slice(0, bell.bytes.length >> 1))) // truncated, before the swap
  plugin.render(RATE / 10)
  plugin.noteOn(57, 100)
  const [after] = plugin.render(RATE / 4) // throws on any fault or non-finite sample
  assert.ok(peak(after) > 0.05)
})

test("Hold (the default) sustains a held note past the end of the learned sound", async () => {
  const learned = await L.learn(sounds.note(), RATE, { passes: 0 }) // 1 s, decaying
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(learned.bytes), values: { [ID.volume]: 0 } })
  plugin.noteOn(57, 100)
  const [held] = plugin.render(3 * RATE)
  const late = rms(held.subarray(2.5 * RATE))
  const early = rms(held.subarray(0.2 * RATE, 0.5 * RATE))
  assert.ok(late > early * 0.1, `at 2.5 s the note is ${db(late / early).toFixed(1)} dB under its start`)
  // With Hold the playhead wanders inside the hold region; without, it runs to the end.
  const held0 = plugin.buffer("voices")[0]
  const [h0, h1] = learned.model.hold.map((t) => t / learned.model.duration)
  assert.ok(held0 >= h0 - 0.01 && held0 <= h1 + 0.01, `playhead ${held0} outside ${h0}..${h1}`)
  const oneShot = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(learned.bytes), values: { [ID.hold]: 0 } })
  oneShot.noteOn(57, 100)
  oneShot.render(3 * RATE)
  assert.equal(oneShot.buffer("voices")[0], 1)
})

test("note-off releases to silence, reset silences at once", async () => {
  const learned = await L.learn(sounds.breath(), RATE, { passes: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(learned.bytes) })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 4)
  plugin.noteOff(60)
  const [tail] = plugin.render(RATE) // release 300 ms
  assert.equal(peak(tail.subarray(RATE / 2)), 0)
  plugin.noteOn(60, 100)
  plugin.render(RATE / 4)
  plugin.reset()
  const [after] = plugin.render(512)
  assert.equal(peak(after), 0)
})

test("the live buffers move: envelope stages, playheads and the LFO's modulation on its knobs", async () => {
  const learned = await L.learn(sounds.note(), RATE, { passes: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, state: stateOf(learned.bytes), values: { 16: 0.3, 17: 6 } })
  assert.deepEqual(plugin.buffer("modulation").slice(0, 1), Float32Array.of(0)) // silent before any note
  plugin.noteOn(60, 100)
  plugin.render(RATE / 2)
  const env = plugin.buffer("env-18")
  assert.ok(env[0] >= 1 && env[0] <= 4, `voice 0 in stage ${env[0]}`)
  const heads = plugin.buffer("voices")
  assert.ok(heads[0] > 0 && heads[0] <= 1 && heads[1] > 0, `playhead ${heads[0]}, level ${heads[1]}`)
  const m = plugin.buffer("modulation")
  assert.deepEqual([m[0], m[2]], [10, 2], "Position and Brightness are shown")
  plugin.reset()
  plugin.render(64)
  assert.equal(plugin.buffer("voices")[0], -1)
})

test("the model stays parametric: at most 2 values per oscillator, 20 bands and 4 more per breakpoint", async () => {
  // Design §0: no samples, no STFT bins, no phases. Counted on the decoded format for
  // the heaviest models and for learned ones.
  const bound = 2 * L.MAX_HARMONICS + L.NB + 4
  for (const model of [heaviest("H"), heaviest("G"), (await L.learn(sounds.breath(), RATE, { passes: 0 })).model]) {
    const decoded = L.decode(L.encode(model))
    const perSource = decoded.sources.reduce((s, x) => s + 1 + x.K, 0)
    const perLane = decoded.lanes ? decoded.lanes.L + decoded.lanes.moving.reduce((s, m) => s + m, 0) : 0
    const values = 1 + perSource + perLane + L.NB
    assert.ok(values <= bound, `${values} values per breakpoint (bound ${bound})`)
  }
})

// ── Block size and reset() ─────────────────────────────────────────────────────

/** The LFO at work: sample & hold per voice (Retrigger), a delay, every depth on. */
const WOBBLY = { 15: 40, 16: 0.2, 17: 4, 27: 7, 30: 1, 31: 5, 32: 0.1, 33: 0.05 }

/** Two notes through the LFO, then their release; both channels, every sample. */
function wobble(plugin) {
  plugin.noteOn(57, 100)
  plugin.noteOn(64, 90)
  const a = plugin.render(RATE / 2)
  plugin.noteOff(57)
  plugin.noteOff(64)
  const b = plugin.render(RATE / 2)
  return [...a, ...b]
}

function worstDifference(a, b) {
  let worst = 0
  for (let c = 0; c < a.length; c++) for (let i = 0; i < a[c].length; i++) worst = Math.max(worst, Math.abs(a[c][i] - b[c][i]))
  return worst
}

test("the LFO steps on the same grid at any block size (within −120 dBFS)", async () => {
  // Its 128-sample ticks run on across blocks, so sample & hold edges, the Delay's
  // end and every step land on the same sample whatever blocks the host sends.
  const learned = await L.learn(sounds.note(), RATE, { passes: 0 })
  const options = { sampleRate: RATE, state: stateOf(learned.bytes), values: { [ID.volume]: 0, ...WOBBLY } }
  const fixed = wobble(await loadPlugin(fmx, { ...options, blockSize: 128 }))
  for (const blockSize of [null, 1, 100]) {
    const other = wobble(await loadPlugin(fmx, { ...options, blockSize }))
    const worst = worstDifference(fixed, other)
    assert.ok(worst <= 1e-6, `block ${blockSize ?? "random"}: differs by ${db(worst).toFixed(1)} dBFS`)
  }
})

test("after reset() a learned model plays like a fresh instance, even with a new model waiting", async () => {
  const note = await L.learn(sounds.note(), RATE, { passes: 0 })
  const bell = await L.learn(sounds.bell(), RATE, { passes: 0 })
  const options = { sampleRate: RATE, blockSize: 128, values: { [ID.volume]: 0, ...WOBBLY } }
  const fresh = wobble(await loadPlugin(fmx, { ...options, state: stateOf(bell.bytes) }))

  // Played on another model, with the bell arriving while voices still sound: the
  // swap waits for them, and the stop must not leave it waiting.
  const used = await loadPlugin(fmx, { ...options, state: stateOf(note.bytes) })
  used.set(ID.stretch, 0.6)
  used.set(ID.volume, -20)
  for (const key of [40, 47, 52, 59, 64]) used.noteOn(key, 70)
  used.render(RATE / 3)
  used.setState(stateOf(bell.bytes))
  used.render(RATE / 50)
  used.set(ID.stretch, 0)
  used.set(ID.volume, 0)
  used.stop()
  const again = wobble(used)
  assert.equal(worstDifference(fresh, again), 0)
})
