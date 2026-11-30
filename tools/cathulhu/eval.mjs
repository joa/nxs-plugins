// Cathulhu's Phase B gates and the E3 fits (docs/cathulhu/design.md §3, §9), on NSynth
// (CC BY 4.0) and FMA clips kept in ~/data/cathulhu, never in the repo.
//
//   node tools/cathulhu/eval.mjs split               # writes tools/cathulhu/split.json
//   node tools/cathulhu/eval.mjs fit                 # E3a–e on the dev half
//   node tools/cathulhu/eval.mjs notes [n]           # H gate, held-out half (wasm)
//   node tools/cathulhu/eval.mjs velocity            # velocity gate
//   node tools/cathulhu/eval.mjs chords [n]          # E2 and the C gate
//   node tools/cathulhu/eval.mjs mallets             # I gate
//   node tools/cathulhu/eval.mjs hits                # N gate (synthetic)
//   node tools/cathulhu/eval.mjs loops               # G gate (NSynth sequences, FMA clips)
//
// Results go to ~/data/cathulhu/results/<name>.json; a summary prints. Only the
// summary numbers enter docs/cathulhu/report.md.

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { fileURLToPath, pathToFileURL } from "node:url"

import { loadPlugin } from "../../scripts/harness.mjs"
import { readWav } from "./wav.mjs"

await import("../../plugins/cathulhu/metrics.js")
await import("../../plugins/cathulhu/learn.js")
const L = globalThis.CathulhuLearn
const M = globalThis.CathulhuMetrics

const DATA = `${homedir()}/data/cathulhu`
const NSYNTH = `${DATA}/nsynth/nsynth-test`
const RESULTS = `${DATA}/results`
const FMX = fileURLToPath(new URL("../../dist/cathulhu.fmx", import.meta.url))
const SPLIT = fileURLToPath(new URL("./split.json", import.meta.url))
const RATE = 16000
mkdirSync(RESULTS, { recursive: true })

const midiHz = (m) => 440 * 2 ** ((m - 69) / 12)
const median = (v) => {
  const s = [...v].filter(Number.isFinite).sort((a, b) => a - b)
  return s.length ? s[Math.floor(s.length / 2)] : NaN
}
const mean = (v) => v.reduce((a, b) => a + b, 0) / v.length
const fmt = (x, d = 2) => (Number.isFinite(x) ? x.toFixed(d) : "—")

// ── Data ──────────────────────────────────────────────────────────────────────

const examples = existsSync(`${NSYNTH}/examples.json`) ? JSON.parse(readFileSync(`${NSYNTH}/examples.json`, "utf8")) : {}
const byInstrument = new Map()
for (const [name, e] of Object.entries(examples)) {
  if (!byInstrument.has(e.instrument_str)) byInstrument.set(e.instrument_str, [])
  byInstrument.get(e.instrument_str).push({ name, pitch: e.pitch, velocity: e.velocity, family: e.instrument_family_str, source: e.instrument_source_str })
}
const note = (instrument, pitch, velocity) => byInstrument.get(instrument)?.find((n) => n.pitch === pitch && n.velocity === velocity)
const audio = (name) => readWav(`${NSYNTH}/audio/${name}.wav`).samples

function split() {
  // Alternate instruments within each family, so both halves hold every family.
  const families = new Map()
  for (const [instrument, notes] of [...byInstrument].sort()) {
    const family = `${notes[0].family}/${notes[0].source}`
    if (!families.has(family)) families.set(family, [])
    families.get(family).push(instrument)
  }
  const dev = []
  const held = []
  for (const list of families.values()) list.forEach((instrument, i) => (i % 2 ? held : dev).push(instrument))
  writeFileSync(SPLIT, JSON.stringify({ note: "NSynth test split, divided by instrument; dev fits defaults, held-out runs the gates.", dev, held }, null, 2) + "\n")
  console.log(`dev ${dev.length}, held-out ${held.length}`)
}
const halves = () => JSON.parse(readFileSync(SPLIT, "utf8"))

// ── Renders ───────────────────────────────────────────────────────────────────

/** Windowed-sinc resampling by `ratio` (pitch × ratio, length / ratio): the sampler. */
function sampler(x, ratio) {
  const taps = 32
  const cutoff = Math.min(1, 1 / ratio)
  const beta = 9
  const i0 = (v) => {
    let s = 1
    let t = 1
    for (let k = 1; k < 30; k++) {
      t *= (v / (2 * k)) ** 2
      s += t
    }
    return s
  }
  const norm = i0(beta)
  const out = new Float32Array(Math.floor(x.length / ratio))
  for (let n = 0; n < out.length; n++) {
    const pos = n * ratio
    const centre = Math.floor(pos)
    let s = 0
    for (let k = centre - taps + 1; k <= centre + taps; k++) {
      if (k < 0 || k >= x.length) continue
      const d = pos - k
      const w = Math.abs(d) >= taps ? 0 : i0(beta * Math.sqrt(1 - (d / taps) ** 2)) / norm
      const arg = Math.PI * d * cutoff
      s += x[k] * w * cutoff * (d === 0 ? 1 : Math.sin(arg) / arg)
    }
    out[n] = s
  }
  return out
}

/** The MUSHRA low anchor: the reference low-passed at 3.5 kHz (an 8th-order Butterworth, as 4 biquads). */
function lowAnchor(x, rate) {
  let y = Float64Array.from(x)
  const w0 = (2 * Math.PI * 3500) / rate
  for (let i = 0; i < 4; i++) {
    const q = 1 / (2 * Math.sin((Math.PI * (2 * i + 1)) / 16))
    const alpha = Math.sin(w0) / (2 * q)
    const c = Math.cos(w0)
    const a0 = 1 + alpha
    const b0 = (1 - c) / 2 / a0
    const b1 = (1 - c) / a0
    const a1 = (-2 * c) / a0
    const a2 = (1 - alpha) / a0
    let [x1, x2, y1, y2] = [0, 0, 0, 0]
    const out = new Float64Array(y.length)
    for (let n = 0; n < y.length; n++) {
      const v = b0 * y[n] + b1 * x1 + b0 * x2 - a1 * y1 - a2 * y2
      x2 = x1
      x1 = y[n]
      y2 = y1
      y1 = v
      out[n] = v
    }
    y = out
  }
  return Float32Array.from(y)
}

const DEFAULT_PARAMS = { 0: 0, 11: 0 } // Volume 0 dB, Hold off: the model plays its own life
/** Plays a learned model through the packed wasm: `key` held for `seconds`. */
async function play(bytes, key, velocity, seconds, values = {}, rate = RATE) {
  const plugin = await loadPlugin(FMX, { sampleRate: rate, state: { cathulhu: 1, model: L.toBase64(bytes) }, values: { ...DEFAULT_PARAMS, ...values } })
  plugin.noteOn(key, velocity)
  return plugin.render(Math.round(seconds * rate))[0]
}

/** Every metric of design §9 for a candidate against a reference (level-matched, common span). */
async function measure(reference, candidate, { f0 = true, rate = RATE } = {}) {
  // Both start at their onset (the first sample within 60 dB of the peak, less 2 ms):
  // the learner trims leading silence, the recordings and the sampler don't.
  const onset = (x) => {
    let peak = 0
    for (const s of x) peak = Math.max(peak, Math.abs(s))
    const i = x.findIndex((s) => Math.abs(s) >= peak * 1e-3)
    return Math.max(0, i - Math.round(0.002 * rate))
  }
  const ref = reference.subarray(onset(reference))
  const can = candidate.subarray(onset(candidate))
  const n = Math.min(ref.length, can.length)
  const r = ref.subarray(0, n)
  const c = M.levelMatch(r, can.subarray(0, n))
  const out = { mrstft: M.mrstft(r, c), lsd: M.lsd(r, c), attack: Math.abs(M.attackTime(r, rate) - M.attackTime(c, rate)), smear: Math.abs(M.smear(r, rate, rate > 20000 ? 2000 : 1000) - M.smear(c, rate, rate > 20000 ? 2000 : 1000)) }
  if (f0) out.f0 = await f0Error(r, c)
  return out
}

/** Median |cents| between YIN f0 tracks, over frames voiced in both. */
async function f0Error(a, b) {
  const hop = RATE * 0.005
  const frames = Math.floor(Math.min(a.length, b.length) / hop)
  const tick = async () => {}
  const ta = await L.yin(a, RATE, hop, frames, tick)
  const tb = await L.yin(b, RATE, hop, frames, tick)
  const errors = []
  for (let f = 0; f < frames; f++) if (ta.f0[f] && tb.f0[f] && ta.ap[f] < 0.2 && tb.ap[f] < 0.2) errors.push(Math.abs(1200 * Math.log2(tb.f0[f] / ta.f0[f])))
  return median(errors)
}

async function learnNote(x, options = {}) {
  return L.learn(x, RATE, { passes: 8, ...options })
}

// ── E3: fits on the dev half ──────────────────────────────────────────────────

/** Pairs (root, target) of the same instrument and velocity, Δ in ±12, ±24. */
function pairs(instruments, { perInstrument = 4, deltas = [-24, -12, 12, 24] } = {}) {
  const out = []
  for (const instrument of instruments) {
    const notes = byInstrument.get(instrument) ?? []
    const roots = notes.filter((n) => deltas.some((d) => note(instrument, n.pitch + d, n.velocity)))
    // Spread the roots over the instrument's range.
    roots.sort((a, b) => a.pitch - b.pitch)
    const step = Math.max(1, Math.floor(roots.length / perInstrument))
    for (let i = 0; i < roots.length && out.filter((p) => p.instrument === instrument).length < perInstrument; i += step) {
      const root = roots[i]
      for (const d of deltas) {
        const target = note(instrument, root.pitch + d, root.velocity)
        if (target) out.push({ instrument, root, target, delta: d })
      }
    }
  }
  return out
}

/** E3e alone: velocity rows of the dev half's acoustic and electronic instruments. */
async function fitVelocityOnly() {
  const { dev } = halves()
  const rows = []
  for (const instrument of dev) {
    const notes = byInstrument.get(instrument)
    if (notes[0].source === "synthetic") continue
    const pitches = new Map()
    for (const n of notes) {
      if (!pitches.has(n.pitch)) pitches.set(n.pitch, [])
      pitches.get(n.pitch).push(n)
    }
    for (const group of pitches.values()) {
      if (group.length < 2) continue
      for (const n of group) {
        const x = audio(n.name)
        rows.push({ instrument, pitch: n.pitch, velocity: n.velocity, rms: Math.sqrt(mean(Array.from(x, (s) => s * s))), tilt: tiltOf(x) })
      }
    }
  }
  const velocity = fitVelocity(rows)
  const path = `${RESULTS}/fit.json`
  const saved = existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {}
  writeFileSync(path, JSON.stringify({ ...saved, velocity }, null, 2))
  console.log(JSON.stringify(velocity, null, 2))
}

async function fit() {
  const { dev } = halves()
  const list = pairs(dev, { perInstrument: 3 })
  const learned = new Map()
  const grid = Array.from({ length: 11 }, (_, i) => i / 10)
  const alphaByFamily = new Map()
  const betaBest = []
  const attackRows = []
  let done = 0
  for (const p of list) {
    if (!learned.has(p.root.name)) {
      const x = audio(p.root.name)
      const result = await learnNote(x)
      learned.set(p.root.name, { result, x })
    }
    const { result } = learned.get(p.root.name)
    if (result.model.tier !== "H") continue
    const target = audio(p.target.name)
    const ratio = midiHz(p.target.pitch) / result.model.rootHz
    const seconds = target.length / RATE
    let best = { alpha: 0, lsd: Infinity }
    for (const alpha of grid) {
      const y = L.render(result.model, { rate: RATE, ratio, seconds, params: { follow: alpha } })
      const d = M.lsd(target, M.levelMatch(target, y))
      if (d < best.lsd) best = { alpha, lsd: d }
    }
    const family = p.root.family
    if (!alphaByFamily.has(family)) alphaByFamily.set(family, [])
    alphaByFamily.get(family).push(best.alpha)
    // β: noise follow, at the best α.
    let bestBeta = { beta: 0, lsd: Infinity }
    for (const beta of [0, 0.25, 0.5, 0.75, 1]) {
      const y = L.render(result.model, { rate: RATE, ratio, seconds, params: { follow: best.alpha, noiseFollow: beta } })
      const d = M.lsd(target, M.levelMatch(target, y))
      if (d < bestBeta.lsd) bestBeta = { beta, lsd: d }
    }
    betaBest.push(bestBeta.beta)
    // E3a: does the attack time move with pitch?
    attackRows.push({ family, delta: p.delta, root: M.attackTime(learned.get(p.root.name).x, RATE), target: M.attackTime(target, RATE) })
    if (++done % 10 === 0) console.log(`${done}/${list.length}`)
  }
  // E3e: velocity, on pitches with ≥ 2 velocities (acoustic and electronic instruments).
  const velocityRows = []
  for (const instrument of dev) {
    const notes = byInstrument.get(instrument)
    if (notes[0].source === "synthetic") continue
    const pitches = new Map()
    for (const n of notes) {
      if (!pitches.has(n.pitch)) pitches.set(n.pitch, [])
      pitches.get(n.pitch).push(n)
    }
    for (const group of pitches.values()) {
      if (group.length < 2) continue
      for (const n of group) {
        const x = audio(n.name)
        const spectrum = tiltOf(x)
        velocityRows.push({ instrument, pitch: n.pitch, velocity: n.velocity, rms: Math.sqrt(mean(Array.from(x, (s) => s * s))), tilt: spectrum })
      }
    }
  }
  const velocity = fitVelocity(velocityRows)
  const alphas = [...alphaByFamily.values()].flat()
  const summary = {
    pairs: list.length,
    alphaMedian: median(alphas),
    alphaByFamily: Object.fromEntries([...alphaByFamily].map(([f, v]) => [f, { n: v.length, median: median(v) }])),
    betaMedian: median(betaBest),
    betaCounts: Object.fromEntries([0, 0.25, 0.5, 0.75, 1].map((b) => [b, betaBest.filter((x) => x === b).length])),
    attack: attackSummary(attackRows),
    velocity,
  }
  writeFileSync(`${RESULTS}/fit.json`, JSON.stringify(summary, null, 2))
  console.log(JSON.stringify(summary, null, 2))
}

/** Spectral tilt in dB per octave of the loudest 0.5 s, by a log-log fit of the 1/3-octave band levels above 100 Hz. */
function tiltOf(x) {
  const size = 4096
  const { frames, bins, mag } = M.stft(x.subarray(0, Math.min(x.length, RATE)), size, size / 2)
  const power = new Float64Array(bins)
  for (let f = 0; f < frames; f++) for (let k = 0; k < bins; k++) power[k] += mag[f * bins + k] ** 2
  const points = []
  for (let centre = 125; centre < 7000; centre *= 2 ** (1 / 3)) {
    const lo = Math.round((centre / 2 ** (1 / 6) / RATE) * size)
    const hi = Math.round((centre * 2 ** (1 / 6) / RATE) * size)
    let s = 0
    for (let k = lo; k <= hi; k++) s += power[k]
    if (s > 0) points.push([Math.log2(centre), 10 * Math.log10(s)])
  }
  const mx = mean(points.map((p) => p[0]))
  const my = mean(points.map((p) => p[1]))
  return points.reduce((s, [x, y]) => s + (x - mx) * (y - my), 0) / points.reduce((s, [x]) => s + (x - mx) ** 2, 0)
}

/** Velocity fits: gain exponent λ (level ∝ v^λ) and tilt per 6 dB of gain, within (instrument, pitch). */
function fitVelocity(rows) {
  const groups = new Map()
  for (const r of rows) {
    const key = `${r.instrument}/${r.pitch}`
    if (!groups.has(key)) groups.set(key, [])
    groups.get(key).push(r)
  }
  const lambdas = []
  const tilts = []
  for (const group of groups.values()) {
    group.sort((a, b) => a.velocity - b.velocity)
    for (let i = 1; i < group.length; i++) {
      const a = group[0]
      const b = group[i]
      const gainDb = 20 * Math.log10(b.rms / a.rms)
      const velocityDb = 20 * Math.log10(b.velocity / a.velocity)
      if (velocityDb < 3) continue
      lambdas.push(gainDb / velocityDb)
      // NSynth notes are level-normalised (λ comes out near 0), so the tilt is fitted
      // per 6 dB of velocity, not of measured gain.
      tilts.push((b.tilt - a.tilt) / (velocityDb / 6))
    }
  }
  const ci = (v) => {
    const s = [...v].sort((a, b) => a - b)
    return [s[Math.floor(0.25 * (s.length - 1))], s[Math.floor(0.75 * (s.length - 1))]]
  }
  return { n: lambdas.length, lambda: median(lambdas), lambdaIqr: ci(lambdas), tiltPer6dB: median(tilts), tiltIqr: ci(tilts), tiltN: tilts.length }
}

function attackSummary(rows) {
  // Ratio of target to root attack time against the pitch ratio: a sampler scales it by 2^(−Δ/12).
  const logRatios = rows.filter((r) => r.root > 0.5 && r.target > 0.5).map((r) => ({ delta: r.delta, ratio: Math.log2(r.target / r.root) }))
  const slope = logRatios.reduce((s, r) => s + r.delta * r.ratio, 0) / logRatios.reduce((s, r) => s + r.delta * r.delta, 0)
  return { n: logRatios.length, octavesPerOctave: slope * 12, note: "0: attack time stays fixed with pitch; −1: it scales like a sampler" }
}

// ── Gates ─────────────────────────────────────────────────────────────────────

async function notes(limit = Infinity) {
  const { held } = halves()
  const list = pairs(held, { perInstrument: 3 }).slice(0, limit)
  const rows = []
  const learned = new Map()
  for (const p of list) {
    if (!learned.has(p.root.name)) {
      const x = audio(p.root.name)
      const result = await learnNote(x)
      const root = await play(result.bytes, Math.round(69 + 12 * Math.log2(result.model.rootHz / 440)), p.root.velocity, x.length / RATE)
      const at = await measure(x, root)
      const anchor = await measure(x, lowAnchor(x, RATE), { f0: false })
      learned.set(p.root.name, { result, x })
      rows.push({ kind: "root", instrument: p.instrument, family: p.root.family, source: p.root.source, tier: result.model.tier, bytes: result.bytes.length, epsilon: result.epsilon, ...prefix(at, "c_"), ...prefix(anchor, "a_") })
    }
    const { result, x } = learned.get(p.root.name)
    const target = audio(p.target.name)
    const y = await play(result.bytes, p.target.pitch, p.root.velocity, target.length / RATE)
    const s = sampler(x, 2 ** (p.delta / 12))
    rows.push({ kind: "away", delta: p.delta, instrument: p.instrument, family: p.root.family, source: p.root.source, tier: result.model.tier, ...prefix(await measure(target, y), "c_"), ...prefix(await measure(target, s), "s_") })
    process.stdout.write(".")
  }
  writeFileSync(`${RESULTS}/notes.json`, JSON.stringify(rows, null, 2))
  summariseNotes(rows)
}

const prefix = (o, p) => Object.fromEntries(Object.entries(o).map(([k, v]) => [p + k, v]))

function summariseNotes(rows, title = "H notes") {
  console.log(`\n${title}`)
  for (const source of ["acoustic|electronic", "synthetic"]) {
    const pick = (r) => new RegExp(`^(${source})$`).test(r.source)
    const roots = rows.filter((r) => r.kind === "root" && pick(r))
    if (!roots.length) continue
    const asH = roots.filter((r) => r.tier === "H")
    console.log(`  ${source}: ${roots.length} roots (${asH.length} learned as H; tiers ${JSON.stringify(count(roots.map((r) => r.tier)))})`)
    console.log(
      `   root: MR-STFT ${fmt(median(roots.map((r) => r.c_mrstft)))} vs anchor ${fmt(median(roots.map((r) => r.a_mrstft)))} (below anchor ${share(roots, (r) => r.c_mrstft < r.a_mrstft)}), LSD ${fmt(median(roots.map((r) => r.c_lsd)))} dB, f0 ${fmt(median(roots.map((r) => r.c_f0)))} c, attack ${fmt(median(roots.map((r) => r.c_attack)))} ms, smear ${fmt(median(roots.map((r) => r.c_smear)))} ms`,
    )
    for (const delta of [-24, -12, 12, 24]) {
      const away = rows.filter((r) => r.kind === "away" && r.delta === delta && pick(r))
      if (!away.length) continue
      console.log(
        `   ${delta > 0 ? "+" : ""}${delta}: n ${away.length}  MR-STFT ${fmt(median(away.map((r) => r.c_mrstft)))} vs sampler ${fmt(median(away.map((r) => r.s_mrstft)))} (wins ${share(away, (r) => r.c_mrstft < r.s_mrstft)})  LSD ${fmt(median(away.map((r) => r.c_lsd)))} vs ${fmt(median(away.map((r) => r.s_lsd)))} (wins ${share(away, (r) => r.c_lsd < r.s_lsd)})  f0 ${fmt(median(away.map((r) => r.c_f0)))} c`,
      )
    }
  }
}
const count = (list) => list.reduce((m, x) => ((m[x] = (m[x] ?? 0) + 1), m), {})
const share = (list, test) => `${list.filter(test).length}/${list.length}`

async function velocity() {
  const { held } = halves()
  const rows = []
  for (const instrument of held) {
    const notes = byInstrument.get(instrument)
    if (notes[0].source === "synthetic") continue
    const pitches = new Map()
    for (const n of notes) {
      if (!pitches.has(n.pitch)) pitches.set(n.pitch, [])
      pitches.get(n.pitch).push(n)
    }
    for (const group of [...pitches.values()].filter((g) => g.length >= 2).slice(0, 3)) {
      group.sort((a, b) => a.velocity - b.velocity)
      const from = group[Math.floor(group.length / 2)]
      const x = audio(from.name)
      const result = await learnNote(x, { refVelocity: from.velocity })
      for (const to of group) {
        if (to === from) continue
        const target = audio(to.name)
        const key = Math.round(69 + 12 * Math.log2(result.model.rootHz / 440))
        const y = await play(result.bytes, key, to.velocity, target.length / RATE)
        // The same model with Vel→Bright at 0: does the measured tilt help at all?
        const flat = await play(result.bytes, key, to.velocity, target.length / RATE, { 13: 0 })
        // The gain-only sampler: the learned recording, rescaled (level matching does that).
        rows.push({ instrument, from: from.velocity, to: to.velocity, c: M.lsd(target, M.levelMatch(target, y)), c0: M.lsd(target, M.levelMatch(target, flat)), s: M.lsd(target, M.levelMatch(target, x)) })
      }
      process.stdout.write(".")
    }
  }
  writeFileSync(`${RESULTS}/velocity.json`, JSON.stringify(rows, null, 2))
  console.log(`\nvelocity: n ${rows.length}, LSD Cathulhu ${fmt(median(rows.map((r) => r.c)))} vs gain-only ${fmt(median(rows.map((r) => r.s)))} dB, wins ${share(rows, (r) => r.c < r.s)}; Vel→Bright off ${fmt(median(rows.map((r) => r.c0)))} dB (tilt helps in ${share(rows, (r) => r.c < r.c0)})`)
}

const SHAPES = [
  [0, 4, 7],
  [0, 3, 7],
  [0, 7],
  [0, 4, 7, 11],
  [0, 5, 9],
]

function mixNotes(names) {
  const signals = names.map((n) => {
    const x = audio(n)
    let peak = 0
    for (const s of x) peak = Math.max(peak, Math.abs(s))
    return x.map((s) => s / (peak || 1))
  })
  const out = new Float32Array(Math.max(...signals.map((s) => s.length)))
  for (const s of signals) for (let i = 0; i < s.length; i++) out[i] += s[i] / signals.length
  return out
}

async function chords(limit = 40) {
  const { held } = halves()
  const cases = []
  for (const instrument of held) {
    for (const n of byInstrument.get(instrument)) {
      for (const shape of SHAPES) {
        const ok = (d) => shape.every((s) => note(instrument, n.pitch + s + d, n.velocity))
        if (ok(0) && (ok(12) || ok(-12))) cases.push({ instrument, root: n.pitch, velocity: n.velocity, shape })
      }
    }
  }
  // A spread: every k-th case.
  const step = Math.max(1, Math.floor(cases.length / limit))
  const picked = cases.filter((_, i) => i % step === 0).slice(0, limit)
  const rows = []
  for (const c of picked) {
    const names = (d) => c.shape.map((s) => note(c.instrument, c.root + s + d, c.velocity)?.name)
    const x = mixNotes(names(0))
    const apart = await learnNote(x, { tier: "C", chord: "apart" })
    const one = await learnNote(x, { tier: "C", chord: "one" })
    const natural = apart.features
    const found = apart.model.sources.map((s) => s.rootHz)
    const truth = c.shape.map((s) => midiHz(c.root + s))
    const allFound = truth.every((t) => found.some((f) => Math.abs(1200 * Math.log2(f / t)) <= 50)) && found.length === truth.length
    const row = { ...c, family: byInstrument.get(c.instrument)[0].family, naturalTier: L.pickTier(natural), allFound, found: found.map((f) => +(69 + 12 * Math.log2(f / 440)).toFixed(2)) }
    const rootKey = (model) => Math.round(69 + 12 * Math.log2(model.rootHz / 440))
    row.root0 = {
      apart: await measure(x, await play(apart.bytes, rootKey(apart.model), c.velocity, x.length / RATE), { f0: false }),
      one: await measure(x, await play(one.bytes, rootKey(one.model), c.velocity, x.length / RATE), { f0: false }),
      anchor: await measure(x, lowAnchor(x, RATE), { f0: false }),
    }
    for (const d of [-12, 12, -24, 24]) {
      if (!names(d).every(Boolean)) continue
      const target = mixNotes(names(d))
      row[`d${d}`] = {
        apart: await measure(target, await play(apart.bytes, rootKey(apart.model) + d, c.velocity, target.length / RATE), { f0: false }),
        one: await measure(target, await play(one.bytes, rootKey(one.model) + d, c.velocity, target.length / RATE), { f0: false }),
        sampler: await measure(target, sampler(x, 2 ** (d / 12)), { f0: false }),
      }
    }
    rows.push(row)
    process.stdout.write(".")
  }
  writeFileSync(`${RESULTS}/chords.json`, JSON.stringify(rows, null, 2))
  console.log(`\nchords: ${rows.length}; multi-f0 found every note in ${share(rows, (r) => r.allFound)}; natural tier ${JSON.stringify(count(rows.map((r) => r.naturalTier)))}`)
  const at = (key, which, metric) => rows.filter((r) => r[key]).map((r) => r[key][which][metric])
  console.log(`  root: MR-STFT apart ${fmt(median(at("root0", "apart", "mrstft")))}, one ${fmt(median(at("root0", "one", "mrstft")))}, anchor ${fmt(median(at("root0", "anchor", "mrstft")))}; LSD apart ${fmt(median(at("root0", "apart", "lsd")))}, one ${fmt(median(at("root0", "one", "lsd")))}`)
  for (const key of ["d-24", "d-12", "d12", "d24"]) {
    const list = rows.filter((r) => r[key])
    if (!list.length) continue
    console.log(
      `  ${key.slice(1)}: n ${list.length} MR-STFT apart ${fmt(median(at(key, "apart", "mrstft")))}, one ${fmt(median(at(key, "one", "mrstft")))}, sampler ${fmt(median(at(key, "sampler", "mrstft")))}; LSD apart ${fmt(median(at(key, "apart", "lsd")))}, one ${fmt(median(at(key, "one", "lsd")))}, sampler ${fmt(median(at(key, "sampler", "lsd")))}; apart beats sampler ${share(list, (r) => r[key].apart.mrstft < r[key].sampler.mrstft)}, one beats sampler ${share(list, (r) => r[key].one.mrstft < r[key].sampler.mrstft)}`,
    )
  }
}

async function mallets() {
  const { held } = halves()
  const instruments = held.filter((i) => byInstrument.get(i)[0].family === "mallet")
  const list = pairs(instruments, { perInstrument: 6, deltas: [-12, 12] })
  const rows = []
  const learned = new Map()
  for (const p of list) {
    if (!learned.has(p.root.name)) {
      const x = audio(p.root.name)
      const result = await learnNote(x, { tier: "I" })
      const natural = await learnNote(x, { passes: 0 })
      const root = await play(result.bytes, Math.round(69 + 12 * Math.log2(result.model.rootHz / 440)), p.root.velocity, x.length / RATE)
      learned.set(p.root.name, { result, x })
      rows.push({ kind: "root", instrument: p.instrument, source: p.root.source, tier: natural.model.tier, ...prefix(await measure(x, root, { f0: false }), "c_"), ...prefix(await measure(x, lowAnchor(x, RATE), { f0: false }), "a_") })
    }
    const { result, x } = learned.get(p.root.name)
    const target = audio(p.target.name)
    const y = await play(result.bytes, p.target.pitch, p.root.velocity, target.length / RATE)
    rows.push({ kind: "away", delta: p.delta, instrument: p.instrument, source: p.root.source, ...prefix(await measure(target, y, { f0: false }), "c_"), ...prefix(await measure(target, sampler(x, 2 ** (p.delta / 12)), { f0: false }), "s_") })
    process.stdout.write(".")
  }
  writeFileSync(`${RESULTS}/mallets.json`, JSON.stringify(rows, null, 2))
  summariseNotes(
    rows.map((r) => ({ ...r, source: "acoustic" })),
    "I (mallets, forced to the I tier)",
  )
}

// ── N and G gates ─────────────────────────────────────────────────────────────

/** Onset times (s): spectral flux peaks on a 1024-point STFT, hop 128, as in learn.js. */
function onsetTimes(x, rate) {
  const size = 1024
  const hop = 128
  const { frames, bins, mag } = M.stft(x, size, hop)
  const flux = new Float64Array(frames)
  for (let f = 1; f < frames; f++) {
    let s = 0
    for (let k = 0; k < bins; k++) {
      const d = Math.log10(mag[f * bins + k] + 1e-9) - Math.log10(mag[(f - 1) * bins + k] + 1e-9)
      if (d > 0) s += d * mag[f * bins + k]
    }
    flux[f] = s
  }
  const peak = Math.max(...flux)
  const out = []
  for (let f = 1; f + 1 < frames; f++) {
    if (flux[f] < flux[f - 1] || flux[f] < flux[f + 1] || flux[f] < 0.15 * peak) continue
    const local = median(Array.from(flux.subarray(Math.max(0, f - 40), f + 40)))
    if (flux[f] > 2.5 * local && (!out.length || (f * hop) / rate - out[out.length - 1] > 0.05)) out.push(((f * hop) / rate))
  }
  return out
}

/** Median |Δt| (ms) from each reference onset to the nearest candidate onset, and how many are within 10 ms. */
function onsetError(reference, candidate, rate) {
  const a = onsetTimes(reference, rate)
  const b = onsetTimes(candidate, rate)
  if (!a.length || !b.length) return { median: NaN, within: 0, count: a.length }
  const d = a.map((t) => Math.min(...b.map((u) => Math.abs(u - t))) * 1000)
  return { median: median(d), within: d.filter((v) => v <= 10).length, count: a.length }
}

/** Synthetic hits: noise bursts with known band shapes and decays, some with body modes. */
async function hits() {
  const rows = []
  let seed = 7
  const random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296)
  for (let i = 0; i < 20; i++) {
    const n = Math.round(0.8 * RATE)
    const x = new Float32Array(n)
    const decay = 20 + 60 * random()
    // White noise through a resonant band, plus up to two decaying modes.
    const centre = 300 + 4000 * random()
    const q = 0.7 + 2 * random()
    const w0 = (2 * Math.PI * centre) / RATE
    const alpha = Math.sin(w0) / (2 * q)
    const [b0, a1, a2] = [alpha / (1 + alpha), (-2 * Math.cos(w0)) / (1 + alpha), (1 - alpha) / (1 + alpha)]
    let [x1, x2, y1, y2] = [0, 0, 0, 0]
    const modes = Array.from({ length: i % 3 }, () => ({ hz: 80 + 400 * random(), amp: 0.3 * random(), decay: 10 + 30 * random() }))
    for (let k = 0; k < n; k++) {
      const t = k / RATE
      const white = random() * 2 - 1
      const y = b0 * white - b0 * x2 - a1 * y1 - a2 * y2
      x2 = x1
      x1 = white
      y2 = y1
      y1 = y
      let s = y * Math.min(1, t / 0.001) * 10 ** ((-decay * t) / 20)
      for (const m of modes) s += m.amp * Math.sin(2 * Math.PI * m.hz * t) * Math.min(1, t / 0.001) * 10 ** ((-m.decay * t) / 20)
      x[k] = s
    }
    const learned = await learnNote(x)
    const prepared = learned.prepared.x
    const y = await play(learned.bytes, 60, 100, prepared.length / RATE)
    rows.push({ tier: learned.model.tier, ...prefix(await measure(prepared, y, { f0: false }), "c_"), ...prefix(await measure(prepared, lowAnchor(prepared, RATE), { f0: false }), "a_") })
    process.stdout.write(".")
  }
  writeFileSync(`${RESULTS}/hits.json`, JSON.stringify(rows, null, 2))
  console.log(
    `\nN (synthetic hits): n ${rows.length}, tiers ${JSON.stringify(count(rows.map((r) => r.tier)))}; MR-STFT ${fmt(median(rows.map((r) => r.c_mrstft)))} vs anchor ${fmt(median(rows.map((r) => r.a_mrstft)))} (below ${share(rows, (r) => r.c_mrstft < r.a_mrstft)}); attack ${fmt(median(rows.map((r) => r.c_attack)))} ms; smear ${fmt(median(rows.map((r) => r.c_smear)))} ms`,
  )
}

/** Loops and mixes at the root: NSynth sequences (known content) and FMA excerpts. */
async function loops() {
  const { held } = halves()
  const rows = []
  // Ten 10 s sequences of eight held-out notes, 1.25 s each with a 20 ms fade.
  let seed = 11
  const random = () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 4294967296)
  for (let s = 0; s < 10; s++) {
    const instrument = held[Math.floor(random() * held.length)]
    const notes = byInstrument.get(instrument)
    const out = new Float32Array(10 * RATE)
    const piece = Math.round(1.25 * RATE)
    for (let i = 0; i < 8; i++) {
      const n = notes[Math.floor(random() * notes.length)]
      const x = audio(n.name)
      let peak = 0
      for (let k = 0; k < piece; k++) peak = Math.max(peak, Math.abs(x[k]))
      for (let k = 0; k < piece; k++) out[i * piece + k] = (x[k] / (peak || 1)) * 0.5 * Math.min(1, (piece - k) / (0.02 * RATE))
    }
    rows.push(await loopRow(`sequence ${s} (${instrument})`, out, RATE))
    process.stdout.write(".")
  }
  const dir = `${DATA}/loops`
  for (const file of existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith(".wav")).sort() : []) {
    const { samples, rate } = readWav(`${dir}/${file}`)
    rows.push(await loopRow(`FMA ${file}`, samples, rate))
    process.stdout.write(".")
  }
  writeFileSync(`${RESULTS}/loops.json`, JSON.stringify(rows, null, 2))
  for (const kind of ["sequence", "FMA"]) {
    const list = rows.filter((r) => r.name.startsWith(kind))
    if (!list.length) continue
    console.log(
      `\nG ${kind}: n ${list.length}, tiers ${JSON.stringify(count(list.map((r) => r.tier)))}; MR-STFT ${fmt(median(list.map((r) => r.c_mrstft)))} vs 1.5 × anchor ${fmt(1.5 * median(list.map((r) => r.a_mrstft)))} (below 1.5 × anchor ${share(list, (r) => r.c_mrstft < 1.5 * r.a_mrstft)}); LSD ${fmt(median(list.map((r) => r.c_lsd)))} dB (≤ 10: ${share(list, (r) => r.c_lsd <= 10)}); onsets ${fmt(median(list.map((r) => r.onsets.median)))} ms median, ${list.reduce((s, r) => s + r.onsets.within, 0)}/${list.reduce((s, r) => s + r.onsets.count, 0)} within 10 ms; ε ${fmt(median(list.map((r) => r.epsilon)), 1)} dB, ${fmt(median(list.map((r) => r.bytes)), 0)} B`,
    )
  }
}

async function loopRow(name, x, rate) {
  const learned = await L.learn(x, rate, { passes: 8 })
  const prepared = learned.prepared.x
  const key = Math.round(69 + 12 * Math.log2(learned.model.rootHz / 440))
  const y = await play(learned.bytes, key, 100, prepared.length / rate, {}, rate)
  // The model plays at the key nearest its root; a non-integer root is off by < 50 cents,
  // so the reference is the model's own root pitch: play exactly at the root ratio.
  const c = await measure(prepared, y, { f0: false, rate })
  const a = await measure(prepared, lowAnchor(prepared, rate), { f0: false, rate })
  return { name, tier: learned.model.tier, bytes: learned.bytes.length, epsilon: learned.epsilon, ...prefix(c, "c_"), ...prefix(a, "a_"), onsets: onsetError(prepared, M.levelMatch(prepared, y), rate) }
}

export { audio, byInstrument, halves, lowAnchor, measure, midiHz, note, play, sampler }

const [command, arg] = process.argv.slice(2)
const commands = { hits, loops, split, fit, fitvelocity: fitVelocityOnly, notes: () => notes(arg ? +arg : Infinity), velocity, chords: () => chords(arg ? +arg : 40), mallets }
const main = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href
if (main && commands[command]) await commands[command]()
else if (main && command) console.error(`unknown command ${command}`)
