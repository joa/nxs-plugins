// End-to-end tests of the packed dist/astrocat.fmx (the real wasm), run by `make test`.
// The sound itself is proved natively in tests/*.rs; here: the host contract, the
// buffers in silence, and the worst-case CPU budget (design §4).

import assert from "node:assert/strict"
import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { test } from "node:test"
import { fileURLToPath } from "node:url"
import { gunzipSync } from "node:zlib"

import { cpuLimit, loadPlugin, peak, reportCpu } from "../../scripts/harness.mjs"

const fmx = fileURLToPath(new URL("../../dist/astrocat.fmx", import.meta.url))
const RATE = 48000
const file = JSON.parse(readFileSync(fmx, "utf8"))
const params = JSON.parse(file.metadata).params
const id = (name) => {
  const p = params.find((p) => p.name === name)
  if (!p) throw new Error(`no param ${name}`)
  return p.id
}
/** Plain values by param name → by id. */
const byId = (named) => Object.fromEntries(Object.entries(named).map(([n, v]) => [id(n), v]))

test("a note sounds, in stereo, and releases to silence", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: byId({ Release: 0.2 }) })
  assert.ok(plugin.instrument)
  plugin.noteOn(60, 100)
  const [l, r] = plugin.render(RATE)
  assert.ok(peak(l) > 0.01 && peak(r) > 0.01, "silent")
  assert.notDeepEqual(l, r, "the particles are panned")
  plugin.noteOff(60)
  const [tail] = plugin.render(RATE)
  assert.equal(peak(tail.subarray(RATE / 2)), 0)
})

test("in silence every buffer is all zeros and stays put", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE })
  plugin.noteOn(60, 100)
  plugin.render(RATE / 2)
  plugin.reset()
  plugin.render(4096)
  const names = [...plugin.exposed.keys()]
  assert.deepEqual(names.sort(), ["env-22", "env-83", "lfo-91", "modulation", "particles", "planets"])
  const before = names.map((n) => [...plugin.buffer(n)])
  // Particles, envelopes and the LFO are empty, the modulation slot is empty (id −1),
  // and the planets keep their places, standing still.
  for (const [i, n] of names.entries()) {
    if (n === "modulation") assert.deepEqual(before[i], [-1, 0, -1, 0])
    else if (n !== "planets") assert.ok(before[i].every((x) => x === 0), `${n} not zero in silence`)
  }
  plugin.render(RATE)
  assert.deepEqual(names.map((n) => [...plugin.buffer(n)]), before)
  const floats = names.reduce((sum, n) => sum + plugin.exposed.get(n).floatCount, 0)
  assert.ok(floats <= 2048, `${floats} floats exposed`)
})

// ── Vary and the orbits follow the song, live as in a render ─────────────────────

test("a note at bar 3 sounds the same played through from bar 1 or started at bar 3", async () => {
  // Vary on, planets orbiting: both depend on the song position. Quarter 8 is the start
  // of bar 3 at 120 BPM, 4 s in.
  const values = byId({ Vary: 1, Orbits: 3, Release: 0.2 })
  const through = await loadPlugin(fmx, { sampleRate: RATE, values })
  through.play(0)
  through.render(RATE * 4)
  through.noteOn(60, 100)
  const [a] = through.render(RATE)

  const started = await loadPlugin(fmx, { sampleRate: RATE, values })
  started.play(8)
  started.noteOn(60, 100) // on the very first block of playback
  const [b] = started.render(RATE)

  let worst = 0
  for (let i = 0; i < a.length; i++) worst = Math.max(worst, Math.abs(a[i] - b[i]))
  assert.ok(peak(a) > 0.01, "silent")
  assert.ok(worst < 1e-4, `the two takes differ by ${worst}`)

  // And Vary does vary: the same note in bar 4 is another cloud.
  const later = await loadPlugin(fmx, { sampleRate: RATE, values })
  later.play(12)
  later.noteOn(60, 100)
  const [c] = later.render(RATE)
  let apart = 0
  for (let i = 0; i < a.length; i++) apart = Math.max(apart, Math.abs(a[i] - c[i]))
  assert.ok(apart > 0.01, "bar 4 plays the same cloud as bar 3")
})

// ── The UI draws a particle where the DSP pans it ────────────────────────────────

test("the UI's camera (astrocat.js) pans a particle where the DSP is heard to", async () => {
  globalThis.window = globalThis.window ?? globalThis
  await import(new URL("./astrocat.js", import.meta.url).href)
  const { pan } = globalThis.Astrocat
  // One particle on a circular orbit in the plane (as tests/proof.rs).
  const gm = 0.8, r = 0.6, eps = 0.08
  const circular = Math.sqrt((gm * r * r) / Math.pow(r * r + eps * eps, 1.5))
  const values = byId({
    Mode: 0, Count: 1, Life: 20, Contour: 0, Speed: circular, Gravity: gm, Spin: 1, Spread: 0, Pattern: 1,
    Tilt: 0, Radius: r, "Wave Min": 0, "Wave Max": 0, "Pitch Spread": 0, Scale: 0, Doppler: 0, Space: 1,
    Sustain: 1, Orbits: 0, ...Object.fromEntries([1, 2, 3, 4, 5].map((p) => [`P${p} Type`, 0])),
  })
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values, blockSize: 1024 })
  plugin.noteOn(60, 100)
  let worst = 0
  let span = [1, -1]
  const audio = []
  const shown = []
  for (let i = 0; i < 200; i++) {
    const [l, rr] = plugin.render(1024)
    audio.push([l, rr])
    const p = plugin.buffer("particles")
    for (let s = 0; s < 48; s++) {
      if (p[s * 4 + 3] !== 0) {
        shown.push(pan([p[s * 4], p[s * 4 + 1], p[s * 4 + 2]]))
        break
      }
    }
  }
  // Compare each block's end (where the view was written) with the half blocks around it.
  for (let i = 4; i + 1 < audio.length; i++) {
    let pl = 0, pr = 0
    for (const [l, rr, from, to] of [[...audio[i], 512, 1024], [...audio[i + 1], 0, 512]]) {
      for (let k = from; k < to; k++) {
        pl += l[k] * l[k]
        pr += rr[k] * rr[k]
      }
    }
    const heard = (pr - pl) / (pr + pl)
    worst = Math.max(worst, Math.abs(heard - shown[i]))
    span = [Math.min(span[0], shown[i]), Math.max(span[1], shown[i])]
  }
  assert.ok(span[1] - span[0] > 0.5, `the orbit hardly moved: ${span}`)
  assert.ok(worst < 0.02, `UI pan vs heard position: ${worst}`)
})

// ── CPU ───────────────────────────────────────────────────────────────────────────

/** The heaviest the plugin gets: every voice full, every planet active and pulling,
 *  Doppler and Grit on. */
const WORST = {
  Mode: 1, Rate: 64, Life: 20, Contour: 1, Speed: 1.2, Gravity: 0.8, Spin: 0.9, Radius: 0.5,
  Doppler: 1, Space: 1, "Wave Min": 0, "Wave Max": 1, "Pitch Spread": 24, Sustain: 1, Attack: 0.001,
  ...Object.fromEntries([1, 2, 3, 4, 5].flatMap((p) => [
    [`P${p} Type`, [6, 2, 3, 4, 5][p - 1]], [`P${p} Pull`, 0.3], [`P${p} Reach`, 1.5],
    [`P${p} Far`, 0.2], [`P${p} Near`, 0.8],
  ])),
}

/** A bare instance, as Cathulhu's test does: no harness bookkeeping in the timing. */
async function rig(named) {
  const { instance } = await WebAssembly.instantiate(gunzipSync(Buffer.from(file.wasm, "base64")), {
    env: { abort: () => { throw new Error("abort") }, hostExposeBuffer: () => 1, getStateString: () => -1, getStateInt: (a, b, d) => d },
  })
  const dsp = instance.exports
  const view = new DataView(dsp.memory.buffer)
  for (const p of params) {
    const address = p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64)
    view.setFloat32(address, named[p.name] ?? p.default, true)
  }
  view.setFloat64(66048, 120, true)
  view.setFloat64(66072, RATE / 2, true)
  dsp.init(RATE)
  const page = dsp.memory.grow(1) * 65536
  return { dsp, buffers: [0, 1, 2, 3].map((i) => page + i * 16384) }
}

/** With `automate`, P1 Angle moves every block (a planet automated through the cloud):
 *  every block then re-reads the settings. */
function cpuPercent({ dsp, buffers }, block, seconds, automate = false) {
  const blocks = Math.ceil((seconds * RATE) / block)
  const address = 65536 + 4 * id("P1 Angle")
  const start = performance.now()
  for (let i = 0; i < blocks; i++) {
    if (automate) new DataView(dsp.memory.buffer).setFloat32(address, (i % 360) - 180, true)
    dsp.process(...buffers, block)
  }
  return ((performance.now() - start) / 1000 / ((blocks * block) / RATE)) * 100
}

// Budgets (design §4): 8 voices × 48 particles, all sounding.
const CEILING = { 1: 25, 128: 15, 4096: 15 }

test("CPU: the worst case (384 particles, 5 planets) stays under 15 % (block 128 and up) and 25 % (block 1)", async () => {
  const title = "Astrocat CPU (wasm in Node V8, % of real time at 48 kHz), 8 voices × 48 particles, 5 planets"
  const lines = []
  const failures = []
  for (const [block, automate] of [[1, false], [128, false], [4096, false], [1, true], [128, true]]) {
    const r = await rig(WORST)
    for (let k = 0; k < 8; k++) r.dsp.noteOn(48 + 5 * k, 100)
    cpuPercent(r, 128, 1.5) // fill every voice (64 births a second for 0.75 s) and warm the JIT
    const measured = Math.min(...[0, 1, 2].map(() => cpuPercent(r, block, 1.0, automate)))
    const limit = cpuLimit(CEILING[block])
    const name = `block ${block}${automate ? ", a planet automated every block" : ""}`
    lines.push(`  ${name}: ${measured.toFixed(2)} % (ceiling ${CEILING[block]} %, limit here ${limit} %)`)
    if (!(measured < limit)) failures.push(`${name}: ${measured.toFixed(2)} %`)
  }
  reportCpu(title, lines)
  const dir = fileURLToPath(new URL("../../target/budgets/", import.meta.url))
  mkdirSync(dir, { recursive: true })
  writeFileSync(`${dir}astrocat-cpu.txt`, [title, ...lines].join("\n") + "\n")
  assert.deepEqual(failures, [])
})

test("the worst case really is full: every voice sounds 48 particles", async () => {
  const plugin = await loadPlugin(fmx, { sampleRate: RATE, values: byId(WORST), blockSize: 128 })
  for (let k = 0; k < 8; k++) plugin.noteOn(48 + 5 * k, 100)
  plugin.render(RATE * 1.5)
  const particles = plugin.buffer("particles")
  let shown = 0
  for (let i = 3; i < particles.length; i += 4) if (particles[i] !== 0) shown++
  assert.equal(shown, 384)
})

test("CPU: silence after a note costs what silence before it cost (spent voices end)", async () => {
  // Swarm: particles live 0.9 s, the amp release is 3.5 s. Before spent voices ended,
  // the voices ran empty from about 1 s to 3.5 s after note-off, at about 15× the cost
  // of silence (what a host's "denormal tail" check reports). Measured from 1.2 s to
  // 3.2 s after note-off, inside that span.
  const manifest = JSON.parse(readFileSync(new URL("./plugin.json", import.meta.url), "utf8"))
  const swarm = manifest.presets.find((p) => p.name === "Swarm").values
  const silence = async (play) => {
    const r = await rig(swarm)
    cpuPercent(r, 128, 0.5) // warm the JIT
    if (play) {
      for (const k of [48, 55, 60, 64]) r.dsp.noteOn(k, 110)
      cpuPercent(r, 128, 2.0)
      for (const k of [48, 55, 60, 64]) r.dsp.noteOff(k)
      cpuPercent(r, 128, 1.2)
    }
    return cpuPercent(r, 128, 2.0)
  }
  const before = Math.min(...(await Promise.all([0, 1, 2].map(() => silence(false)))))
  const after = Math.min(...(await Promise.all([0, 1, 2].map(() => silence(true)))))
  const ratio = after / before
  reportCpu("Astrocat: silence after a note (Swarm, 1.2–3.2 s after note-off) against silence before", [
    `  before ${before.toFixed(3)} %, after ${after.toFixed(3)} %: ${ratio.toFixed(2)}×`,
  ])
  // A ratio, so the machine's speed mostly cancels; empty voices measured 15.6×. On CI
  // the limit is 5× wider (10×), which still catches them.
  const limit = cpuLimit(2)
  assert.ok(ratio < limit, `${ratio.toFixed(2)}× (limit ${limit}×)`)
})
