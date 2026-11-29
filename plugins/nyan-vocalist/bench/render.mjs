// The Nyan Vocalist bench: renders a fixed test script through any NXS instrument and
// writes WAVs plus a JSON log (timings, runtime-rule violations). Plugin-specific bits
// (param ids, phoneme mapping) come from a profile module, so v32 and the new plugin
// run exactly the same script.
//
//   node plugins/nyan-vocalist/bench/render.mjs <plugin.fmx> <profile.mjs> <outDir>
//   cargo run --release -p nxs-analysis --example report -- <outDir>
import { readFileSync, writeFileSync, mkdirSync } from "node:fs"
import { gunzipSync } from "node:zlib"
import { pathToFileURL } from "node:url"

const [fmxPath, profilePath, outDir] = process.argv.slice(2)
const profile = (await import(pathToFileURL(profilePath).href)).default
mkdirSync(outDir, { recursive: true })

const fmx = JSON.parse(readFileSync(fmxPath, "utf8"))
const { params } = typeof fmx.metadata === "string" ? JSON.parse(fmx.metadata) : fmx.metadata
const wasmBytes = gunzipSync(Buffer.from(fmx.wasm, "base64"))
const module = await WebAssembly.compile(wasmBytes)
const violations = new Set()
const HOST = [[65536, 65792], [66048, 66108], [69632, 73472]]

async function instance({ sampleRate = 48000, values = {}, state = null }) {
  let dsp, inStateCall = false
  const exposed = new Map()
  const enc = new TextEncoder()
  const env = {
    abort: () => { throw new Error("abort") },
    hostExposeBuffer: (np, nl, ptr, n) => {
      const name = Buffer.from(dsp.memory.buffer, np, nl).toString()
      exposed.set(name, { ptr, n }); return 1
    },
    getStateString: (kp, kl, op, cap) => {
      if (!inStateCall) violations.add("getStateString called outside onStateChanged (Â§5)")
      const key = Buffer.from(dsp.memory.buffer, kp, kl).toString()
      if (!state || !(key in state)) return -1
      const v = state[key]; const bytes = enc.encode(typeof v === "string" ? v : JSON.stringify(v)).subarray(0, cap)
      new Uint8Array(dsp.memory.buffer).set(bytes, op); return bytes.length
    },
    getStateInt: (kp, kl, def) => {
      if (!inStateCall) violations.add("getStateInt called outside onStateChanged (Â§5)")
      const key = Buffer.from(dsp.memory.buffer, kp, kl).toString()
      const v = state?.[key]; return typeof v === "number" ? Math.trunc(v) : def
    },
  }
  dsp = (await WebAssembly.instantiate(module, { env })).exports
  const plain = { ...values }
  let snap = []
  const write = () => {
    const view = new DataView(dsp.memory.buffer)
    for (const p of params) {
      let v = plain[p.id] ?? p.default
      if (p.stepped || p.choices?.length) v = Math.min(p.max, Math.max(p.min, p.min + Math.round((v - p.min) / p.step) * p.step))
      view.setFloat32(p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64), v, true)
    }
    view.setFloat64(66048, 120, true); view.setFloat64(66056, 0, true)
    view.setFloat64(66072, sampleRate / 2, true); view.setInt32(66104, 0, true)
    const bytes = new Uint8Array(dsp.memory.buffer); snap = HOST.map(([a, b]) => bytes.slice(a, b))
  }
  const check = (when) => {
    const bytes = new Uint8Array(dsp.memory.buffer)
    HOST.forEach(([a, b], k) => { for (let i = a; i < b; i++) if (bytes[i] !== snap[k][i - a]) { violations.add(`${when} wrote host memory at ${i} (Â§3)`); break } })
  }
  write()
  const t0 = performance.now(); dsp.init(sampleRate); const initMs = performance.now() - t0
  check("init")
  if (state && dsp.onStateChanged) { inStateCall = true; dsp.onStateChanged(); inStateCall = false }
  const pages = dsp.memory.buffer.byteLength / 65536
  const page = dsp.memory.grow(1) * 65536
  const [inL, inR, outL, outR] = [0, 1, 2, 3].map((i) => page + i * 16384)
  let processMs = 0, maxBlockMs = 0, nonFinite = 0
  return {
    exposed, initMs, pages, dsp,
    set: (id, v) => { plain[id] = v },
    noteOn: (k, v = 100) => dsp.noteOn(k, v),
    noteOff: (k) => dsp.noteOff(k, 64),
    reset: () => dsp.reset?.(),
    setState(s) { state = s; if (dsp.onStateChanged) { inStateCall = true; dsp.onStateChanged(); inStateCall = false } },
    buffer: (name) => { const { ptr, n } = exposed.get(name); return new Float32Array(dsp.memory.buffer, ptr, n).slice() },
    render(frames, blockSize = () => 128) {
      const L = new Float32Array(frames), R = new Float32Array(frames)
      for (let pos = 0; pos < frames;) {
        const n = Math.min(blockSize(), frames - pos)
        write()
        let mem = new Float32Array(dsp.memory.buffer)
        mem.fill(0, inL / 4, inL / 4 + n); mem.fill(0, inR / 4, inR / 4 + n)
        mem.fill(NaN, outL / 4, outL / 4 + n); mem.fill(NaN, outR / 4, outR / 4 + n)
        const t = performance.now(); dsp.process(inL, inR, outL, outR, n); const dt = performance.now() - t
        processMs += dt; maxBlockMs = Math.max(maxBlockMs, dt)
        check("process")
        mem = new Float32Array(dsp.memory.buffer)
        L.set(mem.subarray(outL / 4, outL / 4 + n), pos); R.set(mem.subarray(outR / 4, outR / 4 + n), pos)
        pos += n
      }
      for (let i = 0; i < frames; i++) if (!Number.isFinite(L[i]) || !Number.isFinite(R[i])) { nonFinite++; L[i] = 0; R[i] = 0 }
      if (nonFinite) violations.add(`non-finite output samples (Â§4): ${nonFinite}`)
      return [L, R]
    },
    stats: () => ({ processMs, maxBlockMs, nonFinite }),
  }
}

function wav(path, L, sampleRate) {
  const n = L.length, buf = Buffer.alloc(44 + n * 4)
  buf.write("RIFF", 0); buf.writeUInt32LE(36 + n * 4, 4); buf.write("WAVE", 8); buf.write("fmt ", 12)
  buf.writeUInt32LE(16, 16); buf.writeUInt16LE(3, 20); buf.writeUInt16LE(1, 22); buf.writeUInt32LE(sampleRate, 24)
  buf.writeUInt32LE(sampleRate * 4, 28); buf.writeUInt16LE(4, 32); buf.writeUInt16LE(32, 34); buf.write("data", 36); buf.writeUInt32LE(n * 4, 40)
  for (let i = 0; i < n; i++) buf.writeFloatLE(L[i], 44 + 4 * i)
  writeFileSync(path, buf)
}

const SR = 48000
const log = { plugin: fmx.name, clips: {}, cpu: {}, exposed: null, initMs: null, pages: null }
const S = (s) => Math.round(s * SR)

// 1. Sustained vowels: 1.5 s on, 0.5 s tail; measurement profile (no vibrato, jitter, breath, reverb).
for (const vowel of ["AA", "EE", "OO"]) for (const [note, key] of [["C3", 48], ["C4", 60], ["C5", 72], ["C6", 84]]) {
  const p = await instance({ sampleRate: SR, values: profile.dry({ phoneme: vowel }) })
  if (!log.exposed) { log.exposed = [...p.exposed].map(([k, v]) => [k, v.n]); log.initMs = p.initMs; log.pages = p.pages }
  p.noteOn(key, 100)
  const [a] = p.render(S(1.5)); p.noteOff(key); const [b] = p.render(S(0.5))
  const out = new Float32Array(a.length + b.length); out.set(a); out.set(b, a.length)
  wav(`${outDir}/sustain_${vowel}_${note}.wav`, out, SR)
  log.clips[`sustain_${vowel}_${note}`] = { key, vowel, onset: 0, off: 1.5 }
}

// 2. Legato phrase: C4 E4 G4 E4 C4 as AA EE OO EE AA, 400 ms each, notes overlap by 30 ms.
{
  const p = await instance({ sampleRate: SR, values: profile.dry({ phoneme: "AA", legato: true }) })
  const keys = [60, 64, 67, 64, 60], vowels = ["AA", "EE", "OO", "EE", "AA"]
  const parts = []
  let prev = null
  for (let i = 0; i < keys.length; i++) {
    profile.setPhoneme(p, vowels[i])
    p.noteOn(keys[i], 100)
    if (prev !== null) { parts.push(p.render(S(0.03))[0]); p.noteOff(prev) }
    parts.push(p.render(S(i === 0 ? 0.4 : 0.37))[0])
    prev = keys[i]
  }
  p.noteOff(prev); parts.push(p.render(S(0.6))[0])
  const out = Float32Array.from(parts.flatMap((x) => [...x]))
  wav(`${outDir}/legato_phrase.wav`, out, SR)
  log.clips.legato_phrase = { keys, vowels, step: 0.4 }
}

// 3. Fast phoneme switch: hold C4, AAâ†’EEâ†’OOâ†’AAâ€¦ every 60 ms for 1.2 s, after a 0.5 s settle.
{
  const p = await instance({ sampleRate: SR, values: profile.dry({ phoneme: "AA" }) })
  p.noteOn(60, 100)
  const parts = [p.render(S(0.5))[0]]
  const seq = ["EE", "OO", "AA"]
  for (let i = 0; i < 20; i++) { profile.setPhoneme(p, seq[i % 3]); parts.push(p.render(S(0.06))[0]) }
  parts.push(p.render(S(0.5))[0]); p.noteOff(60); parts.push(p.render(S(0.4))[0])
  const out = Float32Array.from(parts.flatMap((x) => [...x]))
  wav(`${outDir}/fast_switch.wav`, out, SR)
  log.clips.fast_switch = { settle: 0.5, step: 0.06, count: 20 }
}

// 4. Defaults: the plugin as it ships, sustained AA at C4 (vibrato etc. on).
{
  const p = await instance({ sampleRate: SR, values: profile.defaults ? profile.defaults() : {} })
  p.noteOn(60, 100); const [a] = p.render(S(2)); p.noteOff(60); const [b] = p.render(S(1))
  const out = new Float32Array(a.length + b.length); out.set(a); out.set(b, a.length)
  wav(`${outDir}/defaults_C4.wav`, out, SR)
}

// 5. CPU: 1 voice and 4 voices, 10 s each, 128-sample blocks, warm-up first.
for (const voices of [1, 4]) {
  const p = await instance({ sampleRate: SR, values: profile.cpu(voices) })
  const keys = [60, 64, 67, 71].slice(0, voices)
  keys.forEach((k) => p.noteOn(k, 100))
  p.render(S(2))
  const before = p.stats().processMs
  p.render(S(10))
  const ms = p.stats().processMs - before
  log.cpu[`voices_${voices}`] = { realtimePercent: (ms / 10000) * 100, maxBlockMs: p.stats().maxBlockMs }
}

// 5b. CPU, worst case: 4 voices while everything moves (phoneme every 50 ms, tenseness
// sweeping), so targets, smoothing and coefficients are rebuilt all the time.
{
  const p = await instance({ sampleRate: SR, values: profile.cpu(4) })
  ;[60, 64, 67, 71].forEach((k) => p.noteOn(k, 100))
  const seq = ["AA", "EE", "OO"]
  let before = 0
  for (let i = 0; i < 240; i++) {
    profile.setPhoneme(p, seq[i % 3])
    profile.setTenseness(p, (i % 40) / 39)
    if (i === 40) before = p.stats().processMs // after a 2 s warm-up
    p.render(S(0.05))
  }
  const ms = p.stats().processMs - before
  log.cpu.voices_4_moving = { realtimePercent: (ms / 10000) * 100, maxBlockMs: p.stats().maxBlockMs }
}

// 6. Robustness: random block sizes 1..4096 and the extremes, all phonemes, all notes, with automation.
{
  let seed = 7
  const rnd = () => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x7fffffff
  for (const sizes of [() => 1, () => 4096, () => 1 + Math.floor(rnd() * 4096)]) {
    const p = await instance({ sampleRate: SR, values: profile.defaults ? profile.defaults() : {} })
    for (let k = 0; k < 40; k++) {
      p.noteOn(24 + Math.floor(rnd() * 84), 1 + Math.floor(rnd() * 127))
      profile.randomize(p, rnd)
      p.render(S(0.05), sizes)
      if (rnd() < 0.5) p.noteOff(24 + Math.floor(rnd() * 84))
    }
    p.reset(); p.render(4096, sizes)
  }
}

// 7. Custom state: phrase path, and memory growth per state change (audio thread, §2/§5).
if (profile.phraseState) {
  const p = await instance({ sampleRate: SR, values: profile.phraseValues(), state: profile.phraseState(0) })
  const pagesAfterInit = p.dsp.memory.buffer.byteLength / 65536
  const steps = []
  for (let i = 0; i < 8; i++) { p.noteOn(60, 100); p.render(S(0.1)); steps.push(profile.readStep ? profile.readStep(p) : null); p.noteOff(60); p.render(S(0.05)) }
  const before = p.dsp.memory.buffer.byteLength / 65536
  for (let i = 0; i < 20000; i++) { p.setState(profile.phraseState(i)); if (i % 50 === 0) p.render(128) }
  const after = p.dsp.memory.buffer.byteLength / 65536
  log.state = { pagesAfterInit, pagesBeforeStateLoop: before, pagesAfter20000StateChanges: after, autoAdvanceSteps: steps }
}
log.violations = [...violations]
writeFileSync(`${outDir}/log.json`, JSON.stringify(log, null, 1))
console.log(JSON.stringify(log, null, 1))
