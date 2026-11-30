// Phase D: builds a blind listening test (docs/cathulhu/design.md §9 D) as one
// self-contained page in ~/data/cathulhu/listening/index.html. It holds NSynth audio
// (CC BY 4.0, credited on the page), so it is never committed.
//
//   node tools/cathulhu/listening/build.mjs [seed]
//
// MUSHRA trials: the real recording as the open reference; hidden among the
// candidates the same reference, the 3.5 kHz low anchor, Cathulhu and a windowed-sinc
// sampler. Notes at the root and ±12, ±24; chords at ±12; sequences at the root.
// ABX trials: Cathulhu against the sampler at ±12. The order is shuffled from the seed;
// the listener downloads a JSON file of their answers at the end.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { fileURLToPath } from "node:url"

import { audio, byInstrument, halves, lowAnchor, midiHz, note, play, sampler } from "../eval.mjs"

await import("../../../plugins/cathulhu/metrics.js")
await import("../../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn
const M = globalThis.CathulhuMetrics
const RATE = 16000
const seed = +(process.argv[2] ?? 20261130)
let state = seed >>> 0
const random = () => ((state = (state * 1664525 + 1013904223) >>> 0) / 4294967296)

const wav = (samples) => {
  const b = Buffer.alloc(44 + samples.length * 2)
  b.write("RIFF", 0)
  b.writeUInt32LE(36 + samples.length * 2, 4)
  b.write("WAVEfmt ", 8)
  b.writeUInt32LE(16, 16)
  b.writeUInt16LE(1, 20)
  b.writeUInt16LE(1, 22)
  b.writeUInt32LE(RATE, 24)
  b.writeUInt32LE(RATE * 2, 28)
  b.writeUInt16LE(2, 32)
  b.writeUInt16LE(16, 34)
  b.write("data", 36)
  b.writeUInt32LE(samples.length * 2, 40)
  for (let i = 0; i < samples.length; i++) b.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(samples[i] * 32767))), 44 + 2 * i)
  return `data:audio/wav;base64,${b.toString("base64")}`
}

/** Level-matches every candidate to the reference over 3 s, then scales all to −3 dBFS peak. */
function clips(reference, candidates) {
  const n = Math.min(reference.length, 3 * RATE)
  const ref = reference.subarray(0, n)
  const matched = Object.fromEntries(Object.entries(candidates).map(([k, v]) => [k, M.levelMatch(ref, v.subarray(0, n))]))
  let peak = 0
  for (const x of [ref, ...Object.values(matched)]) for (const s of x) peak = Math.max(peak, Math.abs(s))
  const g = 0.7 / (peak || 1)
  return { reference: wav(ref.map((s) => s * g)), ...Object.fromEntries(Object.entries(matched).map(([k, v]) => [k, wav(v.map((s) => s * g))])) }
}

const trials = []
const { held } = halves()
const instruments = held.filter((i) => byInstrument.get(i)[0].source !== "synthetic" && byInstrument.get(i)[0].family !== "mallet")

// Notes: for each of 4 instruments, one root with targets at ±12 (and ±24 where they exist).
for (const instrument of instruments.sort(() => random() - 0.5).slice(0, 4)) {
  const roots = byInstrument.get(instrument).filter((n) => note(instrument, n.pitch + 12, n.velocity) && note(instrument, n.pitch - 12, n.velocity))
  if (!roots.length) continue
  const root = roots[Math.floor(random() * roots.length)]
  const x = audio(root.name)
  const learned = await L.learn(x, RATE)
  const rootKey = Math.round(69 + 12 * Math.log2(learned.model.rootHz / 440))
  for (const d of [0, -12, 12, -24, 24]) {
    const target = d ? note(instrument, root.pitch + d, root.velocity) : root
    if (!target) continue
    const reference = audio(target.name)
    const cathulhu = await play(learned.bytes, rootKey + d, root.velocity, reference.length / RATE)
    const candidates = { anchor: lowAnchor(reference, RATE), cathulhu, ...(d ? { sampler: sampler(x, 2 ** (d / 12)) } : {}) }
    trials.push({ kind: "mushra", label: `note ${d >= 0 ? "+" : ""}${d}`, item: `${instrument}`, clips: clips(reference, candidates) })
    if (Math.abs(d) === 12) trials.push({ kind: "abx", label: `note ${d > 0 ? "+" : ""}${d}`, item: instrument, clips: clips(reference, { cathulhu, sampler: sampler(x, 2 ** (d / 12)) }) })
  }
  process.stdout.write(".")
}

// Chords: 2 triads at ±12 (as one sound, the shipped coding).
const mix = (names) => {
  const xs = names.map((n) => audio(n))
  const out = new Float32Array(Math.max(...xs.map((x) => x.length)))
  for (const x of xs) {
    let p = 0
    for (const s of x) p = Math.max(p, Math.abs(s))
    for (let i = 0; i < x.length; i++) out[i] += x[i] / (p || 1) / xs.length
  }
  return out
}
let chords = 0
for (const instrument of instruments) {
  if (chords >= 2) break
  const n = byInstrument.get(instrument).find((n) => [0, 4, 7, 12, 16, 19, -12, -8, -5].every((s) => note(instrument, n.pitch + s, n.velocity)))
  if (!n) continue
  const names = (d) => [0, 4, 7].map((s) => note(instrument, n.pitch + s + d, n.velocity).name)
  const x = mix(names(0))
  const learned = await L.learn(x, RATE, { tier: "C" })
  const rootKey = Math.round(69 + 12 * Math.log2(learned.model.rootHz / 440))
  for (const d of [-12, 12]) {
    const reference = mix(names(d))
    const cathulhu = await play(learned.bytes, rootKey + d, n.velocity, reference.length / RATE)
    trials.push({ kind: "mushra", label: `chord ${d > 0 ? "+" : ""}${d}`, item: instrument, clips: clips(reference, { anchor: lowAnchor(reference, RATE), cathulhu, sampler: sampler(x, 2 ** (d / 12)) }) })
  }
  chords++
  process.stdout.write(".")
}

// Sequences at the root: 3 phrases of held-out notes (the G tier, honestly).
for (let s = 0; s < 3; s++) {
  const instrument = instruments[Math.floor(random() * instruments.length)]
  const notes = byInstrument.get(instrument)
  const piece = Math.round(0.6 * RATE)
  const out = new Float32Array(8 * piece)
  for (let i = 0; i < 8; i++) {
    const x = audio(notes[Math.floor(random() * notes.length)].name)
    let p = 0
    for (let k = 0; k < piece; k++) p = Math.max(p, Math.abs(x[k]))
    for (let k = 0; k < piece; k++) out[i * piece + k] = (x[k] / (p || 1)) * 0.5 * Math.min(1, (piece - k) / (0.02 * RATE))
  }
  const learned = await L.learn(out, RATE)
  const prepared = learned.prepared.x
  const cathulhu = await play(learned.bytes, Math.round(69 + 12 * Math.log2(learned.model.rootHz / 440)), 100, prepared.length / RATE)
  trials.push({ kind: "mushra", label: "sequence, root", item: instrument, clips: clips(prepared, { anchor: lowAnchor(prepared, RATE), cathulhu }) })
  process.stdout.write(".")
}

// Shuffle trials and, inside each, the candidates (with the hidden reference).
trials.sort(() => random() - 0.5)
for (const t of trials) {
  const names = Object.keys(t.clips).filter((k) => k !== "reference")
  if (t.kind === "mushra") names.push("hidden reference")
  t.order = names.sort(() => random() - 0.5)
  if (t.kind === "abx") t.x = random() < 0.5 ? "cathulhu" : "sampler"
}

const template = readFileSync(fileURLToPath(new URL("./page.html", import.meta.url)), "utf8")
const page = template.replace("/*TRIALS*/", `const TRIALS = ${JSON.stringify(trials)}; const SEED = ${seed};`)
const dir = `${homedir()}/data/cathulhu/listening`
mkdirSync(dir, { recursive: true })
writeFileSync(`${dir}/index.html`, page)
console.log(`\n${trials.length} trials → ${dir}/index.html (${(page.length / 1e6).toFixed(1)} MB)`)
