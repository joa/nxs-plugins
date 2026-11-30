// End-to-end tests of the packed dist/boots-and-cats-machine.fmx (make test).
//
// The sequencer's promise is checked on the real wasm, by ear's proxy: render with the
// transport playing, find where each drum hit starts in the audio, and compare with
// the sample computed here, independently, from the song position and the samples
// per quarter (first sample at or after the step: ceil). Across random block sizes,
// blocks of 1 and 4096, a loop jump and a tempo change. The sound budgets are in
// tests/sound.rs; the CPU budget is here.

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/boots-and-cats-machine.fmx", import.meta.url))
const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
const budgets = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
const RATE = 48000
const id = (name) => {
  const p = manifest.params.find((p) => p.name === name)
  assert.ok(p, `no param ${name}`)
  return p.id
}
const steps = (lane, on) => Object.fromEntries(Array.from({ length: 16 }, (_, i) => [id(`${lane} ${i + 1}`), on.includes(i) ? 1 : 0]))

/**
 * Machine ends, short decays, no sends: every hit dies to exact silence well before
 * the next, so a hit's first sample is the first non-zero one after silence.
 * Kicks on the beat, snares on swung sixteenths, hats in between.
 */
const DRY = {
  [id("Boots Morph")]: 1, [id("And Morph")]: 1, [id("Cats Morph")]: 1,
  [id("Boots Boom")]: 0.05, [id("Boots Drive")]: 0, [id("Boots Rumble")]: 0,
  [id("And Decay")]: 0.02, [id("Cats Decay")]: 0.05, [id("Cats Room")]: 0,
  [id("Swing")]: 60,
  ...steps("Boots", [0, 4, 8, 12]), ...steps("And", [2, 6, 10, 14]), ...steps("Cats", [1, 5, 9, 13]),
}
const ACTIVE = new Set([0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14])

/** Song time of the k-th sixteenth with swing (as the brief and clock.rs define it). */
const stepTime = (k, swing) => k * 0.25 + (((k % 2) + 2) % 2 === 1 ? (swing - 0.5) * 0.5 : 0)

/**
 * Expected onsets: for each stretch of steady transport (start sample, start position,
 * samples per quarter, end sample), every active step inside it lands on
 * start + ceil((t − position)·spq).
 */
function expectedOnsets(segments, swing) {
  const out = []
  for (const { sample, position, spq, end } of segments) {
    const last = position + (end - sample) / spq
    for (let k = Math.floor(position * 4) - 1; k <= Math.ceil(last * 4) + 1; k++) {
      if (!ACTIVE.has(((k % 16) + 16) % 16)) continue
      const n = sample + Math.ceil((stepTime(k, swing) - position) * spq - 1e-6)
      if (n >= sample && n < end) out.push(n)
    }
  }
  return out.sort((a, b) => a - b)
}

/** First non-zero sample after at least 100 zeros (or at the very start). */
function onsets(left) {
  const out = []
  let zeros = 100
  for (let i = 0; i < left.length; i++) {
    if (left[i] !== 0) {
      if (zeros >= 100) out.push(i)
      zeros = 0
    } else zeros++
  }
  return out
}

/** Renders in chunks, noting each stretch of steady transport. */
function play(plugin, chunks) {
  const segments = []
  const parts = []
  let sample = 0
  for (const { frames, tempo, seek } of chunks) {
    if (tempo) plugin.setTempo(tempo)
    if (seek !== undefined) plugin.seek(seek)
    const spq = (RATE * 60) / (tempo ?? play.tempo)
    if (tempo) play.tempo = tempo
    segments.push({ sample, position: plugin.position, spq, end: sample + frames })
    parts.push(plugin.render(frames)[0])
    sample += frames
  }
  const left = new Float32Array(sample)
  let at = 0
  for (const p of parts) {
    left.set(p, at)
    at += p.length
  }
  return { left, segments }
}

for (const [name, blockSize] of [["random block sizes", null], ["blocks of 4096", 4096], ["blocks of 1", 1]]) {
  test(`steps land on their computed sample: ${name}, 133 BPM`, async () => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 133, values: DRY, blockSize })
    play.tempo = 133
    plugin.play(0)
    const seconds = blockSize === 1 ? 1.5 : 4
    const { left, segments } = play(plugin, [{ frames: RATE * seconds }])
    const want = expectedOnsets(segments, 0.6)
    assert.ok(want.length >= 8)
    assert.deepEqual(onsets(left), want)
  })
}

test("steps land on their computed sample at the Mouth end too (the default sound)", async () => {
  // Short mouth sounds: a 65 ms puff, a 38 ms "ts", a 43 ms "sh" (all end in exact zero).
  const mouth = { ...DRY, [id("Boots Morph")]: 0, [id("And Morph")]: 0, [id("Cats Morph")]: 0, [id("Boots Boom")]: 0.2 }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 133, values: mouth })
  play.tempo = 133
  plugin.play(0)
  const { left, segments } = play(plugin, [{ frames: RATE * 4 }])
  assert.deepEqual(onsets(left), expectedOnsets(segments, 0.6))
})

test("steps land on their computed sample across a tempo change (120 → 97 BPM)", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, values: DRY })
  play.tempo = 120
  plugin.play(0)
  const { left, segments } = play(plugin, [{ frames: 77777 }, { frames: 150000, tempo: 97 }])
  assert.deepEqual(onsets(left), expectedOnsets(segments, 0.6))
})

test("steps land on their computed sample across loop jumps (loop of one bar from beat 2.5)", async () => {
  // A loop from 2.5 to 6.5 quarters: its start is on the swung second sixteenth of a
  // pair; the jump comes at a block boundary, as the host makes it.
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, tempo: 120, values: DRY })
  play.tempo = 120
  const spq = RATE / 2
  plugin.setLoop(2.5, 6.5)
  plugin.play(1.0)
  const chunks = [{ frames: Math.ceil((6.5 - 1.0) * spq) }]
  const { left: first, segments: s1 } = play(plugin, chunks)
  // The harness wrapped at the end of that chunk; play two more passes.
  const passes = [first]
  const segments = [...s1]
  let offset = first.length
  for (let pass = 0; pass < 2; pass++) {
    const frames = Math.ceil((6.5 - plugin.position) * spq)
    const { left, segments: s } = play(plugin, [{ frames }])
    for (const seg of s) segments.push({ ...seg, sample: seg.sample + offset, end: seg.end + offset })
    passes.push(left)
    offset += left.length
  }
  const left = new Float32Array(offset)
  let at = 0
  for (const p of passes) {
    left.set(p, at)
    at += p.length
  }
  const want = expectedOnsets(segments, 0.6)
  // Each pass replays the loop's steps: the step at the loop start fires again.
  assert.ok(want.length >= 3 * 4, `${want.length} onsets`)
  assert.deepEqual(onsets(left), want)
})

test("silence while stopped, and stop silences what plays", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { ...DRY, [id("Boots Rumble")]: 1, [id("Cats Room")]: 1 } })
  assert.equal(peak(plugin.render(RATE)[0]), 0, "stopped: no steps")
  plugin.play(0)
  assert.ok(peak(plugin.render(RATE / 2)[0]) > 0.1)
  plugin.stop() // the host calls reset()
  const [l, r] = plugin.render(RATE)
  assert.equal(peak(l) + peak(r), 0)
  assert.equal(plugin.buffer("club")[3], -1, "no playhead while stopped")
})

test("MIDI C1 / D1 / F#1 / A#1 play Boots, Cats and the closed and open And", async () => {
  for (const [key, lane] of [[36, "Boots"], [38, "Cats"], [42, "And"], [46, "And"]]) {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: DRY })
    plugin.noteOn(key, 100)
    const [left] = plugin.render(RATE / 4)
    assert.notEqual(left[0], 0, `${lane} (key ${key}) starts at block start`)
  }
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: DRY })
  plugin.noteOn(60, 100)
  assert.equal(peak(plugin.render(RATE / 4)[0]), 0, "other keys are silent")
})

test("the club buffer: a kick stomps, then everything settles to zero", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: DRY })
  plugin.noteOn(36, 127)
  plugin.render(256)
  assert.ok(plugin.buffer("club")[0] > 0.9, "stomp")
  plugin.render(RATE)
  const club = plugin.buffer("club")
  assert.deepEqual([...club.slice(0, 4)], [0, 0, 0, -1])
  assert.deepEqual([...plugin.buffer("modulation")], [-1, 0])
  assert.ok(plugin.buffer("env-20").every((x) => x === 0), "the Shape view is empty in silence")
})

test("presets name only real params, with values in range, and the default is the first", () => {
  for (const preset of manifest.presets) {
    for (const [name, value] of Object.entries(preset.values)) {
      const p = manifest.params.find((p) => p.name === name)
      assert.ok(p, `${preset.name}: no param ${name}`)
      assert.ok(value >= p.min && value <= p.max, `${preset.name}: ${name} ${value}`)
    }
  }
  const first = manifest.presets[0]
  for (const p of manifest.params) {
    if (p.name in first.values) assert.equal(first.values[p.name], p.default, `default of ${p.name}`)
  }
  assert.deepEqual(manifest.presets.map((p) => p.name).slice(0, 2), ["Boots and Cats", "Four to the Floor"])
})

test("every preset plays for 4 bars with no fault, at 44.1 and 48 kHz", async () => {
  for (const rate of [44100, 48000]) {
    for (const preset of manifest.presets) {
      const values = Object.fromEntries(Object.entries(preset.values).map(([n, v]) => [id(n), v]))
      const plugin = await loadPlugin(fmx, { sampleRate: rate, tempo: 128, values })
      plugin.play(0)
      const [l, r] = plugin.render(Math.round(rate * 7.5)) // throws on any non-finite sample
      assert.ok(peak(l) > 0.05 && peak(l) <= 1.5 && peak(r) <= 1.5, `${preset.name}: peak ${peak(l)}`)
    }
  }
})

test("both ends of every drum peak at its level in the mix (±1.5 dB) at velocity 127", async () => {
  // Targets: kick −3 dBFS, snare −6, closed hat −12, so a full kit at its loudest
  // leaves headroom before the master.
  const db = (x) => 20 * Math.log10(x)
  const lines = []
  for (const [key, name, morphId, target] of [[36, "kick", id("Boots Morph"), -3], [38, "snare", id("Cats Morph"), -6], [42, "closed hat", id("And Morph"), -12]]) {
    for (const morph of [0, 1]) {
      const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { [morphId]: morph, [id("Boots Drive")]: 0, [id("Boots Rumble")]: 0, [id("Cats Room")]: 0 } })
      plugin.noteOn(key, 127)
      const level = db(peak(plugin.render(RATE / 5)[0]))
      lines.push(`${name} ${morph ? "machine" : "mouth"} ${level.toFixed(1)} dBFS (target ${target})`)
      assert.ok(Math.abs(level - target) < 1.5, lines.at(-1))
    }
  }
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}boots-and-cats-levels.txt`, ["Boots & Cats levels (peak at velocity 127, ±1.5 dB)", ...lines.map((l) => `  ${l}`)].join("\n") + "\n")
})

test("Saturate keeps the loudness (RMS within ±3 dB of 0 dB) while it squashes the peaks", async () => {
  // Makeup is 1/√drive: loudness stays put and the crest factor falls as it drives.
  const four = Object.fromEntries(Object.entries(manifest.presets[1].values).map(([n, v]) => [id(n), v]))
  const rmsDb = (x) => 10 * Math.log10(x.reduce((s, v) => s + v * v, 0) / x.length)
  const render = async (saturate) => {
    const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { ...four, [id("Saturate")]: saturate } })
    plugin.play(0)
    const [l] = plugin.render(RATE * 2)
    return [rmsDb(l), 20 * Math.log10(peak(l))]
  }
  const [base] = await render(0)
  const lines = []
  for (const saturate of [0, 6, 12, 24]) {
    const [r, p] = await render(saturate)
    lines.push(`  Saturate ${saturate} dB: RMS ${(r - base).toFixed(1)} dB re 0 dB, peak ${p.toFixed(1)} dBFS`)
    assert.ok(Math.abs(r - base) < 3, lines.at(-1))
  }
  // Rumble at full send on a long kick stays under full scale.
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: { ...four, [id("Boots Rumble")]: 1, [id("Boots Boom")]: 2 } })
  plugin.play(0)
  const [l] = plugin.render(RATE * 4)
  lines.push(`  Rumble 100 %, Boom 2 s, Saturate 0: peak ${(20 * Math.log10(peak(l))).toFixed(1)} dBFS (limit 0 dBFS)`)
  assert.ok(peak(l) < 1, lines.at(-1))
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}boots-and-cats-saturate.txt`, ["Boots & Cats Saturate (Four to the Floor)", ...lines].join("\n") + "\n")
})

// ---------- CPU ----------

/**
 * Budget, set before measuring, as a share of real time at 48 kHz for the wasm in
 * Node's V8: the worst case (every step an accent at 174 BPM, every drum half mouth
 * and half machine so both ends run, a 9 s open hat, Rumble, Room, Drive and
 * Saturate all up) under 5 % at block 4096 and 15 % at block 1.
 */
const CEILING = { 4096: 5, 1: 15 }

async function bareInstance(values, tempo) {
  const file = JSON.parse(readFileSync(fmx, "utf8"))
  const { params } = JSON.parse(file.metadata)
  const env = { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (k, l, d) => d }
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(file.wasm, "base64")), { env })
  const dsp = instance.exports
  const spq = (RATE * 60) / tempo
  let position = 0
  const write = (frames) => {
    const view = new DataView(dsp.memory.buffer)
    for (const p of params) view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), values[p.id] ?? p.default, true)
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
  const all = {}
  for (const lane of ["Boots", "And", "Cats"]) for (let i = 1; i <= 16; i++) all[id(`${lane} ${i}`)] = 2
  const worst = {
    ...all, [id("Boots Morph")]: 0.5, [id("And Morph")]: 0.5, [id("Cats Morph")]: 0.5,
    [id("And Open")]: 1, [id("And Decay")]: 1, [id("Boots Boom")]: 2, [id("Cats Decay")]: 1,
    [id("Boots Rumble")]: 1, [id("Cats Room")]: 1, [id("Boots Drive")]: 1, [id("Saturate")]: 12,
  }
  const cases = [["the default pattern (Boots and Cats, mouth)", {}, 120], ["worst case", worst, 174]]
  const lines = []
  const failures = []
  for (const [name, values, tempo] of cases) {
    lines.push(`  ${name}, ${tempo} BPM`)
    for (const block of [4096, 1]) {
      const plugin = await bareInstance(values, tempo)
      cpuPercent(plugin, block, 0.5) // warm up the JIT
      const measured = Math.min(...[0, 1, 2].map(() => cpuPercent(plugin, block, 1.5)))
      const limit = cpuLimit(CEILING[block])
      lines.push(`    block ${block}: ${measured.toFixed(2)} % (budget ${CEILING[block]} %, limit here ${limit} %)`)
      if (!(measured < limit)) failures.push(`${name}, block ${block}: ${measured.toFixed(2)} %`)
    }
  }
  const title = "Boots & Cats Machine CPU (wasm in Node V8, % of real time at 48 kHz)"
  reportCpu(title, lines)
  mkdirSync(budgets, { recursive: true })
  writeFileSync(`${budgets}boots-and-cats-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})
