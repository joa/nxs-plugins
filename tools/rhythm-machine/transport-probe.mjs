#!/usr/bin/env node
// What the test host's transport looks like, block by block.
//
// Runs the nxs-plugin skill's own audio worklet (scripts/host/worklet.js) in Node, so
// the code measured is the code `make host` runs in the browser. The page side
// (host.js) is replaced by the same messages it sends: load, then transport on play,
// stop and tempo change. A recorder wraps the plugin's `process` and reads the
// transport block (contract §3) the worklet wrote for that call.
//
//   node tools/rhythm-machine/transport-probe.mjs [dist/sine.fmx]
//
// Prints one line per transport event and a summary per segment; nothing is written.

import { readFileSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"
import { pathToFileURL } from "node:url"

const SKILL = process.env.NXS_SKILL ?? join(homedir(), ".claude/skills/nxs-plugin")
const HOST = join(SKILL, "scripts/host")
const RATE = 48000
const QUANTUM = 128 // the Web Audio render quantum: the only block size an AudioWorklet sees

// The AudioWorklet global scope, as far as worklet.js uses it.
let Processor = null
globalThis.sampleRate = RATE
globalThis.AudioWorkletProcessor = class {
  constructor() {
    this.port = { postMessage: (m) => messages.push(m), onmessage: null }
  }
}
globalThis.registerProcessor = (_name, cls) => (Processor = cls)
const messages = []

await import(pathToFileURL(join(HOST, "worklet.js")).href)
const { readFmx, capMemoryMaximum } = await import(pathToFileURL(join(HOST, "fmx.js")).href)

const plugin = await readFmx(readFileSync(process.argv[2] ?? "dist/sine.fmx", "utf8"))
const host = new Processor()
const send = (msg) => host.port.onmessage({ data: msg })

// The page's load sequence (host.js): load, then transport with position 0 while stopped.
send({
  type: "load",
  wasm: capMemoryMaximum(plugin.wasm),
  uncapped: plugin.wasm,
  params: plugin.params,
  values: Object.fromEntries(plugin.params.map((p) => [p.id, 0])),
  state: "",
})
while (!host.plugin && !messages.some((m) => m.type === "fault")) await new Promise((r) => setTimeout(r, 5))
send({ type: "transport", playing: false, tempo: 120, position: 0, samplePosition: 0 })

// Record what every process call sees.
const log = []
let resets = 0
const exports = host.plugin.exports
host.plugin.exports = new Proxy({ ...exports }, {
  get(_copy, name) {
    const target = exports
    if (name === "process") {
      return (inL, inR, outL, outR, frames) => {
        const mem = target.memory.buffer
        const f64 = new Float64Array(mem)
        const i32 = new Int32Array(mem)
        log.push({
          frames,
          tempo: f64[66048 / 8],
          position: f64[66056 / 8],
          spq: f64[66072 / 8],
          playing: i32[66104 / 4],
          resetBefore: resets,
        })
        return target.process(inL, inR, outL, outR, frames)
      }
    }
    if (name === "reset") return () => (resets++, target.reset?.())
    return target[name]
  },
})

const inputs = [[new Float32Array(QUANTUM), new Float32Array(QUANTUM)], []]
const outputs = [[new Float32Array(QUANTUM), new Float32Array(QUANTUM)]]
const run = (blocks) => {
  for (let i = 0; i < blocks; i++) host.process(inputs, outputs)
}

// The script: what a person can do in the test host's transport bar.
const events = []
const mark = (label) => events.push({ label, at: log.length })
mark("stopped after load")
run(10)
mark("play at 120 BPM (page sends {playing, tempo})")
send({ type: "transport", playing: true, tempo: 120 })
run(400)
mark("tempo field changed to 174 while playing")
send({ type: "transport", playing: true, tempo: 174 })
run(400)
mark("stop")
send({ type: "transport", playing: false, tempo: 174 })
run(10)
mark("play again")
send({ type: "transport", playing: true, tempo: 174 })
run(50)

const fmt = (b) =>
  `frames ${b.frames}, playing ${b.playing}, position ${b.position.toFixed(6)} q, tempo ${b.tempo}, spq ${b.spq.toFixed(3)}`
for (let e = 0; e < events.length; e++) {
  const { label, at } = events[e]
  const end = e + 1 < events.length ? events[e + 1].at : log.length
  const seg = log.slice(at, end)
  console.log(`\n## ${label}: ${seg.length} blocks`)
  console.log(`  first: ${fmt(seg[0])}`)
  if (seg.length > 1) console.log(`  next:  ${fmt(seg[1])}`)
  console.log(`  last:  ${fmt(seg.at(-1))}`)
  // Does each block start exactly where the last one ended?
  let worst = 0
  for (let i = 1; i < seg.length; i++) {
    if (!seg[i].playing || !seg[i - 1].playing) continue
    const expected = seg[i - 1].position + seg[i - 1].frames / seg[i - 1].spq
    worst = Math.max(worst, Math.abs(seg[i].position - expected) * seg[i].spq)
  }
  console.log(`  largest gap between blocks: ${worst.toExponential(2)} samples`)
  const sizes = new Set(seg.map((b) => b.frames))
  console.log(`  block sizes: ${[...sizes].join(", ")}`)
  const resetsIn = seg.at(-1).resetBefore - (at > 0 ? log[at - 1].resetBefore : 0)
  console.log(`  reset() calls since the previous segment: ${resetsIn}`)
}
const faults = messages.filter((m) => m.type === "fault" || m.type === "warning")
console.log(`\nworklet warnings/faults: ${faults.length ? JSON.stringify(faults) : "none"}`)
