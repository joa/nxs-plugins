// End-to-end tests of the packed dist/hot-tin-roof.fmx (make test).
//
// The sequencer's promises, checked on the real wasm:
//
// - Hits land on their sample. A model written here, independently of the Rust,
//   computes every hit (Euclid, swing, push, rolls in closed form, the roll rules)
//   from the song position and the samples per quarter; the onsets found in the
//   audio must match it to ≤ 1 sample, roll endings included, across block sizes,
//   tempo changes and host loops. The model holds no hash: Mutate 0, Chance 100 %,
//   Roll Chance 0 or 100 % (a draw in [0, 1) is always below 1).
// - The same position plays the same samples: in any block size (1, 7, 64, 4096),
//   rendered twice, and after a jump, once the jump's own hits have choked what
//   played before it.
// - The worst case stays inside the CPU budget, and the output under −0.5 dBFS.
//
// The sound claims (Metal's per-hit variation, clicks, aliasing, roll statistics)
// are in tests/proof.rs.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/hot-tin-roof.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const packed = JSON.parse(JSON.parse(readFileSync(fmx, "utf8")).metadata).params
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const RATE = 48000
const LANES = ["Kick", "Snare", "Metal", "Blip"]
const CEILING = 10 ** (-0.5 / 20)

/** Param id by name, from the packed list (it holds the envelope block too). */
const id = (name) => {
  const p = packed.find((p) => p.name === name)
  assert.ok(p, `no param ${name}`)
  return p.id
}
/** { "Param Name": plain } → { id: plain }. */
const byId = (named) => Object.fromEntries(Object.entries(named).map(([n, v]) => [id(n), v]))

// ---------- The model ----------

const RATES = [[1, 2], [1, 4], [1, 8], [1, 3], [1, 6], [1, 12]]
const ROLL_NOTES = [1 / 8, 1 / 12, 1 / 16, 1 / 24, 1 / 32]
const mod = (a, b) => ((a % b) + b) % b

/** Euclid: `hits` spread over `steps`, the first on step 0, turned `rotate` later. */
const euclid = (index, steps, hits, rotate) => (mod(index - rotate, steps) * hits) % steps < hits

/** Hit i of an n-hit roll ending at `end` (quarters), mean gap `gap`, last/first 2^curve. */
function rollTime(end, n, i, gap, curve) {
  if (n < 2 || i + 1 >= n) return end
  const span = (n - 1) * gap
  if (n === 2) return end - span
  const r = Math.exp((curve * Math.LN2) / (n - 2))
  if (Math.abs(r - 1) < 1e-12) return end - (n - 1 - i) * gap
  const total = r ** (n - 1)
  const first = (span * (r - 1)) / (total - 1)
  return end - (first * (total - r ** i)) / (r - 1)
}

/**
 * Every hit of one lane, as samples of the whole render, for each stretch of steady
 * transport (start sample, position, samples per quarter, end sample). A lane's step k
 * sits at k·L + swing + push; a rolling step plays n hits ending on it; a plain hit
 * inside a later roll's span gives way; a roll plays only after the rolling step
 * before it. A hit fires on the first sample at or after its time.
 */
function model(segments, lane) {
  const { steps, hits, rotate = 0, rate = 1, swing = 50, push = 0, rolls = false, repeats = 4, sync = null, rollMs = 14, curve = 0 } = lane
  const out = []
  for (const { sample, position: p0, spq, end } of segments) {
    const frames = end - sample
    const last = p0 + frames / spq
    const [num, den] = RATES[rate]
    const step = num / den
    const pushQ = ((push / 1000) * RATE) / spq
    const gap = sync === null ? ((rollMs / 1000) * RATE) / spq : ROLL_NOTES[sync]
    const n = rolls ? repeats : 1
    const span = (repeats - 1) * gap
    const time = (k) => k * step + (mod(k, 2) === 1 ? (swing / 100 - 0.5) * 2 * step : 0) + pushQ
    const plays = (k) => (lane.pattern ? lane.pattern[mod(k, steps)] > 0 : euclid(mod(k, steps), steps, hits, rotate))
    const from = Math.floor((p0 - span - pushQ) / step) - 2
    const to = Math.floor((last + 2 * span - pushQ) / step) + 4
    let clip = -Infinity
    for (let k = from; k <= to; k++) {
      if (!plays(k)) continue
      const t = time(k)
      if (!rolls) {
        // Plain hits only: nothing rolls, nothing gives way.
      }
      const after = clip
      if (rolls) clip = t
      for (let i = 0; i < n; i++) {
        const at = rollTime(t, n, i, gap, curve)
        if (at <= after) continue
        const offset = Math.ceil((at - p0) * spq - 1e-6)
        if (offset >= 0 && offset < frames) out.push(sample + offset)
      }
    }
  }
  return out.sort((a, b) => a - b)
}

/** The first non-zero sample after at least `quiet` zeros (or at the very start). */
function onsets(left, quiet = 40) {
  const out = []
  let zeros = quiet
  for (let i = 0; i < left.length; i++) {
    if (left[i] !== 0) {
      if (zeros >= quiet) out.push(i)
      zeros = 0
    } else zeros++
  }
  return out
}

/** Renders in chunks, noting each stretch of steady transport. */
function play(plugin, chunks, tempo) {
  const segments = []
  const parts = []
  let sample = 0
  for (const chunk of chunks) {
    if (chunk.tempo) {
      plugin.setTempo(chunk.tempo)
      tempo = chunk.tempo
    }
    segments.push({ sample, position: plugin.position, spq: (RATE * 60) / tempo, end: sample + chunk.frames })
    parts.push(plugin.render(chunk.frames)[0])
    sample += chunk.frames
  }
  return { left: concat(parts), segments }
}

function concat(parts) {
  const out = new Float32Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}

/**
 * Only Blip plays, as a short dry tick that dies to exact zero long before the next
 * hit: Decay 5 ms, Roll Decay 5 % (a roll's hits before the last ring 0.25 ms), the
 * Shape envelope open from the first sample. Everything left to chance is off.
 */
function blipOnly(lane) {
  const values = { Mutate: 0, Attack: 0, "Blip Decay": 0.005, "Blip Roll Decay": 0.05, "Blip Chance": 1 }
  for (const other of ["Kick", "Snare", "Metal"]) values[`${other} Hits`] = 0
  Object.assign(values, {
    "Blip Steps": lane.steps,
    "Blip Hits": lane.hits,
    "Blip Rotate": lane.rotate ?? 0,
    "Blip Rate": lane.rate ?? 1,
    "Blip Swing": lane.swing ?? 50,
    "Blip Push": lane.push ?? 0,
    "Blip Roll Chance": lane.rolls ? 1 : 0,
    "Blip Repeats": lane.repeats ?? 4,
    "Blip Roll Sync": lane.sync === null || lane.sync === undefined ? 0 : 1,
    "Blip Roll Note": lane.sync ?? 2,
    "Blip Roll Rate": lane.rollMs ?? 14,
    "Blip Curve": lane.curve ?? 0,
    "Blip Mode": lane.pattern ? 1 : 0,
  })
  return byId(values)
}

/** Onsets found against the model: same count, each within `tolerance` samples. */
function assertOnsets(left, want, label, tolerance = 1) {
  const got = onsets(left)
  assert.ok(want.length >= 8, `${label}: only ${want.length} hits expected`)
  assert.equal(got.length, want.length, `${label}: ${got.length} onsets, ${want.length} expected`)
  let worst = 0
  for (let i = 0; i < want.length; i++) worst = Math.max(worst, Math.abs(got[i] - want[i]))
  assert.ok(worst <= tolerance, `${label}: an onset ${worst} samples off`)
  return { hits: want.length, worst }
}

const report = []

// ---------- Hits land on their sample ----------

const PLAIN = { steps: 7, hits: 3, rotate: 1, rate: 4, swing: 62, push: 7 }
const FASTEST = { steps: 4, hits: 3, rate: 0, rolls: true, repeats: 16, rollMs: 6 }
const CURVED_UP = { steps: 5, hits: 2, rate: 1, rolls: true, repeats: 6, rollMs: 20, curve: 1 }
const CURVED_DOWN = { steps: 5, hits: 2, rate: 1, rolls: true, repeats: 6, rollMs: 20, curve: -1, swing: 66 }
const SYNCED = { steps: 3, hits: 1, rate: 0, rolls: true, repeats: 5, sync: 2, push: -9 }
// Rolls longer than a step: each reaches back over the step before and plays only
// after it, so the lane runs on as one long roll.
const BACK_TO_BACK = { steps: 1, hits: 1, rate: 2, rolls: true, repeats: 16, sync: 3 }

const CASES = [
  ["plain steps (1/16T, swing 62 %, push +7 ms)", PLAIN, 133],
  ["rolls 16× at 6 ms, the fastest", FASTEST, 120],
  ["rolls 6× at 20 ms, slowing down (Curve +1)", CURVED_UP, 140],
  ["rolls 6× at 20 ms, speeding up (Curve −1), swing 66 %", CURVED_DOWN, 140],
  ["rolls 5× at 1/64, synced, push −9 ms", SYNCED, 150],
  ["back-to-back rolls 16× at 1/96 on 1/32 steps", BACK_TO_BACK, 120],
]

for (const [name, lane, tempo] of CASES) {
  test(`hits land on their computed sample: ${name}`, async () => {
    for (const [blocks, blockSize, seconds] of [["random blocks", null, 4], ["blocks of 4096", 4096, 4], ["blocks of 1", 1, 1.5]]) {
      const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo, values: blipOnly(lane), blockSize })
      plugin.play(0)
      const { left, segments } = play(plugin, [{ frames: RATE * seconds }], tempo)
      const { hits, worst } = assertOnsets(left, model(segments, lane), `${name}, ${blocks}`)
      report.push(`  ${name}, ${blocks}: ${hits} hits, worst ${worst} samples`)
    }
  })
}

test("drawn steps play as drawn: the default pattern, then the user's, Rotate ignored", async () => {
  // The defaults in src/lib.rs and ui.html are one text.
  const lib = readFileSync(new URL("./src/lib.rs", import.meta.url), "utf8")
  const ui = readFileSync(new URL("./ui.html", import.meta.url), "utf8")
  const rust = lib.match(/DRAWN_DEFAULTS: \[&str; LANES\] = \[([^\]]*)\]/)[1].match(/"([^"]*)"/g)
  const js = ui.match(/const DRAWN_DEFAULTS = \[([^\]]*)\]/)[1].match(/"([^"]*)"/g)
  assert.deepEqual(js, rust)
  const blipDefault = JSON.parse(rust[3]).split(" ").map(Number)
  const mine = "2 0 1 0 0 1 1 0 0 0 1 0 2 0 0 1"
  for (const [label, pattern, state] of [["default", blipDefault, undefined], ["the user's", mine.split(" ").map(Number), { blip: mine }]]) {
    const lane = { steps: 16, hits: 3, rotate: 5, rate: 1, pattern }
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 128, values: blipOnly(lane), state })
    plugin.play(0)
    const { left, segments } = play(plugin, [{ frames: RATE * 4 }], 128)
    const { hits, worst } = assertOnsets(left, model(segments, lane), `${label} drawn steps`)
    report.push(`  ${label} drawn steps: ${hits} hits, worst ${worst} samples`)
  }
})

test("hits land on their computed sample across a tempo change (120 → 97 BPM, mid-roll)", async () => {
  for (const lane of [PLAIN, FASTEST, CURVED_UP, BACK_TO_BACK]) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, values: blipOnly(lane) })
    plugin.play(0)
    const { left, segments } = play(plugin, [{ frames: 77777 }, { frames: 150000, tempo: 97 }], 120)
    const { hits, worst } = assertOnsets(left, model(segments, lane), "tempo change")
    report.push(`  tempo change: ${hits} hits, worst ${worst} samples`)
  }
})

test("hits land on their computed sample across host loops, the loop end between samples", async () => {
  // At 133 BPM a quarter is 21654.1… samples, so neither end of the loop falls on a
  // sample; the host cuts the block on the sample at or after the end (as Studio
  // was measured to do), then starts again at the loop start.
  for (const lane of [PLAIN, FASTEST, SYNCED]) {
    const tempo = 133
    const spq = (RATE * 60) / tempo
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo, values: blipOnly(lane) })
    plugin.setLoop(2.5, 6.5)
    plugin.play(1.0)
    const parts = []
    const segments = []
    let offset = 0
    for (let pass = 0; pass < 4; pass++) {
      const frames = Math.ceil((6.5 - plugin.position) * spq - 1e-9)
      const { left, segments: s } = play(plugin, [{ frames }], tempo)
      for (const seg of s) segments.push({ ...seg, sample: seg.sample + offset, end: seg.end + offset })
      parts.push(left)
      offset += left.length
    }
    const { hits, worst } = assertOnsets(concat(parts), model(segments, lane), "loop")
    report.push(`  loop 2.5–6.5 q, 4 passes: ${hits} hits, worst ${worst} samples`)
  }
})

test("timing report", () => {
  mkdirSync(budgets, { recursive: true })
  const title = "Hot Tin Roof timing: onsets against the model (budget 1 sample)"
  writeFileSync(`${budgets}hot-tin-roof-timing.txt`, [title, ...report].join("\n") + "\n")
})

// ---------- The same position plays the same samples ----------

/** Busy settings: every lane rolling at times, Mutate, Vary, all four voices. */
const BUSY = byId({
  Mutate: 0.6, Seed: 42,
  "Kick Roll Chance": 0.3, "Snare Roll Chance": 0.5, "Snare Repeats": 9, "Snare Roll Rate": 6,
  "Metal Roll Chance": 0.4, "Metal Vary": 1, "Metal Material": 2, "Metal Curve": -0.7,
  "Blip Roll Chance": 0.5, "Blip Roll Sync": 1, "Blip Roll Note": 3, "Blip Repeats": 12, "Blip Hits": 7,
  "Snare Swing": 60, "Metal Push": -12,
})

const same = (a, b) => a.length === b.length && Buffer.compare(Buffer.from(a.buffer), Buffer.from(b.buffer)) === 0

test("any block size plays the same samples (1, 7, 64, 4096)", async () => {
  for (const [name, values] of [["defaults", {}], ["busy", BUSY]]) {
    const render = async (blockSize) => {
      const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 170, values, blockSize })
      plugin.play(0)
      return plugin.render(RATE * 3)[0]
    }
    const reference = await render(4096)
    assert.ok(peak(reference) > 0.05)
    for (const size of [1, 7, 64]) assert.ok(same(await render(size), reference), `${name}: block ${size} differs from 4096`)
  }
})

test("a position rendered twice plays the same samples (with stop, as a render starts)", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 170, values: BUSY })
  const take = (at) => {
    plugin.stop() // the host calls reset(): a render starts with one
    plugin.play(at)
    return plugin.render(RATE * 2)[0]
  }
  assert.ok(same(take(0), take(0)), "from the song start")
  assert.ok(same(take(37.3), take(37.3)), "from 37.3 q")
})

test("after a jump the plugin plays what running straight through plays", async () => {
  // Straight through from 0, against a jump (reset, then play) to `at`. Hits from
  // before the jump aren't reconstructed (Phase 0 §6), so the two agree once each
  // lane's first hit after the jump has choked its older voice and that voice has
  // faded (4 ms). Jumps land between steps, on a step, and inside a roll.
  const tempo = 160
  const spq = (RATE * 60) / tempo
  const lines = []
  // At 160 BPM a quarter is 18000 samples, so each jump target is a whole sample.
  for (const at of [16, 37.3, 50.125, 63.9]) {
    const frames = 8 * spq
    const through = await loadPlugin(fmx, { sampleRate: RATE, tempo, values: BUSY })
    through.play(0)
    through.render(at * spq)
    const [a] = through.render(frames)
    const jumped = await loadPlugin(fmx, { sampleRate: RATE, tempo, values: BUSY })
    jumped.play(at)
    const [b] = jumped.render(frames)
    // Where they first agree for good.
    let differs = -1
    for (let i = frames - 1; i >= 0; i--) {
      if (a[i] !== b[i]) {
        differs = i
        break
      }
    }
    const settled = differs + 1
    lines.push(`  jump to ${at} q: bit-identical from ${(settled / spq).toFixed(3)} q after the jump`)
    // Budget: within one bar (4 q). Measured 0.5–2.9 q: the sparsest busy lane
    // (Kick, 4 hits in 16) takes up to a beat and a half to hit again.
    assert.ok(settled <= 4 * spq, lines.at(-1))
  }
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}hot-tin-roof-jumps.txt`, ["Hot Tin Roof jumps (busy settings, 160 BPM)", ...lines].join("\n") + "\n")
})

// ---------- Notes, silence, buffers ----------

test("stopped: silence; fill keys audition their lane once; other keys do nothing", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  assert.equal(peak(plugin.render(RATE)[0]), 0, "no steps while stopped")
  for (const key of [36, 38, 42, 46]) {
    const one = await loadPlugin(fmx, { sampleRate: RATE })
    one.noteOn(key, 120)
    assert.ok(peak(one.render(RATE / 2)[0]) > 0.01, `key ${key}`)
  }
  const other = await loadPlugin(fmx, { sampleRate: RATE })
  other.noteOn(60, 120)
  assert.equal(peak(other.render(RATE / 2)[0]), 0)
})

test("a held fill key makes its lane roll on every step, and never goes silent", async () => {
  // Snare only, 1/16 steps, a long roll (16× at 14 ms is longer than a step at
  // 174 BPM): the rolls run on as one.
  const values = byId({ "Kick Hits": 0, "Metal Hits": 0, "Blip Hits": 0, "Snare Repeats": 16, Mutate: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 174, values })
  plugin.play(0)
  plugin.render(RATE)
  plugin.noteOn(38, 127)
  const [held] = plugin.render(RATE * 2)
  // RMS in every 50 ms window stays up: a steady roll, no gaps.
  for (let i = 0; i + 2400 <= held.length; i += 2400) {
    const w = held.subarray(i, i + 2400)
    assert.ok(peak(w) > 0.02, `silent at ${(i / RATE).toFixed(2)} s`)
  }
  plugin.noteOff(38)
})

test("mute keys silence a lane while held", async () => {
  const values = byId({ "Snare Hits": 0, "Metal Hits": 0, "Blip Hits": 0, Mutate: 0 })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, values })
  plugin.play(0)
  assert.ok(peak(plugin.render(RATE)[0]) > 0.05)
  plugin.noteOn(48, 100)
  plugin.render(RATE) // the kick sounding at the press rings out
  assert.equal(peak(plugin.render(RATE)[0]), 0, "muted")
  plugin.noteOff(48)
  assert.ok(peak(plugin.render(RATE)[0]) > 0.05, "back")
})

test("a roll shows on the Tune and Decay knobs while it plays", async () => {
  // Snare alone, every hit rolling with Roll Pitch +7 and Roll Decay 30 %: while a
  // roll's hits sound, the modulation buffer names Snare Tune and Snare Decay with
  // the values the hit plays at (the knob draws an arc from its setting to there).
  const values = byId({
    "Kick Hits": 0, "Metal Hits": 0, "Blip Hits": 0, Mutate: 0,
    "Snare Roll Chance": 1, "Snare Repeats": 8, "Snare Roll Rate": 25, "Snare Roll Pitch": 7, "Snare Roll Decay": 0.3,
  })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, values, blockSize: 128 })
  plugin.play(0)
  const seen = []
  for (let i = 0; i < RATE / 128; i++) {
    plugin.render(128)
    const m = plugin.buffer("modulation")
    if (m[4] === id("Snare Tune")) seen.push([m[5], m[6], m[7]])
  }
  assert.ok(seen.length > 10, "the snare's slot never showed")
  assert.ok(seen.some(([tune]) => tune > 1), "Tune never moved up with Roll Pitch")
  assert.ok(seen.every(([, decayId]) => decayId === id("Snare Decay")))
  assert.ok(seen.some(([, , decay]) => decay < 0.18 * 0.5), "Decay never shortened with Roll Decay")
})

test("buffers in silence: no playhead, no modulation, an empty Shape view", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.render(RATE / 4)
  const lanes = plugin.buffer("lanes")
  assert.equal(lanes.length, 146)
  assert.equal(lanes[0], 0, "not playing")
  for (let lane = 0; lane < 4; lane++) assert.equal(lanes[2 + lane * 36], -1, `lane ${lane} playhead`)
  // [id, plain] pairs: id −1 marks an empty slot.
  assert.ok(plugin.buffer("modulation").every((x, i) => (i % 2 === 0 ? x === -1 : x === 0)))
  assert.ok(plugin.buffer("env-10").every((x) => x === 0))
})

// ---------- Presets ----------

test("presets name only real params, in range, the first is the defaults, and none moves Preset", () => {
  assert.equal(manifest.presets.length, packed.find((p) => p.name === "Preset").choices.length)
  for (const [i, preset] of manifest.presets.entries()) {
    assert.equal(preset.name, packed.find((p) => p.name === "Preset").choices[i])
    assert.ok(!("Preset" in preset.values), preset.name)
    for (const [name, value] of Object.entries(preset.values)) {
      const p = packed.find((p) => p.name === name)
      assert.ok(p, `${preset.name}: no param ${name}`)
      assert.ok(value >= p.min && value <= p.max, `${preset.name}: ${name} ${value}`)
    }
  }
  const first = manifest.presets[0]
  for (const [name, value] of Object.entries(first.values)) {
    assert.equal(value, packed.find((p) => p.name === name).default, `default of ${name}`)
  }
})

test("every preset plays 8 bars without a fault, under −0.5 dBFS, at 44.1 and 48 kHz", async () => {
  const lines = []
  for (const rate of [44100, 48000]) {
    for (const preset of manifest.presets) {
      const plugin = await loadPlugin(fmx, { sampleRate: rate, tempo: 172, values: byId(preset.values) })
      plugin.play(0)
      const [l] = plugin.render(Math.round((rate * 60 * 32) / 172)) // throws on any non-finite sample
      const p = peak(l)
      lines.push(`  ${preset.name} at ${rate} Hz: peak ${(20 * Math.log10(p)).toFixed(1)} dBFS`)
      assert.ok(p > 0.05 && p <= CEILING, lines.at(-1))
    }
  }
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}hot-tin-roof-presets.txt`, ["Hot Tin Roof presets, 8 bars at 172 BPM", ...lines].join("\n") + "\n")
})

// ---------- CPU and the ceiling ----------

/**
 * The worst case (Phase 0 §6): all four lanes with every step on 1/32 notes rolling
 * 16× at 6 ms, Level +6 dB everywhere, the longest decays, the Metal with the most
 * modes, Vary and Mutate at 100 % with Bar 1, so the decision cache misses every bar.
 */
const WORST = (() => {
  const v = { Mutate: 1, Bar: 1, Level: 6, "Metal Material": 2, "Metal Vary": 1 }
  for (const lane of LANES) {
    Object.assign(v, {
      [`${lane} Steps`]: 32, [`${lane} Hits`]: 32, [`${lane} Rate`]: 2, [`${lane} Roll Chance`]: 1,
      [`${lane} Repeats`]: 16, [`${lane} Roll Rate`]: 6, [`${lane} Level`]: 6,
      [`${lane} Decay`]: packed.find((p) => p.name === `${lane} Decay`).max,
    })
  }
  return byId(v)
})()

test("the worst case stays under −0.5 dBFS", async () => {
  for (const blockSize of [null, 1]) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 180, values: WORST, blockSize })
    plugin.play(0)
    const [l, r] = plugin.render(RATE * (blockSize ? 2 : 8))
    assert.ok(peak(l) <= CEILING && peak(r) <= CEILING, `peak ${20 * Math.log10(peak(l))} dBFS`)
    assert.ok(peak(l) > 0.5, "the worst case does reach the ceiling")
  }
})

/**
 * Budget, set in Phase 0 before measuring, as a share of real time at 48 kHz for the
 * wasm in Node's V8: ≤ 4 % at block 4096 and ≤ 15 % at block 1, worst case at 180 BPM.
 * Params are written once and the transport every block, so the plugin is timed, not
 * this test's JavaScript.
 */
const BUDGET = { 4096: 4, 1: 15 }

async function bareInstance(values, tempo) {
  const file = JSON.parse(readFileSync(fmx, "utf8"))
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (k, l, d) => d }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(file.wasm, "base64")), { env })
  const dsp = instance.exports
  const spq = (RATE * 60) / tempo
  let position = 0
  let first = true
  const write = (frames) => {
    const view = new DataView(dsp.memory.buffer)
    if (first) {
      for (const p of packed) view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), values[p.id] ?? p.default, true)
      first = false
    }
    view.setFloat64(66048, tempo, true)
    view.setFloat64(66056, position, true)
    view.setFloat64(66072, spq, true)
    view.setInt32(66104, 1, true)
    position += frames / spq
  }
  write(0)
  dsp.init(RATE)
  const page = dsp.memory.grow(1) * 65536
  return { dsp, write, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

function cpuPercent({ dsp, write, buffers }, block, seconds) {
  const blocks = Math.ceil((seconds * RATE) / block)
  const start = performance.now()
  for (let i = 0; i < blocks; i++) {
    write(block)
    dsp.process(...buffers, block)
  }
  return ((performance.now() - start) / 1000 / ((blocks * block) / RATE)) * 100
}

test("CPU: the worst case stays under budget at block sizes 1 and 4096", async () => {
  const lines = []
  const failures = []
  for (const [name, values, tempo] of [["defaults", {}, 170], ["worst case", WORST, 180]]) {
    lines.push(`  ${name}, ${tempo} BPM`)
    for (const block of [4096, 128, 1]) {
      const plugin = await bareInstance(values, tempo)
      cpuPercent(plugin, block, 0.5) // warm up the JIT
      const measured = Math.min(...[0, 1, 2].map(() => cpuPercent(plugin, block, 1.5)))
      const budget = BUDGET[block]
      if (budget === undefined) {
        lines.push(`    block ${block} (Studio's): ${measured.toFixed(2)} %`)
        continue
      }
      const limit = cpuLimit(budget)
      lines.push(`    block ${block}: ${measured.toFixed(2)} % (budget ${budget} %, limit here ${limit} %)`)
      if (!(measured < limit)) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
  }
  const title = "Hot Tin Roof CPU (wasm in Node V8, % of real time at 48 kHz)"
  reportCpu(title, lines)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}hot-tin-roof-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})
