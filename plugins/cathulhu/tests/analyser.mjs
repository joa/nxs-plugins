// Phase A gates: the analyser recovers known parameters from synthetic signals
// (docs/cathulhu/design.md §9, Phase A). Tolerances are the design's; they are not
// tuned to pass. Run by test.mjs, and on its own with `node --test tests/analyser.mjs`.

import assert from "node:assert/strict"
import { test } from "node:test"

import { concat, harmonic, midiHz, mix, partials, randomAmps, rng, shapedNoise } from "./signals.mjs"

await import(new URL("../metrics.js", import.meta.url).href)
await import(new URL("../learn.js", import.meta.url).href)
const L = globalThis.CathulhuLearn

const RATE = 48000
const cents = (a, b) => 1200 * Math.log2(a / b)
const median = (values) => {
  const v = [...values].sort((a, b) => a - b)
  return v[Math.floor(v.length / 2)]
}
/** Frames well inside the signal (the window never hangs over an edge). */
const steadyFrames = (model, from = 0.1, to = 0.1) => {
  const frames = []
  model.times.forEach((t, f) => {
    if (t >= from && t <= model.duration - to) frames.push(f)
  })
  return frames
}

async function frameModel(x, options = {}) {
  const analysis = await L.analyse(x, RATE, options)
  return { analysis, model: L.frameModel(analysis) }
}

test("A1: harmonic tones: f0 within 1 cent, harmonics above −40 dB within 0.5 dB", async () => {
  const report = []
  for (const f0 of [55, 110, 440, 1760]) {
    const random = rng(f0)
    const amps = randomAmps(random, Math.min(40, Math.floor((RATE * 0.45) / f0)))
    const x = harmonic({ f0, amps, seconds: 1 })
    const { analysis, model } = await frameModel(x)
    assert.equal(analysis.tier, "H", `${f0} Hz is a note`)
    const s = model.sources[0]
    const frames = steadyFrames(model)
    const f0Error = median(frames.map((f) => Math.abs(cents(s.f0[f], f0))))
    const top = 20 * Math.log10(Math.max(...amps))
    let worst = 0
    amps.forEach((a, i) => {
      const truth = 20 * Math.log10(a)
      if (truth < top - 40 || i >= s.K) return
      const measured = median(frames.map((f) => s.amp[f * s.K + i]))
      worst = Math.max(worst, Math.abs(measured - truth))
    })
    report.push(`${f0} Hz: f0 ${f0Error.toFixed(3)} c, worst harmonic ${worst.toFixed(2)} dB`)
    assert.ok(f0Error <= 1, `${f0} Hz: f0 off by ${f0Error} cents`)
    assert.ok(worst <= 0.5, `${f0} Hz: a harmonic off by ${worst} dB`)
  }
  console.log(report.join("\n"))
})

test("A2: inharmonicity B within 10 % (2e-5 absolute at 0)", async () => {
  const report = []
  for (const B of [0, 1e-4, 1e-3]) {
    const amps = randomAmps(rng(7), 30, 0.7)
    const x = harmonic({ f0: 220, amps, B, seconds: 1 })
    const { analysis } = await frameModel(x)
    const error = Math.abs(analysis.B - B)
    report.push(`B ${B}: fitted ${analysis.B.toExponential(3)}`)
    assert.ok(B === 0 ? error <= 2e-5 : error <= 0.1 * B, `B ${B}: fitted ${analysis.B}`)
  }
  console.log(report.join("\n"))
})

test("A3: vibrato ±50 cents at 5 Hz is tracked within 5 cents RMS", async () => {
  const f0 = 220
  const x = harmonic({ f0, amps: randomAmps(rng(9), 20), seconds: 1.5, vibrato: { cents: 50, hz: 5 } })
  const { model } = await frameModel(x)
  const s = model.sources[0]
  const frames = steadyFrames(model)
  // The truth at each frame centre.
  const truth = (t) => f0 * 2 ** ((50 * Math.sin(2 * Math.PI * 5 * t)) / 1200)
  const rms = Math.sqrt(frames.reduce((sum, f) => sum + cents(s.f0[f], truth(model.times[f])) ** 2, 0) / frames.length)
  console.log(`vibrato: ${rms.toFixed(2)} cents RMS`)
  assert.ok(rms <= 5, `${rms} cents RMS`)
})

test("A4: a bell of 8 partials: all found, within 2 cents, decay within 10 %", async () => {
  const bell = [
    { freq: 300, amp: 0.3, decayDb: 6 },
    { freq: 300 * 2.0, amp: 0.25, decayDb: 9 },
    { freq: 300 * 2.42, amp: 0.2, decayDb: 12 },
    { freq: 300 * 3.0, amp: 0.15, decayDb: 15 },
    { freq: 300 * 4.07, amp: 0.12, decayDb: 18 },
    { freq: 300 * 5.32, amp: 0.1, decayDb: 22 },
    { freq: 300 * 6.75, amp: 0.08, decayDb: 26 },
    { freq: 300 * 8.33, amp: 0.06, decayDb: 30 },
  ]
  const x = partials(bell, { seconds: 2 })
  const { analysis, model } = await frameModel(x, { tier: "I" })
  const { L: lanes, freq, amp } = model.lanes
  const report = []
  for (const p of bell) {
    // The lane whose median frequency is nearest.
    let best = -1
    let bestCents = Infinity
    for (let l = 0; l < lanes; l++) {
      const sounding = Array.from(model.times, (_, f) => f).filter((f) => amp[f * lanes + l] > -100)
      if (sounding.length < 20) continue
      const c = Math.abs(cents(median(sounding.map((f) => freq[f * lanes + l])), p.freq))
      if (c < bestCents) {
        bestCents = c
        best = l
      }
    }
    assert.ok(best >= 0 && bestCents <= 2, `${p.freq} Hz: nearest lane ${bestCents} cents away`)
    // Decay: slope of dB against time between 0.1 s and 1.5 s.
    const points = Array.from(model.times, (t, f) => [t, amp[f * lanes + best]]).filter(([t, a]) => t > 0.1 && t < 1.5 && a > -90)
    const n = points.length
    const mt = points.reduce((s, [t]) => s + t, 0) / n
    const ma = points.reduce((s, [, a]) => s + a, 0) / n
    const slope = points.reduce((s, [t, a]) => s + (t - mt) * (a - ma), 0) / points.reduce((s, [t]) => s + (t - mt) ** 2, 0)
    report.push(`${p.freq.toFixed(0)} Hz: ${bestCents.toFixed(2)} c, decay ${(-slope).toFixed(2)} dB/s (true ${p.decayDb})`)
    assert.ok(Math.abs(-slope - p.decayDb) <= 0.1 * p.decayDb, `${p.freq} Hz decays at ${-slope} dB/s, not ${p.decayDb}`)
  }
  void analysis
  console.log(report.join("\n"))
})

test("A5: noise band energies within 1.5 dB, time envelope within 1.5 dB RMS", async () => {
  const edges = L.BAND_EDGES
  const random = rng(11)
  const bandDb = Array.from({ length: L.NB }, (_, b) => -40 - 20 * random() - b * 0.5)
  const report = []
  for (const [name, envelope] of [
    ["steady", () => 1],
    ["exponential", (t) => 10 ** ((-20 * t) / 20)],
    ["gated", (t) => (t > 1 && t < 2 ? 1 : 0.1)],
  ]) {
    // 3 s: the truth is the nominal band power, and a short stretch of a narrow noise
    // band strays from it by itself (0.4 s of the 65 Hz band: ±0.8 dB). The first run
    // used 1.2 s and missed by 0.09 dB on exactly that; see docs/cathulhu/report.md.
    const x = shapedNoise({ edges, bandDb, envelope, seconds: 3, seed: 5 })
    const { model } = await frameModel(x, { tier: "N" })
    const offset = 0
    const frames = steadyFrames(model, 0.1, 0.1).filter((f) => {
      const t = model.times[f]
      return name !== "gated" || (Math.abs(t - 1) > 0.06 && Math.abs(t - 2) > 0.06)
    })
    // Energies are compared as power (mean over frames), not as a mean of dB: a short
    // frame's band power is a chi-square guess, and the mean of its log is biased low.
    const power = (d) => 10 ** (d / 10)
    const truth = (f, b) => bandDb[b] + 20 * Math.log10(envelope(model.times[f]))
    let worstBand = 0
    for (let b = 0; b < L.NB; b++) {
      if (edges[b + 1] > RATE * 0.45) continue
      const measured = frames.reduce((s, f) => s + power(model.noise[f * L.NB + b] + offset), 0)
      const expected = frames.reduce((s, f) => s + power(truth(f, b)), 0)
      worstBand = Math.max(worstBand, Math.abs(10 * Math.log10(measured / expected)))
    }
    // The time envelope: the level of all the noise, frame by frame.
    const timeErrors = frames.map((f) => {
      let measured = 0
      let expected = 0
      for (let b = 0; b < L.NB; b++) {
        if (edges[b + 1] > RATE * 0.45) continue
        measured += power(model.noise[f * L.NB + b] + offset)
        expected += power(truth(f, b))
      }
      return 10 * Math.log10(measured / expected)
    })
    const timeRms = Math.sqrt(timeErrors.reduce((s, e) => s + e * e, 0) / timeErrors.length)
    report.push(`${name}: worst band ${worstBand.toFixed(2)} dB, envelope ${timeRms.toFixed(2)} dB RMS`)
    assert.ok(worstBand <= 1.5, `${name}: a band is off by ${worstBand} dB`)
    assert.ok(timeRms <= 1.5, `${name}: the envelope is off by ${timeRms} dB RMS`)
  }
  console.log(report.join("\n"))
})

test("A6: chords mixed from known notes: every note within 20 cents in ≥ 90 % of chords", async () => {
  const random = rng(13)
  const shapes = [
    [0, 4, 7],
    [0, 3, 7],
    [0, 7],
    [0, 12],
    [0, 4, 7, 11],
    [0, 5, 9],
    [0, 3, 7, 10],
    [0, 4],
    [0, 7, 12],
    [0, 4, 7, 12],
  ]
  let good = 0
  let total = 0
  const failures = []
  for (let i = 0; i < 30; i++) {
    const shape = shapes[i % shapes.length]
    const root = 45 + Math.floor(random() * 20)
    const notes = shape.map((s) => root + s)
    const x = mix(...notes.map((m, j) => harmonic({ f0: midiHz(m), amps: randomAmps(rng(100 * i + j), 20), seconds: 1.5, phaseSeed: i * 10 + j })))
    const analysis = await L.analyse(x, RATE)
    const found = analysis.poly.sources.map((s) => s.f0)
    const ok = notes.every((m) => found.some((f) => Math.abs(cents(f, midiHz(m))) <= 20)) && found.length === notes.length
    total++
    if (ok) good++
    else failures.push(`[${shape}] on ${root}: found ${found.map((f) => (69 + 12 * Math.log2(f / 440)).toFixed(2)).join(", ")}`)
  }
  console.log(`chords: ${good}/${total} exact\n  ${failures.join("\n  ")}`)
  assert.ok(good / total >= 0.9, `${good}/${total}`)
})

test("A7: the tier is right for ≥ 90 % of each synthetic class (20 per class)", async () => {
  const random = rng(17)
  const classes = {
    H: (i) => {
      const f0 = midiHz(36 + Math.floor(random() * 48))
      const amps = randomAmps(rng(i), Math.min(30, Math.floor((RATE * 0.45) / f0)), 0.5 + random())
      const tone = harmonic({ f0, amps, seconds: 1.5, decayDb: random() * 10, B: random() < 0.3 ? 1e-4 : 0 })
      return i % 3 ? tone : mix(tone, shapedNoise({ edges: L.BAND_EDGES, bandDb: L.BAND_EDGES.slice(1).map(() => -55), seconds: 1.5, seed: i }))
    },
    I: (i) => {
      const base = 150 + random() * 600
      const ratios = [1, 2.76, 5.4, 8.93, 13.34, 1.58, 3.9].slice(0, 4 + (i % 4))
      return partials(ratios.map((r, j) => ({ freq: base * r * (1 + 0.01 * random()), amp: 0.3 / (j + 1), decayDb: 4 + 6 * j })), { seconds: 2, phaseSeed: i })
    },
    C: (i) => {
      const root = 40 + Math.floor(random() * 24)
      const shape = [[0, 4, 7], [0, 3, 7], [0, 4, 7, 11], [0, 5, 9], [0, 7, 16]][i % 5]
      return mix(...shape.map((s, j) => harmonic({ f0: midiHz(root + s), amps: randomAmps(rng(i * 7 + j), 15), seconds: 1.5, phaseSeed: i * 7 + j })))
    },
    N: (i) => {
      const bandDb = L.BAND_EDGES.slice(1).map((_, b) => -30 - Math.abs(b - (5 + (i % 12))) * 3)
      const decay = 30 + random() * 60
      return shapedNoise({ edges: L.BAND_EDGES, bandDb, seconds: 0.8, envelope: (t) => Math.min(1, t / 0.002) * 10 ** ((-decay * t) / 20), seed: i })
    },
    G: (i) => {
      // A short phrase: different notes in sequence.
      const notes = Array.from({ length: 4 }, () => 48 + Math.floor(random() * 24))
      return concat(...notes.map((m, j) => harmonic({ f0: midiHz(m), amps: randomAmps(rng(i * 5 + j), 12), seconds: 0.3, decayDb: 20, phaseSeed: j })))
    },
  }
  const report = []
  const failures = []
  for (const [tier, make] of Object.entries(classes)) {
    let right = 0
    const wrong = {}
    for (let i = 0; i < 20; i++) {
      const analysis = await L.analyse(L.prepare(make(i), RATE).x, RATE)
      // A chord is coded as one sound unless asked otherwise (E2): "c" is the C class.
      if (analysis.tier === tier || (tier === "C" && analysis.tier === "c")) right++
      else wrong[analysis.tier] = (wrong[analysis.tier] ?? 0) + 1
    }
    report.push(`${tier}: ${right}/20 (else ${JSON.stringify(wrong)})`)
    if (right < 18) failures.push(tier)
  }
  console.log(report.join("\n"))
  assert.deepEqual(failures, [])
})
