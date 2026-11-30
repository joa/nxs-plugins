// E1 on NSynth: the tier the analyser picks for single notes, and the feature that
// decided it. With "dev" it reads the dev half (to fit thresholds), with "held" the
// held-out half (to report). Every NSynth example is one note, so H is the expected
// tier, except mallets (bars and bells: H or I) and notes that are mostly noise.
//
//   node tools/cathulhu/tiers.mjs dev [every]

import { readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { fileURLToPath } from "node:url"

import { readWav } from "./wav.mjs"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn

const [half = "dev", every = "8"] = process.argv.slice(2)
const dir = `${homedir()}/data/cathulhu/nsynth/nsynth-test`
const examples = JSON.parse(readFileSync(`${dir}/examples.json`, "utf8"))
const split = JSON.parse(readFileSync(fileURLToPath(new URL("./split.json", import.meta.url)), "utf8"))
const instruments = new Set(split[half])
const names = Object.keys(examples)
  .filter((n) => instruments.has(examples[n].instrument_str))
  .sort()
  .filter((_, i) => i % +every === 0)

const rows = []
for (const name of names) {
  const { samples, rate } = readWav(`${dir}/audio/${name}.wav`)
  const a = await L.analyse(L.prepare(samples, rate).x, rate)
  rows.push({ name, family: examples[name].instrument_family_str, tier: a.tier, ...a.features })
}
writeFileSync(`${homedir()}/data/cathulhu/results/tiers-${half}.json`, JSON.stringify(rows, null, 2))
const byFamily = {}
for (const r of rows) {
  byFamily[r.family] ??= {}
  byFamily[r.family][r.tier] = (byFamily[r.family][r.tier] ?? 0) + 1
}
const expected = (r) => r.tier === "H" || (r.family === "mallet" && r.tier === "I")
console.log(`${half}: ${rows.length} notes, ${rows.filter(expected).length} as expected (H, or I for mallets)`)
console.log(JSON.stringify(byFamily))
const quantiles = (v) => [0.1, 0.25, 0.5].map((q) => v.sort((a, b) => a - b)[Math.floor(q * (v.length - 1))].toFixed(2)).join(" / ")
console.log(`loose share of non-mallet notes, 10 / 25 / 50 %: ${quantiles(rows.filter((r) => r.family !== "mallet").map((r) => r.looseShare))}`)
for (const r of rows.filter((r) => !expected(r)).slice(0, 25)) {
  console.log(`  ${r.name} ${r.tier}: loose ${r.looseShare.toFixed(2)} tight ${r.harmonicShare.toFixed(2)} jumps ${r.jumps.toFixed(2)} changes ${r.changes} onsets ${r.onsets} stable ${r.stableShare.toFixed(2)} chord ${r.chordShare.toFixed(2)}/${r.sources}${r.unrelated ? "u" : ""} f0 ${r.f0.toFixed(0)}`)
}
