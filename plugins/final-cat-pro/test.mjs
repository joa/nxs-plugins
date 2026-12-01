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

test("the block size doesn't change the sound, even while the EQ glides", async () => {
  // The 32-sample control grid counts through block boundaries, so random blocks
  // play bit for bit like blocks of 128. The script learns, changes genre and
  // offsets (the EQ glides), and moves Mono Below and Warmth through 0.
  const probe = await loadPlugin(fmx, { sampleRate: RATE })
  const params = probe.params
  const script = async (blockSize) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, blockSize })
    const [l, r] = mix(1.5, 11)
    const out = []
    const render = () => out.push(...plugin.render(l.length, l, r))
    plugin.play(0)
    render()
    for (const [name, value] of [["Genre", 3], ["Sub", 6], ["Air", -4], ["Mono Below", 0], ["Warmth", 0]]) {
      plugin.set(id(params, name), value)
    }
    render()
    for (const p of params) plugin.set(p.id, p.default)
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

test("a stop forgets what was learned since the save, and plays like a fresh load", async () => {
  // reset() goes back to the saved spectrum (or to nothing), the meters and the EQ
  // glide included: the next play is the offline render, sample for sample.
  const learner = await loadPlugin(fmx, { sampleRate: RATE })
  const [l, r] = mix(10, 13)
  learner.render(l.length, l, r)
  const learned = [...Array.from(learner.buffer("learned"), (v) => v.toFixed(2)), "0.7"].join(",")
  const params = learner.params
  const [a, b] = mix(2, 14)
  const [other, otherR] = dark(mix(3, 15))
  for (const state of [{ learned }, {}]) {
    for (const learn of [0, 1]) {
      const options = { sampleRate: RATE, blockSize: 128, values: { [id(params, "Learn")]: learn }, state }
      const play = (plugin) => {
        plugin.play(0)
        const out = plugin.render(a.length, a, b)
        plugin.stop()
        return out
      }
      const fresh = await loadPlugin(fmx, options)
      const expected = play(fresh)
      const used = await loadPlugin(fmx, options)
      // Another mix (learned while Learn is on), the meters running, then a stop.
      used.play(4)
      used.render(other.length, other, otherR)
      used.stop()
      const again = play(used)
      let worst = 0
      expected.forEach((channel, c) => channel.forEach((v, i) => (worst = Math.max(worst, Math.abs(v - again[c][i])))))
      const what = `${state.learned ? "saved spectrum" : "nothing saved"}, Learn ${learn ? "on" : "off"}`
      assert.equal(worst, 0, `${what}: differs from a fresh load by up to ${worst}`)
      for (const name of ["meters", "eq", "learned"]) {
        assert.deepEqual(Array.from(used.buffer(name)), Array.from(fresh.buffer(name)), `${what}: ${name}`)
      }
    }
  }
})

test("the Genre param lists exactly the genres that ship with a table, then Custom", () => {
  const spec = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
  const choices = spec.params.find((p) => p.name === "Genre").choices
  assert.equal(choices.at(-1), "Custom")
  const genres = choices.slice(0, -1)
  const provenance = JSON.parse(readFileSync(new URL("./docs/genre-provenance.json", import.meta.url), "utf8"))
  const shipped = Object.entries(provenance.genres).filter(([, g]) => g.shipped).map(([name]) => name)
  assert.deepEqual(genres, shipped)
})

// ---------- Custom: a reference track ----------
// The UI measures the user's track with reference.js; these tests load the same file.

await import(new URL("./reference.js", import.meta.url).href)
const { measure } = globalThis.FinalCatReference

test("reference.js measures ltas-1 like the plugin and the genre tables", async () => {
  // fixture_signal() in tools/genre-tables/ltas.py; the Rust analyser checks the same.
  const fixture = readFileSync(new URL("../../crates/dsp/src/ltas-1.fixture", import.meta.url), "utf8")
  const row = (name) => fixture.split("\n").find((l) => l.startsWith(name + " ")).trim().split(/\s+/).slice(1).map(Number)
  const noise = (seed, length) => {
    let s = (Math.imul(seed, 2654435761) + 1) >>> 0
    return Float64Array.from({ length }, () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) >>> 8) / (1 << 24) - 0.5)
  }
  const n = RATE * 6
  const [n1, n2] = [noise(1, n), noise(2, n)]
  const left = new Float32Array(n)
  const right = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const t = i / RATE
    const tone = 0.3 * Math.sin(2 * Math.PI * 997 * t)
    left[i] = n1[i] + tone
    right[i] = 0.5 * n2[i] + tone + 0.2 * Math.sin(2 * Math.PI * 60 * t)
  }
  const result = await measure(left, right, RATE)
  for (const [name, values] of [["mid", result.mid], ["side", result.side]]) {
    const want = row(name)
    values.forEach((v, b) => assert.ok(Math.abs(v - want[b]) < 0.01, `${name} band ${b}: ${v} vs ${want[b]}`))
  }
  assert.equal(await measure(new Float32Array(RATE * 2), new Float32Array(RATE * 2), RATE), null, "silence")
})

// The mix, darkened: a one-pole low-pass at about 1 kHz on both channels.
function dark([left, right]) {
  const k = 1 - Math.exp((-2 * Math.PI * 1000) / RATE)
  const lowPass = (x) => {
    let y = 0
    return x.map((v) => (y += k * (v - y)))
  }
  return [lowPass(left), lowPass(right)]
}

const asState = (result) => [...result.mid, ...result.side].map((v) => v.toFixed(2)).join(",")
const CUSTOM =
  JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8")).params.find((p) => p.name === "Genre").choices.length - 1
const largest = (values) => Math.max(...Array.from(values, Math.abs))

test("Custom without a reference leaves the mix alone", async () => {
  const probe = await loadPlugin(fmx, { sampleRate: RATE })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [id(probe.params, "Genre")]: CUSTOM } })
  const [l, r] = mix(12, 5)
  plugin.render(l.length, l, r)
  assert.ok(largest(plugin.buffer("curve")) < 1e-6, `curve ${largest(plugin.buffer("curve"))} dB`)
  assert.equal(plugin.buffer("meters")[14], 0, "no tracks behind the target")
})

test("Custom matches the reference in the state, and nothing when the mix already is it", async () => {
  const probe = await loadPlugin(fmx, { sampleRate: RATE })
  const genre = id(probe.params, "Genre")
  const [l, r] = mix(20, 7)

  // A bright mix against a dark reference: more bottom, less top.
  const reference = asState(await measure(...dark(mix(20, 8)), RATE))
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [genre]: CUSTOM }, state: { reference } })
  plugin.render(l.length, l, r)
  const [sub, , , air] = plugin.buffer("eq")
  assert.ok(sub > 2 && air < -2, `Sub ${sub} dB, Air ${air} dB`)
  assert.equal(plugin.buffer("meters")[14], 1, "one track behind the target")

  // A Learn-off save puts the learned spectrum next to the reference; the reference
  // stays.
  plugin.setState({ reference, learned: Array.from(plugin.buffer("learned"), (v) => v.toFixed(2)).join(",") })
  plugin.render(4800, l.subarray(0, 4800), r.subarray(0, 4800))
  assert.ok(plugin.buffer("eq")[0] > 2, "still matching the reference")

  // Clearing the reference clears the match.
  plugin.setState({})
  plugin.render(4800)
  assert.ok(largest(plugin.buffer("eq").slice(0, 8)) < 1e-6, "no reference, no EQ")

  // The mix as its own reference: nothing to do.
  const self = asState(await measure(l, r, RATE))
  const same = await loadPlugin(fmx, { sampleRate: RATE, values: { [genre]: CUSTOM }, state: { reference: self } })
  same.render(l.length, l, r)
  assert.ok(largest(same.buffer("curve")) < 0.5, `own reference: EQ up to ${largest(same.buffer("curve"))} dB (limit 0.5)`)
})

test("a mono reference matches the mid only", async () => {
  const probe = await loadPlugin(fmx, { sampleRate: RATE })
  const [m] = dark(mix(20, 9))
  const reference = asState(await measure(m, m, RATE))
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [id(probe.params, "Genre")]: CUSTOM }, state: { reference } })
  const [l, r] = mix(20, 10)
  plugin.render(l.length, l, r)
  const eq = plugin.buffer("eq")
  assert.ok(largest(eq.slice(0, 4)) > 2, `mid ${Array.from(eq.slice(0, 4))}`)
  assert.ok(largest(eq.slice(4, 8)) < 1e-6, `side ${Array.from(eq.slice(4, 8))}`)
})
