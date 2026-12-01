// Every plugin plays the same wherever it runs: live, for collaborators and in the
// offline renderer. So
//   - two fresh instances fed the same script produce identical output, and
//   - an instance that has been played (notes, every param moved, the transport
//     running), then reset(), produces what a fresh one does.
// reset() is what the host calls when the transport stops and around offline renders
// (contract §4), so anything it leaves behind (a filter tail, an LFO phase, a smoother
// still gliding, a random generator's position, a voice counter) makes the next play
// sound different from a render.
//
// Fixed block sizes: notes act at block start, so the block grid must be the same in
// every run being compared. (Whether the block size itself changes the sound is a
// separate question; see blocks.test.mjs.)

import assert from "node:assert/strict"
import { readdirSync } from "node:fs"
import { test } from "node:test"
import { loadPlugin } from "./harness.mjs"

const DIST = new URL("../dist/", import.meta.url)
const RATE = 48000
const BLOCK = 128

/** A fixed test input for effects (also those that take notes, like Whiskers): a chord
 * of sines over a little noise, with a hit. */
function testInput(frames, salt = 0) {
  const signal = new Float32Array(frames)
  let seed = 12345 + salt
  for (let i = 0; i < frames; i++) {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    const noise = (seed / 0x7fffffff - 0.5) * 0.05
    const t = i / RATE
    const hit = (i % 24000) < 2400 ? 0.5 * Math.exp(-(i % 24000) / 400) : 0
    signal[i] = 0.2 * Math.sin(2 * Math.PI * 110 * t) + 0.15 * Math.sin(2 * Math.PI * 277 * t) + noise + hit
  }
  return signal
}

/** The script every compared run plays: notes, transport, input, a tail. */
function play(plugin) {
  const out = []
  const render = (frames) => {
    const [l, r] = render0(frames)
    out.push(l, r)
  }
  let at = 0
  const render0 = (frames) => {
    const input = plugin.effect ? testInput(frames, at) : null
    at += frames
    return plugin.render(frames, input)
  }
  plugin.play(0)
  if (plugin.instrument) plugin.noteOn(60, 100)
  render(RATE / 2)
  if (plugin.instrument) {
    plugin.noteOn(67, 80)
    plugin.noteOff(60)
  }
  render(RATE / 2)
  if (plugin.instrument) plugin.noteOff(67)
  render(RATE)
  plugin.stop()
  return out
}

/** Plays something else first: other notes, every param somewhere else, then back. */
function scuff(plugin) {
  let seed = 99
  const random = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff
  plugin.play(13.7)
  for (const p of plugin.params) {
    const steps = p.step > 0 ? Math.round((p.max - p.min) / p.step) : 0
    const plain = steps > 0 ? p.min + Math.round(random() * steps) * p.step : p.min + random() * (p.max - p.min)
    plugin.set(p.id, plain)
  }
  for (let i = 0; i < 6; i++) {
    if (plugin.instrument) plugin.noteOn(40 + 7 * i, 30 + 15 * i)
    plugin.render(RATE / 5, plugin.effect ? testInput(RATE / 5, 777 + i) : null)
  }
  // Back to the defaults, then stopped (which resets) at once: whatever is still
  // ringing or gliding must not reach the next play.
  for (const p of plugin.params) plugin.set(p.id, p.default)
  plugin.render(BLOCK, plugin.effect ? testInput(BLOCK, 5) : null)
  plugin.stop()
}

function compare(a, b) {
  let worst = 0
  let where = -1
  for (let c = 0; c < a.length; c++) {
    for (let i = 0; i < a[c].length; i++) {
      const d = Math.abs(a[c][i] - b[c][i])
      if (d > worst) {
        worst = d
        where = (c >> 1) * 1e9 + i
      }
    }
  }
  return { worst, where }
}

const files = readdirSync(DIST).filter((f) => f.endsWith(".fmx"))

for (const file of files) {
  const load = () => loadPlugin(new URL(file, DIST), { sampleRate: RATE, blockSize: BLOCK })

  test(`${file}: two fresh instances play the same`, async () => {
    const a = play(await load())
    const b = play(await load())
    const { worst } = compare(a, b)
    assert.equal(worst, 0, `fresh instances differ by up to ${worst}`)
  })

  test(`${file}: after reset() it plays like a fresh instance`, async () => {
    const fresh = play(await load())
    const used = await load()
    scuff(used)
    const again = play(used)
    const { worst } = compare(fresh, again)
    assert.equal(worst, 0, `differs from a fresh instance by up to ${worst} (${(20 * Math.log10(worst)).toFixed(1)} dBFS)`)
  })
}
