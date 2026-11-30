// Prepares the G-tier mixes: 10 s mono excerpts (10–20 s: FMA files are 30 s clips) of 20 FMA tracks,
// decoded with ffmpeg into ~/data/cathulhu/loops. They never enter the repo.
//
//   node tools/cathulhu/loops-prepare.mjs <folder of FMA mp3s>

import { execFileSync } from "node:child_process"
import { mkdirSync, readdirSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"

const [folder] = process.argv.slice(2)
if (!folder) throw new Error("usage: loops-prepare.mjs <folder of mp3s>")
const out = `${homedir()}/data/cathulhu/loops`
mkdirSync(out, { recursive: true })
const files = readdirSync(folder)
  .filter((f) => f.endsWith(".mp3"))
  .sort()
// Every k-th file: a spread over the collection, the same each run.
const step = Math.floor(files.length / 20)
for (let i = 0; i < 20; i++) {
  const file = files[i * step]
  execFileSync("ffmpeg", ["-v", "error", "-y", "-ss", "10", "-t", "10", "-i", join(folder, file), "-ac", "1", "-ar", "44100", join(out, `fma-${String(i).padStart(2, "0")}.wav`)])
}
console.log(`20 clips in ${out}`)
