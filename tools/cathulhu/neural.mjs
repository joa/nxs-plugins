// E5 (docs/cathulhu/design.md §8.3): a small neural decoder against the parametric
// model, at equal bytes.
//
//   node tools/cathulhu/neural.mjs export [n]   # held-out H notes: frame tables, budgets
//   python tools/cathulhu/neural.py             # trains one decoder per note (numpy)
//   node tools/cathulhu/neural.mjs score        # renders both, MR-STFT at root and ±12
//
// The parametric side is the shipped pipeline's model (thinned, refined, quantised).
// The neural side gets the same byte count for 8-bit weights and has to reproduce the
// analyser's full-rate frame table (f0, harmonics and noise bands in dB) from time
// alone; its output is rendered by the same reference synth.

import { readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"

import { audio, byInstrument, halves, measure, midiHz, note } from "./eval.mjs"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn
const M = globalThis.CathulhuMetrics
const RATE = 16000
const DIR = `${homedir()}/data/cathulhu/results`

async function exportNotes(count = 16) {
  const { held } = halves()
  const picked = []
  for (const instrument of held) {
    const notes = byInstrument.get(instrument).filter((n) => n.family !== "mallet" && note(instrument, n.pitch + 12, n.velocity) && note(instrument, n.pitch - 12, n.velocity))
    if (notes.length) picked.push(notes[Math.floor(notes.length / 2)])
  }
  const out = []
  for (const n of picked.slice(0, count)) {
    const x = audio(n.name)
    const learned = await L.learn(x, RATE)
    if (learned.model.tier !== "H") continue
    // The analyser's full-rate H frame table of the same prepared signal.
    const prepared = L.prepare(x, RATE).x
    const analysis = await L.analyse(prepared, RATE, { tier: "H" })
    const frames = L.frameModel(analysis)
    const s = frames.sources[0]
    const F = frames.times.length
    const table = []
    for (let f = 0; f < F; f++) {
      const peak = Math.max(...s.amp.subarray(f * s.K, (f + 1) * s.K), ...frames.noise.subarray(f * L.NB, (f + 1) * L.NB))
      const floor = Math.max(peak - 80, L.FLOOR_DB)
      table.push([s.f0[f] > 0 ? 1200 * Math.log2(s.f0[f] / s.rootHz) : -2400, ...Array.from(s.amp.subarray(f * s.K, (f + 1) * s.K), (v) => Math.max(v, floor)), ...Array.from(frames.noise.subarray(f * L.NB, (f + 1) * L.NB), (v) => Math.max(v, floor))])
    }
    out.push({ name: n.name, pitch: n.pitch, velocity: n.velocity, instrument: n.instrument ?? null, bytes: learned.bytes.length, K: s.K, B: s.B, rootHz: s.rootHz, duration: frames.duration, times: Array.from(frames.times), table, parametric: L.toBase64(learned.bytes) })
    process.stdout.write(".")
  }
  writeFileSync(`${DIR}/neural-input.json`, JSON.stringify(out))
  console.log(`\n${out.length} notes`)
}

/** A breakpoint model from a decoded table (every 5 ms frame kept). */
function modelFromTable(note, table) {
  const F = table.length
  const K = note.K
  const f0 = new Float64Array(F)
  const amp = new Float64Array(F * K)
  const noise = new Float64Array(F * L.NB)
  table.forEach((row, f) => {
    f0[f] = row[0] < -1200 ? 0 : note.rootHz * 2 ** (row[0] / 1200)
    for (let k = 0; k < K; k++) amp[f * K + k] = row[1 + k]
    for (let b = 0; b < L.NB; b++) noise[f * L.NB + b] = row[1 + K + b]
  })
  return { tier: "H", rootHz: note.rootHz, refVelocity: note.velocity, duration: note.duration, times: Float64Array.from(note.times), sources: [{ K, B: note.B, rootHz: note.rootHz, f0, amp }], lanes: null, noise, hold: [note.duration, note.duration] }
}

async function score() {
  const notes = JSON.parse(readFileSync(`${DIR}/neural-input.json`, "utf8"))
  const decoded = JSON.parse(readFileSync(`${DIR}/neural-output.json`, "utf8"))
  const rows = []
  for (const n of notes) {
    const nn = decoded.find((d) => d.name === n.name)
    if (!nn) continue
    const neural = modelFromTable(n, nn.table)
    const parametric = L.decode(L.fromBase64(n.parametric))
    const x = L.prepare(audio(n.name), RATE).x
    const row = { name: n.name, bytes: n.bytes, params: nn.params }
    for (const d of [0, -12, 12]) {
      const target = d ? audio(note(n.name.split("-")[0], n.pitch + d, n.velocity).name) : x
      const seconds = target.length / RATE
      const render = (model) => L.render(model, { rate: RATE, ratio: midiHz(n.pitch + d) / model.rootHz, seconds, params: { follow: 0.5 } })
      row[`p${d}`] = (await measure(target, render(parametric), { f0: false })).mrstft
      row[`n${d}`] = (await measure(target, render(neural), { f0: false })).mrstft
    }
    rows.push(row)
  }
  const median = (v) => [...v].sort((a, b) => a - b)[Math.floor(v.length / 2)]
  const summary = { n: rows.length }
  for (const d of [0, -12, 12]) {
    summary[`delta${d}`] = { parametric: median(rows.map((r) => r[`p${d}`])), neural: median(rows.map((r) => r[`n${d}`])), neuralWins: rows.filter((r) => r[`n${d}`] < r[`p${d}`]).length }
  }
  writeFileSync(`${DIR}/neural.json`, JSON.stringify({ summary, rows }, null, 2))
  console.log(JSON.stringify(summary, null, 2))
}

const [command, arg] = process.argv.slice(2)
if (command === "export") await exportNotes(arg ? +arg : 16)
else if (command === "score") await score()
