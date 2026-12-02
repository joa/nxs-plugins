// Null test for moving code into crates/dsp: render the packed plugins as they were
// (a copy of dist/ taken before the move) and as they are now, through the same
// script, and compare them sample by sample. Each script turns on the code that
// moves, at several settings, because a null with that code switched off proves
// nothing.
//
//   node tools/nine-lives-lab/null.mjs <before dir> [plugin ...]
//
// Prints, per plugin and setting, the null depth (residual over reference, dB) and
// whether the two are bit-exact.

import { join } from "node:path"
import { loadPlugin } from "../../scripts/harness.mjs"

const RATE = 48000
const BLOCK = 128

function input(frames) {
  const x = new Float32Array(frames)
  let seed = 7
  for (let i = 0; i < frames; i++) {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    const t = i / RATE
    const hit = i % 12000 < 1200 ? 0.6 * Math.exp(-(i % 12000) / 300) * (seed / 0x7fffffff - 0.5) : 0
    x[i] = 0.2 * Math.sin(2 * Math.PI * 220 * t) + 0.1 * Math.sin(2 * Math.PI * 1310 * t) + hit
  }
  return x
}

const notes = (plugin) => {
  const out = []
  plugin.play(0)
  plugin.noteOn(57, 100)
  out.push(plugin.render(RATE / 2))
  plugin.noteOn(64, 80)
  out.push(plugin.render(RATE / 2))
  plugin.noteOff(57)
  plugin.noteOff(64)
  out.push(plugin.render(RATE / 2))
  return out
}

const effect = (plugin) => {
  plugin.play(0)
  return [plugin.render(RATE * 1.5, input(RATE * 1.5))]
}

// Settings that switch the moved code on. Ids from each plugin.json.
const SCRIPTS = {
  caticom: {
    play: notes,
    settings: [3, 4, 8, 12].flatMap((bits) => [1, 3, 16].map((hold) => ({ 34: bits, 35: hold }))),
  },
  "nyan-vocalist": { play: notes, settings: [...Array(11).keys()].map((p) => ({ 1: p })) },
  whiskers: { play: effect, settings: [0, 1, 2, 3].map((m) => ({ 10: m })) },
  "sedere-di-gatto": { play: notes, settings: [1, 2, 3].map((c) => ({ 18: c })) },
}

const [before, ...only] = process.argv.slice(2)
let failed = false
for (const [name, script] of Object.entries(SCRIPTS)) {
  if (only.length && !only.includes(name)) continue
  for (const values of script.settings) {
    const render = async (path) => {
      const plugin = await loadPlugin(path, { values, blockSize: BLOCK, sampleRate: RATE })
      return script.play(plugin).flat()
    }
    const a = await render(join(before, `${name}.fmx`))
    const b = await render(join("dist", `${name}.fmx`))
    let ref = 0, res = 0, exact = true
    for (let k = 0; k < a.length; k++) {
      for (let i = 0; i < a[k].length; i++) {
        ref += a[k][i] * a[k][i]
        const d = a[k][i] - b[k][i]
        res += d * d
        if (d !== 0) exact = false
      }
    }
    const depth = res === 0 ? -Infinity : 10 * Math.log10(res / Math.max(ref, 1e-30))
    if (!exact) failed = true
    console.log(`${name} ${JSON.stringify(values)}: ${exact ? "bit-exact" : `${depth.toFixed(1)} dB`} (signal ${(10 * Math.log10(ref)).toFixed(1)} dB)`)
  }
}
process.exit(failed ? 1 : 0)
