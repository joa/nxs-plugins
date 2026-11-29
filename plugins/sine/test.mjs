// End-to-end tests of the packed dist/sine.fmx, run with `make test` (node --test).
// They run the real wasm in scripts/harness.mjs, a small Node version of the host.

import assert from "node:assert/strict"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

import { frequency, loadPlugin, peak, rms } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/sine.fmx", import.meta.url))
const RATE = 48000
const LEVEL = 0
const ALIAS = 1
// The shared envelope block starts at id 2 (crates/nxs/src/envelope.rs).
const ATTACK = 2
const DECAY = 3
const SUSTAIN = 4
const RELEASE = 5
const SYNC = 6
const ATTACK_SYNC = 7
const QUARTER = 10 // index of "1/4" in the note lengths

test("A4 plays at 440 Hz at the default level of -12 dB", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [SUSTAIN]: 1 } })
  plugin.noteOn(69, 127)
  const [left, right] = plugin.render(RATE)
  const steady = left.subarray(RATE / 10) // skip the attack and smoothing

  assert.deepEqual(left, right, "mono: both channels equal")
  assert.ok(Math.abs(frequency(steady, RATE) - 440) < 0.5, `${frequency(steady, RATE)} Hz`)
  assert.ok(Math.abs(peak(steady) - 10 ** (-12 / 20)) < 0.01, `peak ${peak(steady)}`)
})

test("pitch follows the key", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: 44100 })
  plugin.noteOn(48) // C3
  const [left] = plugin.render(44100)
  assert.ok(Math.abs(frequency(left.subarray(4410), 44100) - 130.81) < 0.2)
})

test("note off releases to silence", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60)
  plugin.render(RATE / 4)
  plugin.noteOff(60)
  const [tail] = plugin.render(RATE / 2)
  assert.equal(peak(tail.subarray(RATE / 4)), 0)
})

test("reset silences held voices", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60)
  plugin.render(1000)
  plugin.reset()
  const [after] = plugin.render(1000)
  assert.equal(peak(after), 0)
})

test("level at minimum is silent", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [LEVEL]: -60 } })
  plugin.noteOn(69)
  const [left] = plugin.render(RATE / 2)
  assert.ok(peak(left.subarray(RATE / 4)) < 1e-6)
})

test("alias keeps the pitch but adds harmonics", async () => {
  const pure = await loadPlugin(fmx, { sampleRate: RATE, values: { [LEVEL]: 0, [ALIAS]: 0 } })
  const chip = await loadPlugin(fmx, { sampleRate: RATE, values: { [LEVEL]: 0, [ALIAS]: 1 } })
  for (const plugin of [pure, chip]) plugin.noteOn(57) // A3, 220 Hz
  const [a] = pure.render(RATE)
  const [b] = chip.render(RATE)
  const steadyA = a.subarray(RATE / 10)
  const steadyB = b.subarray(RATE / 10)

  assert.ok(Math.abs(frequency(steadyB, RATE) - 220) < 0.5)
  // The stepped wave differs from the sine by a clearly audible amount.
  const difference = steadyA.map((s, i) => s - steadyB[i])
  assert.ok(rms(difference) > 0.05, `difference rms ${rms(difference)}`)
})

test("a full chord with voice stealing stays finite", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [LEVEL]: 0, [ALIAS]: 0.5 } })
  for (let key = 40; key < 60; key++) plugin.noteOn(key, 127)
  const [left] = plugin.render(RATE) // render() throws on any non-finite sample
  assert.ok(peak(left) > 0)
})

test("the scope buffer shows a trace that starts at a rising zero crossing", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  assert.ok(plugin.exposed.has("scope"))
  plugin.noteOn(69)
  plugin.render(RATE / 2)
  const trace = plugin.buffer("scope")
  assert.equal(trace.length, 512)
  assert.ok(trace[0] >= 0 && trace[0] < 0.1 && trace[1] > trace[0], `starts ${trace[0]}, ${trace[1]}`)
})

test("the envelope decays to the sustain level", async () => {
  const values = { [LEVEL]: 0, [ATTACK]: 0.001, [DECAY]: 0.1, [SUSTAIN]: 0.5 }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
  plugin.noteOn(69, 127)
  const [left] = plugin.render(RATE / 2)
  assert.ok(peak(left.subarray(0, 480)) > 0.9, "reaches full level after a 1 ms attack")
  assert.ok(Math.abs(peak(left.subarray(RATE / 4)) - 0.5) < 0.01, `sustains at ${peak(left.subarray(RATE / 4))}`)
})

test("a free 200 ms attack is halfway after 100 ms", async () => {
  const values = { [LEVEL]: 0, [ATTACK]: 0.2, [SUSTAIN]: 1 }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
  plugin.noteOn(69, 127)
  const [left] = plugin.render(RATE / 2)
  const around = (ms) => peak(left.subarray((ms - 3) * 48, (ms + 3) * 48))
  assert.ok(Math.abs(around(100) - 0.5) < 0.03, `level ${around(100)} at 100 ms`)
  assert.ok(around(300) > 0.99)
})

test("a synced 1/4 attack follows the tempo", async () => {
  const values = { [LEVEL]: 0, [SUSTAIN]: 1, [SYNC]: 1, [ATTACK_SYNC]: QUARTER, [RELEASE]: 0.001 }
  for (const [tempo, quarterMs] of [[120, 500], [60, 1000]]) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo, values })
    plugin.noteOn(69, 127)
    const [left] = plugin.render(RATE * 2)
    const around = (ms) => peak(left.subarray((ms - 3) * 48, (ms + 3) * 48))
    assert.ok(Math.abs(around(quarterMs / 2) - 0.5) < 0.03, `${tempo} BPM: ${around(quarterMs / 2)} halfway`)
    assert.ok(around(quarterMs + 100) > 0.99, `${tempo} BPM: full after a quarter`)
  }
})
