// End-to-end tests of the packed dist/final-cat-pro.fmx, run with `make test`.
// They run the real wasm in scripts/harness.mjs (random block sizes 1..4096, host
// memory and growth checked on every block). The measured budgets are in
// tests/budgets.rs; these check what only the packed file can show.

import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"

import { loadPlugin, peak } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/final-cat-pro.fmx", import.meta.url))
const RATE = 48000
const id = (params, name) => params.find((p) => p.name === name).id

// Deterministic stereo noise, a little louder in the mid than the side.
function mix(seconds, seed = 1) {
  let state = seed
  const next = () => ((state = (state * 1664525 + 1013904223) >>> 0) / 2 ** 32 - 0.5)
  const n = Math.round(seconds * RATE)
  const left = new Float32Array(n)
  const right = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const m = next() * 0.4
    const s = next() * 0.1
    left[i] = m + s
    right[i] = m - s
  }
  return [left, right]
}

test("exposed buffers stay within the contract's limits", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const counts = [...plugin.exposed.values()].map((b) => b.floatCount)
  assert.ok(plugin.exposed.size <= 16, `${plugin.exposed.size} buffers`)
  assert.ok(counts.reduce((a, b) => a + b, 0) <= 2048, `${counts} floats`)
  for (const name of ["meters", "spectrum", "learned", "target", "eq", "curve"]) assert.ok(plugin.exposed.has(name), name)
  assert.equal(plugin.buffer("spectrum").length, 16)
})

test("a loud mix through every default stays finite, under the ceiling, in random blocks", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  const [l, r] = mix(6)
  const gained = (x) => x.map((v) => v * 4)
  const [a, b] = plugin.render(l.length, gained(l), gained(r)) // throws on any non-finite sample
  // Sample peak can't exceed the true-peak ceiling (−1 dBTP by default).
  assert.ok(Math.max(peak(a), peak(b)) <= 10 ** (-1 / 20) + 1e-6)
  const meters = plugin.buffer("meters")
  assert.ok(meters[5] <= -0.99, `max true peak ${meters[5]} dBTP`)
})

test("the latency readout matches the delay a neutral setting measures", async () => {
  const probe = await loadPlugin(fmx, { sampleRate: RATE })
  const params = probe.params
  const values = {
    [id(params, "Match Depth")]: 0,
    [id(params, "Glue")]: 0,
    [id(params, "Warmth")]: 0,
    [id(params, "Ceiling")]: 0,
    [id(params, "Mono Below")]: 0,
  }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values })
  const impulse = new Float32Array(4800)
  impulse[100] = 0.5
  const [out] = plugin.render(impulse.length, impulse)
  const at = out.reduce((best, v, i) => (Math.abs(v) > Math.abs(out[best]) ? i : best), 0)
  assert.equal(at - 100, plugin.buffer("meters")[11])
  assert.ok(Math.abs(out[at] - 0.5) < 1e-6, `${out[at]}`)
})

test("a saved spectrum comes back through the custom state", async () => {
  const learner = await loadPlugin(fmx, { sampleRate: RATE })
  const [l, r] = mix(20, 3)
  learner.render(l.length, l, r)
  // As the UI saves it: 62 values, then the confidence.
  const values = [...Array.from(learner.buffer("learned"), (v) => v.toFixed(2)), learner.buffer("meters")[12].toFixed(4)]
  const learned = values.join(",")
  const eq = learner.buffer("eq").slice(0, 8)

  const params = learner.params
  const fresh = await loadPlugin(fmx, { sampleRate: RATE, values: { [id(params, "Learn")]: 0 }, state: { learned } })
  fresh.render(4800)
  const restored = fresh.buffer("eq").slice(0, 8)
  for (let i = 0; i < 8; i++) assert.ok(Math.abs(restored[i] - eq[i]) < 0.05, `filter ${i}: ${restored[i]} vs ${eq[i]}`)
  // A malformed state is ignored, not trusted.
  fresh.setState({ learned: "1,2,oops" })
  fresh.render(4800)
})

test("the Genre param lists exactly the genres that ship with a table", () => {
  const spec = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
  const genres = spec.params.find((p) => p.name === "Genre").choices
  const provenance = JSON.parse(readFileSync(new URL("./docs/genre-provenance.json", import.meta.url), "utf8"))
  const shipped = Object.entries(provenance.genres).filter(([, g]) => g.shipped).map(([name]) => name)
  assert.deepEqual(genres, shipped)
})
