// How long learning blocks the page: the longest stretch between two yields (the UI
// has no workers, so that is how long the page can't repaint), and the total time,
// for 10 s sounds at 44.1 kHz.
//
//   node tools/cathulhu/stalls.mjs

import { harmonic, mix, randomAmps, rng, shapedNoise } from "../../plugins/cathulhu/tests/signals.mjs"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn
const RATE = 44100

const sounds = {
  "10 s note (110 Hz, vibrato, breath)": () =>
    mix(harmonic({ f0: 110, amps: randomAmps(rng(1), 120), seconds: 10, rate: RATE, vibrato: { cents: 20, hz: 5 }, decayDb: 2 }), shapedNoise({ edges: L.BAND_EDGES, bandDb: L.BAND_EDGES.slice(1).map(() => -55), seconds: 10, rate: RATE })),
  "10 s dense mix": () => {
    const random = rng(4)
    return mix(...Array.from({ length: 6 }, (_, i) => harmonic({ f0: 80 * 1.5 ** i, amps: randomAmps(rng(i), 30), seconds: 10, rate: RATE, vibrato: { cents: 10 + 5 * random(), hz: 3 + i } })), shapedNoise({ edges: L.BAND_EDGES, bandDb: L.BAND_EDGES.slice(1).map(() => -40), seconds: 10, rate: RATE }))
  },
}

for (const [name, make] of Object.entries(sounds)) {
  const x = make()
  let last = performance.now()
  let longest = 0
  let where = 0
  let progress = 0
  const pause = () => {
    const now = performance.now()
    if (now - last > longest) {
      longest = now - last
      where = progress
    }
    return new Promise((resolve) => setTimeout(() => {
      last = performance.now()
      resolve()
    }, 0))
  }
  const start = performance.now()
  const result = await L.learn(x, RATE, { pause, progress: (f) => (progress = f) })
  const end = performance.now()
  if (end - last > longest) {
    longest = end - last
    where = progress
  }
  console.log(`${name}: ${((end - start) / 1000).toFixed(1)} s in all; longest stall ${(longest / 1000).toFixed(2)} s (at ${Math.round(where * 100)} % progress); tier ${result.model.tier}, ${result.bytes.length} B`)
}
