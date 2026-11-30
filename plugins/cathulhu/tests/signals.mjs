// Synthetic signals with known parameters, for the Phase A analyser gates
// (docs/cathulhu/design.md §9). Everything is seeded, so a failure reproduces.

/** A seeded uniform random source in [0, 1) (mulberry32). */
export function rng(seed) {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/**
 * A harmonic tone. `amps[k-1]` is harmonic k's amplitude; the frequency of harmonic k
 * is k·f0·√(1 + B k²); optional vibrato { cents, hz }; optional per-harmonic decay
 * (dB per second); optional attack in seconds (linear).
 */
export function harmonic({ f0, amps, seconds = 1, rate = 48000, B = 0, vibrato = null, decayDb = 0, attack = 0.005, phaseSeed = 1 }) {
  const n = Math.round(seconds * rate)
  const out = new Float32Array(n)
  const random = rng(phaseSeed)
  const phases = amps.map(() => random())
  const base = new Float64Array(n)
  let phase = 0
  for (let i = 0; i < n; i++) {
    const t = i / rate
    const cents = vibrato ? vibrato.cents * Math.sin(2 * Math.PI * vibrato.hz * t) : 0
    phase += (f0 * 2 ** (cents / 1200)) / rate
    base[i] = phase
  }
  amps.forEach((a, index) => {
    const k = index + 1
    const factor = k * Math.sqrt(1 + B * k * k)
    if (f0 * factor >= rate * 0.45) return
    for (let i = 0; i < n; i++) {
      const t = i / rate
      const env = Math.min(1, attack > 0 ? t / attack : 1) * 10 ** ((-decayDb * t) / 20)
      out[i] += a * env * Math.sin(2 * Math.PI * (factor * base[i] + phases[index]))
    }
  })
  return out
}

/** Free partials { freq, amp, decayDb (per second) } with a 2 ms attack. */
export function partials(list, { seconds = 2, rate = 48000, phaseSeed = 2 } = {}) {
  const n = Math.round(seconds * rate)
  const out = new Float32Array(n)
  const random = rng(phaseSeed)
  for (const p of list) {
    const phase = random()
    for (let i = 0; i < n; i++) {
      const t = i / rate
      out[i] += p.amp * Math.min(1, t / 0.002) * 10 ** ((-p.decayDb * t) / 20) * Math.sin(2 * Math.PI * (p.freq * t + phase))
    }
  }
  return out
}

/** In-place radix-2 FFT (for shaping noise only). */
function fft(re, im, inverse = false) {
  const n = re.length
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1
    for (; j & bit; bit >>= 1) j ^= bit
    j ^= bit
    if (i < j) {
      ;[re[i], re[j]] = [re[j], re[i]]
      ;[im[i], im[j]] = [im[j], im[i]]
    }
  }
  for (let size = 2; size <= n; size <<= 1) {
    const angle = ((inverse ? 2 : -2) * Math.PI) / size
    for (let start = 0; start < n; start += size) {
      for (let k = 0; k < size / 2; k++) {
        const c = Math.cos(angle * k)
        const s = Math.sin(angle * k)
        const a = start + k
        const b = a + size / 2
        const tr = re[b] * c - im[b] * s
        const ti = re[b] * s + im[b] * c
        re[b] = re[a] - tr
        im[b] = im[a] - ti
        re[a] += tr
        im[a] += ti
      }
    }
  }
  if (inverse) for (let i = 0; i < n; i++) (re[i] /= n), (im[i] /= n)
}

/**
 * Stationary noise whose power in each band [edges[b], edges[b+1]) is exactly
 * 10^(bandDb[b]/10) (mean-square units), shaped by brick-wall FFT filtering, then
 * multiplied by envelope(t) (amplitude). Bands without a level are silent.
 */
export function shapedNoise({ edges, bandDb, envelope = () => 1, seconds = 1, rate = 48000, seed = 3 }) {
  const n = 2 ** Math.ceil(Math.log2(seconds * rate))
  const out = new Float32Array(Math.round(seconds * rate))
  // Power per bin of a unit-magnitude spectrum after the inverse FFT: 2/n² per bin pair.
  const perBin = 2 / (n * n)
  const bandBins = new Float64Array(edges.length - 1)
  for (let k = 1; k < n / 2; k++) {
    const hz = (k * rate) / n
    for (let i = 0; i + 1 < edges.length; i++) if (hz >= edges[i] && hz < edges[i + 1] && bandDb[i] !== undefined && bandDb[i] !== null) bandBins[i]++
  }
  // Rebuild with per-band gains so each band has its target power.
  const re2 = new Float64Array(n)
  const im2 = new Float64Array(n)
  const random2 = rng(seed)
  for (let k = 1; k < n / 2; k++) {
    const hz = (k * rate) / n
    let b = -1
    for (let i = 0; i + 1 < edges.length; i++) if (hz >= edges[i] && hz < edges[i + 1]) b = i
    if (b < 0 || bandDb[b] === undefined || bandDb[b] === null) continue
    const gain = Math.sqrt(10 ** (bandDb[b] / 10) / (bandBins[b] * perBin))
    const phase = 2 * Math.PI * random2()
    re2[k] = gain * Math.cos(phase)
    im2[k] = gain * Math.sin(phase)
    re2[n - k] = re2[k]
    im2[n - k] = -im2[k]
  }
  fft(re2, im2, true)
  for (let i = 0; i < out.length; i++) out[i] = re2[i] * envelope(i / rate)
  return out
}

/** Sums signals of possibly different lengths. */
export function mix(...signals) {
  const out = new Float32Array(Math.max(...signals.map((s) => s.length)))
  for (const s of signals) for (let i = 0; i < s.length; i++) out[i] += s[i]
  return out
}

/** Concatenates signals. */
export function concat(...signals) {
  const out = new Float32Array(signals.reduce((s, x) => s + x.length, 0))
  let at = 0
  for (const s of signals) {
    out.set(s, at)
    at += s.length
  }
  return out
}

/** A random harmonic spectrum: k^−tilt rolloff with ±3 dB jitter, a few formant bumps. */
export function randomAmps(random, count, tilt = 1) {
  return Array.from({ length: count }, (_, i) => (0.5 / (i + 1) ** tilt) * 10 ** ((random() * 6 - 3) / 20))
}

export const midiHz = (m) => 440 * 2 ** ((m - 69) / 12)
