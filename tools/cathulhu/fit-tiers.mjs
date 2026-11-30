// Fits θ_note (the loose harmonic share a sound needs to be a note) on the dev half's
// saved features (tools/cathulhu/tiers.mjs dev), by simulating the tier rules.
import { readFileSync } from "node:fs"
import { homedir } from "node:os"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn
const rows = JSON.parse(readFileSync(`${homedir()}/data/cathulhu/results/tiers-dev.json`, "utf8"))
const original = L.THRESHOLDS.note
for (const theta of [0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8]) {
  L.THRESHOLDS.note = theta
  const ok = rows.filter((r) => {
    const tier = L.pickTier(r)
    return tier === "H" || (r.family === "mallet" && tier === "I")
  }).length
  console.log(`θ_note ${theta}: ${ok}/${rows.length}`)
}
L.THRESHOLDS.note = original
