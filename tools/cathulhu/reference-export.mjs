// E4, step 1: Cathulhu's own analysis of held-out NSynth notes (forced to the H tier):
// f0 per 5 ms frame and the first 10 harmonic amplitudes (dB of a sinusoid's
// amplitude). tools/cathulhu/reference.py compares them with librosa pyin and
// sms-tools' harmonic model.
//
//   node tools/cathulhu/reference-export.mjs [every]

import { readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { fileURLToPath } from "node:url"

import { readWav } from "./wav.mjs"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn

const every = +(process.argv[2] ?? 10)
const dir = `${homedir()}/data/cathulhu/nsynth/nsynth-test`
const examples = JSON.parse(readFileSync(`${dir}/examples.json`, "utf8"))
const { held } = JSON.parse(readFileSync(fileURLToPath(new URL("./split.json", import.meta.url)), "utf8"))
const names = Object.keys(examples)
  .filter((n) => held.includes(examples[n].instrument_str) && examples[n].instrument_family_str !== "mallet" && examples[n].pitch >= 28 && examples[n].pitch <= 96)
  .sort()
  .filter((_, i) => i % every === 0)

const out = []
for (const name of names) {
  const { samples, rate } = readWav(`${dir}/audio/${name}.wav`)
  const a = await L.analyse(samples, rate, { tier: "H" })
  const model = L.frameModel(a)
  const s = model.sources[0]
  const harmonics = []
  for (let f = 0; f < model.times.length; f++) harmonics.push(Array.from({ length: Math.min(10, s.K) }, (_, k) => +s.amp[f * s.K + k].toFixed(2)))
  out.push({ name, rate, hop: a.hop, f0: Array.from(s.f0, (v) => +v.toFixed(3)), harmonics })
}
const path = `${homedir()}/data/cathulhu/results/reference-cathulhu.json`
writeFileSync(path, JSON.stringify(out))
console.log(`${out.length} notes → ${path}`)
