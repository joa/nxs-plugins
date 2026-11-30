// End-to-end tests of the packed dist/cathulhu.fmx (node --test), plus the analyser
// and metric gates on synthetic signals (tests/*.mjs). None of them needs data outside
// the repo; the NSynth gates live in tools/cathulhu.

import assert from "node:assert/strict"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

import { loadPlugin, peak, rms } from "../../scripts/harness.mjs"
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
      const reference = L.render(model, { rate: RATE, ratio, seconds: 0.6, params: { follow: 0.5, ...params, hold: 0 } })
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
