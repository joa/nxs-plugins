#!/usr/bin/env node
// Scores the blind vowel-identification test (examples/listening_test.rs).
//
//   node plugins/nyan-vocalist/research/score-listening.mjs dist/listening-test-key/answer-key.csv responses/*.csv
//
// Prints each listener's accuracy, the pooled accuracy per vowel and per note, and a
// confusion matrix (rows: sung vowel, columns: heard). Chance is 20 %.

import { readFileSync } from "node:fs"
import { basename } from "node:path"

const [keyFile, ...responseFiles] = process.argv.slice(2)
if (!keyFile || responseFiles.length === 0) {
  console.error("usage: score-listening.mjs <answer-key.csv> <responses.csv>...")
  process.exit(1)
}
const VOWELS = ["AA", "EH", "EE", "OH", "OO"]
const rows = (file) =>
  readFileSync(file, "utf8").trim().split(/\r?\n/).slice(1).map((line) => line.split(",").map((s) => s.trim()))

const key = new Map(rows(keyFile).map(([clip, vowel, note]) => [clip, { vowel, note }]))
const confusion = Object.fromEntries(VOWELS.map((v) => [v, Object.fromEntries([...VOWELS, "?"].map((h) => [h, 0]))]))
const byNote = {}
let right = 0, total = 0

for (const file of responseFiles) {
  let mine = 0, count = 0
  for (const [clip, heardRaw] of rows(file)) {
    const answer = key.get(clip)
    if (!answer) continue
    const heard = VOWELS.includes(heardRaw?.toUpperCase()) ? heardRaw.toUpperCase() : "?"
    const ok = heard === answer.vowel
    confusion[answer.vowel][heard]++
    byNote[answer.note] ??= { right: 0, total: 0 }
    byNote[answer.note].right += ok
    byNote[answer.note].total++
    mine += ok
    count++
  }
  right += mine
  total += count
  console.log(`${basename(file)}: ${mine}/${count} (${((100 * mine) / count).toFixed(0)} %)`)
}

const pct = (a, b) => `${((100 * a) / Math.max(b, 1)).toFixed(0)} %`
console.log(`\nAll listeners: ${right}/${total} (${pct(right, total)}), chance 20 %`)
console.log("\nBy note:", Object.entries(byNote).map(([n, s]) => `${n} ${pct(s.right, s.total)}`).join(", "))
console.log("\nConfusion (rows sung, columns heard):")
console.log(["    ", ...VOWELS, "?"].map((s) => s.padStart(4)).join(" "))
for (const v of VOWELS) console.log([v, ...[...VOWELS, "?"].map((h) => confusion[v][h])].map((s) => String(s).padStart(4)).join(" "))
