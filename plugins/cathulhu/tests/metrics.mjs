// The gates' distances are new analysers, so each is checked on signals with known
// answers before anything trusts it (AGENTS.md; docs/cathulhu/design.md §9).

import assert from "node:assert/strict"
import { test } from "node:test"

import { rng } from "./signals.mjs"

await import(new URL("../metrics.js", import.meta.url).href)
const M = globalThis.CathulhuMetrics

const RATE = 48000
const noise = (seconds, seed = 1) => {
  const random = rng(seed)
  return Float32Array.from({ length: Math.round(seconds * RATE) }, () => random() * 2 - 1)
}
const tone = (hz, seconds) => Float32Array.from({ length: Math.round(seconds * RATE) }, (_, i) => 0.5 * Math.sin((2 * Math.PI * hz * i) / RATE))

test("MR-STFT: 0 for identical signals, |1 − g| + |ln g| for a gain g, monotonic in added noise", () => {
  const x = noise(1)
  assert.equal(M.mrstft(x, x), 0)
  for (const g of [0.5, 2]) {
    const expected = Math.abs(1 - g) + Math.abs(Math.log(g))
    const measured = M.mrstft(x, x.map((s) => s * g))
    assert.ok(Math.abs(measured - expected) / expected < 0.02, `gain ${g}: ${measured} vs ${expected}`)
  }
  const y = tone(440, 1)
  const extra = noise(1, 9)
  let previous = 0
  for (const level of [0.001, 0.01, 0.1]) {
    const d = M.mrstft(y, y.map((s, i) => s + level * extra[i]))
    assert.ok(d > previous, `noise ${level}: ${d} after ${previous}`)
    previous = d
  }
})

test("LSD: a 6 dB gain change on broadband noise measures 6.0 dB", () => {
  const x = noise(1)
  const d = M.lsd(x, x.map((s) => s * 0.5))
  assert.ok(Math.abs(d - 6.02) < 0.05, `${d} dB`)
  assert.equal(M.lsd(x, x), 0)
})

test("attack time: a linear ramp of T measures 0.8 T (10 % → 90 %)", () => {
  for (const ms of [10, 50, 200]) {
    const x = tone(1000, 0.5).map((s, i) => s * Math.min(1, i / ((ms / 1000) * RATE)))
    const measured = M.attackTime(x, RATE)
    assert.ok(Math.abs(measured - 0.8 * ms) <= 1.5, `${ms} ms ramp: ${measured} ms`)
  }
})

test("smear: noise bursts with a Gaussian edge rise like the noiseless edge (and 1.687 σ when the 2 ms window is negligible)", () => {
  // Amplitude exp(−t²/2σ²) before the peak: 10 % → 90 % takes σ(√(2 ln 10) − √(2 ln(1/0.9))) = 1.687 σ.
  // The metric reads a 2 ms RMS, which widens short edges; a 6 kHz tone under the same
  // edge gives the metric's own noiseless answer.
  const edge = (sigmaMs) => {
    const sigma = (sigmaMs / 1000) * RATE
    const peakAt = 0.2 * RATE
    return (i) => (i < peakAt ? Math.exp(-((i - peakAt) ** 2) / (2 * sigma * sigma)) : 1)
  }
  for (const sigmaMs of [2, 10, 30]) {
    const shape = edge(sigmaMs)
    const noiseless = M.smear(tone(6000, 0.5).map((s, i) => s * shape(i)), RATE)
    const errors = [3, 4, 5, 6, 7].map((seed) => M.smear(noise(0.5, seed).map((s, i) => s * shape(i)), RATE) - noiseless)
    const meanError = errors.reduce((a, b) => a + b, 0) / errors.length
    assert.ok(Math.abs(meanError) <= Math.max(1, 0.1 * noiseless), `σ ${sigmaMs} ms: noise reads ${meanError.toFixed(2)} ms off the noiseless ${noiseless.toFixed(2)} ms`)
    if (sigmaMs >= 10) assert.ok(Math.abs(noiseless - 1.687 * sigmaMs) <= 0.05 * 1.687 * sigmaMs, `σ ${sigmaMs} ms: ${noiseless} vs ${1.687 * sigmaMs}`)
  }
})
