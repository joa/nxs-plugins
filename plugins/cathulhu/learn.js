// Cathulhu learns a sound: it analyses it into sinusoids and noise, picks a tier, thins
// the frames into breakpoints, refines them by analysis-by-synthesis and encodes the
// model into at most 48 000 bytes (docs/cathulhu/design.md).
//
// Everything runs in the UI, on the producer's machine, in chunks that yield (no
// workers). The node tests and tools/cathulhu load this same file, so the gates
// measure the analyser and the reference synth that ship.
//
// Needs metrics.js (CathulhuMetrics) loaded first.
;(function (root) {
  const M = root.CathulhuMetrics

  // ── Constants shared with the Rust decoder (plugins/cathulhu/src/model.rs) ──────
  const VERSION = 1
  const MAX_BYTES = 48000
  const MAX_SECONDS = 10
  const HOP_SECONDS = 0.005
  const NB = 20
  const MAX_HARMONICS = 128
  const MAX_LANES = 96
  const MAX_SOURCES = 6
  const FLOOR_DB = -120
  const TIERS = ["H", "I", "C", "N", "G", "c"] // "c": a chord kept as one sound
  const LANE_UNIT = 1 / 4096 // octaves, for lane frequencies
  const LANE_BASE_HZ = 16.351597831287414 // C0
  const MIDI0_HZ = 8.175798915643707

  /** Noise band edges in Hz: 20 bands evenly spaced on the ERB-number scale, 40 Hz–20 kHz. */
  const erb = (f) => 21.4 * Math.log10(1 + 0.00437 * f)
  const erbInverse = (e) => (10 ** (e / 21.4) - 1) / 0.00437
  const BAND_EDGES = Array.from({ length: NB + 1 }, (_, i) => erbInverse(erb(40) + ((erb(20000) - erb(40)) * i) / NB))

  const dB = (x) => (x > 0 ? 20 * Math.log10(x) : FLOOR_DB)
  const fromDb = (d) => (d <= FLOOR_DB ? 0 : 10 ** (d / 20))
  const clamp = (x, lo, hi) => (x < lo ? lo : x > hi ? hi : x)
  const nextPow2 = (n) => 2 ** Math.ceil(Math.log2(n))
  const median = (values) => {
    const v = Array.from(values).filter(Number.isFinite).sort((a, b) => a - b)
    return v.length ? v[Math.floor(v.length / 2)] : NaN
  }

  /** A pause that yields to the page every ~25 ms of work; a no-op in node. */
  function pacer(progress, pause) {
    let last = Date.now()
    return async (fraction) => {
      if (!pause) return
      if (Date.now() - last > 25) {
        progress?.(fraction)
        await pause()
        last = Date.now()
      }
    }
  }

  // ── Pitch: YIN (de Cheveigné & Kawahara 2002) with an FFT difference function ───

  /**
   * f0 and aperiodicity per hop. Searches 40 Hz to rate/4 (or `maxHz`). Returns
   * { f0: Float64Array (Hz, 0 when no dip), ap: Float64Array (cmnd at the dip) }.
   */
  async function yin(x, rate, hop, frames, tick, { minHz = 30, maxHz = Math.min(2500, rate / 4), threshold = 0.15 } = {}) {
    const tauMax = Math.ceil(rate / minHz)
    const tauMin = Math.max(2, Math.floor(rate / maxHz))
    const half = tauMax
    const n = nextPow2(half + tauMax + half)
    const f0 = new Float64Array(frames)
    const ap = new Float64Array(frames).fill(1)
    const ar = new Float64Array(n)
    const ai = new Float64Array(n)
    const br = new Float64Array(n)
    const bi = new Float64Array(n)
    const d = new Float64Array(tauMax + 1)
    const seg = new Float64Array(half + tauMax)
    for (let f = 0; f < frames; f++) {
      const start = Math.round(f * hop - (half + tauMax) / 2)
      for (let i = 0; i < half + tauMax; i++) {
        const j = start + i
        seg[i] = j >= 0 && j < x.length ? x[j] : 0
      }
      ar.fill(0)
      ai.fill(0)
      br.fill(0)
      bi.fill(0)
      for (let i = 0; i < half + tauMax; i++) ar[i] = seg[i]
      for (let i = 0; i < half; i++) br[i] = seg[i]
      M.fft(ar, ai)
      M.fft(br, bi)
      // r(τ) = Σ_j a[j+τ] b[j]: the inverse FFT of A · conj(B).
      for (let k = 0; k < n; k++) {
        const re = ar[k] * br[k] + ai[k] * bi[k]
        const im = ai[k] * br[k] - ar[k] * bi[k]
        ar[k] = re
        ai[k] = -im
      }
      M.fft(ar, ai)
      let e0 = 0
      for (let i = 0; i < half; i++) e0 += seg[i] * seg[i]
      let et = e0
      d[0] = 0
      let running = 0
      let best = -1
      let bestValue = Infinity
      let picked = -1
      const cmnd = new Float64Array(tauMax + 1)
      cmnd[0] = 1
      for (let tau = 1; tau <= tauMax; tau++) {
        et += seg[tau + half - 1] * seg[tau + half - 1] - seg[tau - 1] * seg[tau - 1]
        d[tau] = Math.max(0, e0 + et - (2 * ar[tau]) / n)
        running += d[tau]
        cmnd[tau] = running > 0 ? (d[tau] * tau) / running : 1
      }
      for (let tau = tauMin; tau < tauMax; tau++) {
        if (cmnd[tau] < bestValue) {
          bestValue = cmnd[tau]
          best = tau
        }
        if (picked < 0 && cmnd[tau] < threshold) {
          while (tau + 1 < tauMax && cmnd[tau + 1] < cmnd[tau]) tau++
          picked = tau
          break
        }
      }
      const tau = picked > 0 ? picked : best
      if (tau > 0 && e0 > 1e-12) {
        const a = cmnd[tau - 1]
        const b = cmnd[tau]
        const c = cmnd[tau + 1] ?? b
        const den = a - 2 * b + c
        const shift = den > 0 ? clamp((0.5 * (a - c)) / den, -0.5, 0.5) : 0
        f0[f] = rate / (tau + shift)
        ap[f] = b
      }
      await tick(f / frames)
    }
    return { f0, ap }
  }

  // ── Spectral peaks ──────────────────────────────────────────────────────────

  /**
   * A Blackman–Harris STFT with peak picking. Frames are centred on f · hop.
   * Returns per frame: peaks (freq Hz, amp linear sinusoid amplitude), the power
   * spectrum (mean-square units per bin) and the total power.
   */
  async function spectra(x, rate, hop, frames, windowLength, tick) {
    const w = M.window("bh", windowLength)
    let sumW = 0
    let sumW2 = 0
    for (const v of w) {
      sumW += v
      sumW2 += v * v
    }
    const size = nextPow2(windowLength) * (windowLength < 2048 ? 2 : 1)
    const bins = size / 2 + 1
    const re = new Float64Array(size)
    const im = new Float64Array(size)
    const out = []
    const binHz = rate / size
    const mainlobe = (4 * size) / windowLength // half-width of the BH main lobe in bins
    for (let f = 0; f < frames; f++) {
      const start = Math.round(f * hop - windowLength / 2)
      re.fill(0)
      im.fill(0)
      for (let i = 0; i < windowLength; i++) {
        const j = start + i
        if (j >= 0 && j < x.length) re[i] = x[j] * w[i]
      }
      M.fft(re, im)
      const power = new Float32Array(bins)
      const mag = new Float64Array(bins)
      let total = 0
      for (let k = 0; k < bins; k++) {
        const p = re[k] * re[k] + im[k] * im[k]
        mag[k] = Math.sqrt(p)
        // One-sided power in mean-square units (Parseval with the window's energy):
        // a sinusoid of amplitude A sums to A²/2 over its bins.
        power[k] = ((k === 0 || k === bins - 1 ? 1 : 2) * p) / (size * sumW2)
        total += power[k]
      }
      let max = 0
      for (let k = 0; k < bins; k++) if (mag[k] > max) max = mag[k]
      const floor = Math.max(max * 10 ** (-90 / 20), 1e-7 * sumW)
      const peaks = []
      for (let k = 2; k < bins - 2; k++) {
        const m = mag[k]
        if (m <= floor || m < mag[k - 1] || m <= mag[k + 1]) continue
        const a = 20 * Math.log10(mag[k - 1] + 1e-30)
        const b = 20 * Math.log10(m)
        const c = 20 * Math.log10(mag[k + 1] + 1e-30)
        const den = a - 2 * b + c
        const p = den < 0 ? clamp((0.5 * (a - c)) / den, -0.5, 0.5) : 0
        const peakDb = b - 0.25 * (a - c) * p
        const freq = (k + p) * binHz
        if (freq < 20 || freq > rate * 0.49) continue
        peaks.push({ freq, amp: (2 * 10 ** (peakDb / 20)) / sumW })
      }
      out.push({ peaks, power, total })
      await tick(f / frames)
    }
    // How one bin's power spreads over its neighbours: the window's power spectrum,
    // normalised to sum 1, out to twice the main lobe.
    re.fill(0)
    im.fill(0)
    for (let i = 0; i < windowLength; i++) re[i] = w[i]
    M.fft(re, im)
    const reach = Math.ceil(2 * mainlobe)
    const kernel = new Float64Array(2 * reach + 1)
    for (let d = -reach; d <= reach; d++) {
      const k = (d + size) % size
      kernel[d + reach] = re[k] * re[k] + im[k] * im[k]
    }
    const sum = kernel.reduce((s, v) => s + v, 0)
    for (let i = 0; i < kernel.length; i++) kernel[i] /= sum
    return { frames: out, size, binHz, mainlobe, kernel }
  }

  /**
   * The leakage matrix of the noise bands for one spectrogram: W[b][c] is the share
   * of band c's power (spread evenly over its bins) that the window smears into band
   * b's bins. Below about 150 Hz the bands are narrower than the main lobe, so a band
   * loses power to its neighbours and to the bins below 40 Hz.
   */
  function bandLeakage(spec, rate) {
    const { binHz, kernel } = spec
    const reach = (kernel.length - 1) / 2
    const ranges = []
    for (let b = 0; b < NB; b++) {
      const hi = Math.min(BAND_EDGES[b + 1], rate * 0.49)
      ranges.push(hi > BAND_EDGES[b] ? [Math.ceil(BAND_EDGES[b] / binHz), Math.floor(hi / binHz)] : null)
    }
    const W = Array.from({ length: NB }, () => new Float64Array(NB))
    for (let c = 0; c < NB; c++) {
      if (!ranges[c] || ranges[c][1] < ranges[c][0]) continue
      const [c0, c1] = ranges[c]
      const share = 1 / (c1 - c0 + 1)
      for (let j = c0; j <= c1; j++) {
        for (let d = -reach; d <= reach; d++) {
          const k = j + d
          const b = bandOf(k * binHz)
          if (b >= 0 && ranges[b] && k >= ranges[b][0] && k <= ranges[b][1]) W[b][c] += share * kernel[d + reach]
        }
      }
    }
    return W
  }

  /** Non-negative band powers P with W·P ≈ measured (Richardson–Lucy iterations). */
  function unleak(W, measured) {
    const P = Float64Array.from(measured)
    const column = new Float64Array(NB)
    for (let b = 0; b < NB; b++) for (let c = 0; c < NB; c++) column[c] += W[b][c]
    const predicted = new Float64Array(NB)
    for (let iteration = 0; iteration < 30; iteration++) {
      predicted.fill(0)
      for (let b = 0; b < NB; b++) for (let c = 0; c < NB; c++) predicted[b] += W[b][c] * P[c]
      for (let c = 0; c < NB; c++) {
        if (P[c] <= 0 || column[c] <= 0) continue
        let s = 0
        for (let b = 0; b < NB; b++) if (predicted[b] > 0) s += (W[b][c] * measured[b]) / predicted[b]
        P[c] *= s / column[c]
      }
    }
    return P
  }

  // ── Harmonic fit ─────────────────────────────────────────────────────────────

  /** The peak nearest `hz` within `tolerance` Hz, or null. Peaks are sorted by freq. */
  function nearest(peaks, hz, tolerance) {
    let lo = 0
    let hi = peaks.length - 1
    while (lo < hi) {
      const mid = (lo + hi) >> 1
      if (peaks[mid].freq < hz) lo = mid + 1
      else hi = mid
    }
    let best = null
    for (const i of [lo - 1, lo, lo + 1]) {
      const p = peaks[i]
      if (p && Math.abs(p.freq - hz) <= tolerance && (!best || Math.abs(p.freq - hz) < Math.abs(best.freq - hz))) best = p
    }
    return best
  }

  const stretch = (k, B) => k * Math.sqrt(1 + B * k * k)

  /** Matches harmonics of `f0` (with inharmonicity B) to a frame's peaks. */
  function matchHarmonics(peaks, f0, B, K, rate, tight = 0) {
    const found = []
    for (let k = 1; k <= K; k++) {
      const hz = f0 * stretch(k, B)
      if (hz > rate * 0.49) break
      // Loose while f0 is still being refined; tight (5 cents plus an eighth of a bin)
      // when deciding how much of the sound one f0 explains, so that the tempered
      // third of a chord (14 cents off the root's 5th harmonic) doesn't count.
      // (A negative `tight` asks for the loose share's 1.5 % plus |tight|.)
      const tolerance = tight > 0 ? Math.min(0.25 * f0, 0.003 * hz + tight) : tight < 0 ? Math.min(0.25 * f0, 0.015 * hz - tight) : Math.min(0.25 * f0, 0.03 * hz + 0.1 * f0)
      const p = nearest(peaks, hz, tolerance)
      found.push(p ? { k, freq: p.freq, amp: p.amp } : { k, freq: hz, amp: 0 })
    }
    return found
  }

  /** Least-squares f0 from matched harmonics, weighted by amplitude². */
  function refineF0(found, B) {
    let num = 0
    let den = 0
    for (const h of found) {
      if (!h.amp) continue
      const c = stretch(h.k, B)
      const weight = h.amp * h.amp
      num += weight * h.freq * c
      den += weight * c * c
    }
    return den > 0 ? num / den : 0
  }

  /** Fits B on the voiced frames by a grid search, re-fitting f0 per frame. */
  async function fitInharmonicity(frames, f0, voiced, rate, tick = async () => {}) {
    const candidates = [0]
    for (let e = -6; e <= -2.0001; e += 0.1) candidates.push(10 ** e)
    const used = []
    for (let f = 0; f < frames.length; f += 2) if (voiced[f]) used.push(f)
    const score = (B) => {
      let error = 0
      let weight = 0
      for (const f of used) {
        const found = matchHarmonics(frames[f].peaks, f0[f], B, 40, rate)
        const g = refineF0(found, B)
        if (!g) continue
        for (const h of found) {
          if (!h.amp) continue
          const w = h.amp * h.amp
          const cents = 1200 * Math.log2(h.freq / (g * stretch(h.k, B)))
          error += w * cents * cents
          weight += w
        }
      }
      return weight ? error / weight : Infinity
    }
    let best = 0
    let bestScore = score(0)
    for (const B of candidates) {
      await tick()
      const s = score(B)
      if (s < bestScore * 0.98) {
        best = B
        bestScore = s
      }
    }
    // Golden-section refinement in log B around the grid winner.
    if (best > 0) {
      let lo = Math.log10(best) - 0.1
      let hi = Math.log10(best) + 0.1
      for (let i = 0; i < 12; i++) {
        await tick()
        const a = lo + (hi - lo) * 0.382
        const b = lo + (hi - lo) * 0.618
        if (score(10 ** a) < score(10 ** b)) hi = b
        else lo = a
      }
      best = 10 ** ((lo + hi) / 2)
    }
    return best
  }

  // ── Partial tracking (McAulay–Quatieri style) ────────────────────────────────

  /**
   * Links peaks into tracks: each live track takes the nearest unclaimed peak within
   * max(1.5 %, 1.5 bins); unclaimed peaks above −70 dB re the frame's loudest start new
   * tracks; a track ends after 2 missed frames. Returns tracks { start, freq[], amp[] }.
   */
  async function track(frames, binHz, minDb = -70, tick = async () => {}) {
    const tracks = []
    let live = []
    for (let f = 0; f < frames.length; f++) {
      const frame = frames[f]
      if (f % 64 === 0) await tick()
      const peaks = frame.peaks
      const claimed = new Uint8Array(peaks.length)
      let loudest = 0
      for (const p of peaks) loudest = Math.max(loudest, p.amp)
      const next = []
      // Strongest tracks choose first.
      live.sort((a, b) => b.last - a.last)
      for (const t of live) {
        const hz = t.freq[t.freq.length - 1 - t.missed]
        const tol = Math.max(0.015 * hz, 1.5 * binHz)
        let pick = -1
        for (let i = 0; i < peaks.length; i++) {
          if (claimed[i]) continue
          const d = Math.abs(peaks[i].freq - hz)
          if (d <= tol && (pick < 0 || d < Math.abs(peaks[pick].freq - hz))) pick = i
        }
        if (pick >= 0) {
          claimed[pick] = 1
          // Fill a gap by interpolation.
          for (let g = t.missed; g > 0; g--) {
            t.freq.pop()
            t.amp.pop()
          }
          const lastHz = t.freq[t.freq.length - 1]
          const lastAmp = t.amp[t.amp.length - 1]
          for (let g = 1; g <= t.missed; g++) {
            const u = g / (t.missed + 1)
            t.freq.push(lastHz + (peaks[pick].freq - lastHz) * u)
            t.amp.push(lastAmp + (peaks[pick].amp - lastAmp) * u)
          }
          t.freq.push(peaks[pick].freq)
          t.amp.push(peaks[pick].amp)
          t.last = peaks[pick].amp
          t.missed = 0
          next.push(t)
        } else if (t.missed < 2) {
          t.freq.push(hz)
          t.amp.push(0)
          t.missed++
          next.push(t)
        } else {
          for (let g = 0; g < t.missed; g++) {
            t.freq.pop()
            t.amp.pop()
          }
          tracks.push(t)
        }
      }
      peaks.forEach((p, i) => {
        if (claimed[i] || dB(p.amp) < dB(loudest) + minDb) return
        next.push({ start: f, freq: [p.freq], amp: [p.amp], last: p.amp, missed: 0 })
      })
      live = next
    }
    for (const t of live) {
      for (let g = 0; g < t.missed; g++) {
        t.freq.pop()
        t.amp.pop()
      }
      tracks.push(t)
    }
    return tracks.filter((t) => t.freq.length > 0)
  }

  const trackEnergy = (t) => t.amp.reduce((s, a) => s + (a * a) / 2, 0)

  /**
   * What a track's frequency does over its loud frames (within 30 dB of its peak):
   * the 10th–90th percentile range as a ratio, and the median frame-to-frame
   * curvature |Δ²f| in bins. A sinusoid, even with vibrato, curves smoothly; a track
   * stitched from noise peaks jumps around by about a bin.
   */
  function trackShape(t, binHz) {
    const top = Math.max(...t.amp)
    const loud = []
    t.amp.forEach((a, i) => {
      if (a >= top * 0.0316) loud.push(i)
    })
    const sorted = loud.map((i) => t.freq[i]).sort((a, b) => a - b)
    const range = sorted.length ? sorted[Math.floor(0.9 * (sorted.length - 1))] / sorted[Math.floor(0.1 * (sorted.length - 1))] : Infinity
    const curvature = []
    for (let j = 2; j < loud.length; j++) {
      const [a, b, c] = [loud[j - 2], loud[j - 1], loud[j]]
      if (b === a + 1 && c === b + 1) curvature.push(Math.abs(t.freq[c] - 2 * t.freq[b] + t.freq[a]) / binHz)
    }
    return { range, jitter: curvature.length ? median(curvature) : 0 }
  }
  const SINUSOID_JITTER = 0.15

  // ── Multi-f0 by iterative estimate and cancel (the shape of Klapuri 2006) ─────

  /**
   * Finds up to `max` harmonic sources in a list of steady partials { freq, power }.
   * Each round picks the f0 with the highest harmonic salience, takes from each matched
   * partial at most the source's smoothed harmonic level (spectral smoothness), and
   * repeats on what is left.
   */
  function multiF0(partials, { max = MAX_SOURCES, minHz = 40, maxHz = 2100, total: soundPower } = {}) {
    const left = partials.map((p) => ({ freq: p.freq, power: p.power }))
    const total = soundPower ?? left.reduce((s, p) => s + p.power, 0)
    const sources = []
    const sorted = [...left].sort((a, b) => a.freq - b.freq)
    const original = sorted.map((p) => ({ ...p }))
    const strongest = Math.max(...original.map((p) => p.power), 0)
    const lookup = (hz) => nearest(sorted, hz, 0.03 * hz)
    for (let round = 0; round < max; round++) {
      let best = null
      for (let cents = 0; ; cents += 12.5) {
        const f0 = minHz * 2 ** (cents / 1200)
        if (f0 > maxHz) break
        // A note already found leaves only its leftovers near its own f0.
        if (sources.some((s) => Math.abs(1200 * Math.log2(f0 / s.f0)) < 60)) continue
        // A note must show its own fundamental. (Notes whose fundamental is missing
        // are then mistaken for their second harmonic; the report says so.)
        const fundamental = nearest(original, f0, 0.03 * f0)
        if (!fundamental || fundamental.power < strongest * 1e-3) continue
        // ... and be a harmonic sound: two more of its harmonics 2–8 present (within 1 %).
        let more = 0
        for (let k = 2; k <= 8; k++) if (nearest(original, f0 * k, 0.01 * f0 * k)) more++
        if (more < 2) continue
        let salience = 0
        let hits = 0
        for (let k = 1; k <= 20; k++) {
          const p = lookup(f0 * k)
          if (p && p.power > 0) {
            salience += ((f0 + 20) / (k * f0 + 320)) * Math.sqrt(p.power)
            hits++
          }
        }
        if (hits >= 1 && (!best || salience > best.salience)) best = { f0, salience }
      }
      if (!best) break
      // Refine f0 on the matched partials.
      let num = 0
      let den = 0
      for (let k = 1; k <= 20; k++) {
        const p = lookup(best.f0 * k)
        if (p && p.power > 0) {
          num += p.power * (p.freq / k)
          den += p.power
        }
      }
      const f0 = den ? num / den : best.f0
      // Harmonic levels, smoothed over neighbours, cap what this source takes.
      const levels = []
      for (let k = 1; k <= 40; k++) {
        const p = lookup(f0 * k)
        levels.push(p ? Math.sqrt(p.power) : 0)
      }
      let taken = 0
      for (let k = 1; k <= 40; k++) {
        const p = lookup(f0 * k)
        if (!p) continue
        const around = [levels[k - 2] ?? 0, levels[k - 1], levels[k] ?? 0]
        const smooth = Math.min(levels[k - 1], (around[0] + around[1] + around[2]) / (around[0] && around[2] ? 3 : 2))
        const take = Math.min(p.power, smooth * smooth * 1.0001)
        p.power -= take
        taken += take
      }
      if (taken < 0.03 * total) break
      sources.push({ f0, energy: taken })
    }
    // What the notes explain: every partial on any found note's harmonics (within
    // 1 %), against the sound's whole power.
    let covered = 0
    for (const p of original) {
      if (sources.some((s) => Math.abs(p.freq / s.f0 - Math.round(p.freq / s.f0)) * s.f0 <= 0.01 * p.freq && Math.round(p.freq / s.f0) >= 1)) covered += p.power
    }
    return { sources, explained: covered / Math.max(total, 1e-30) }
  }

  /**
   * Peaks of the power spectrum averaged over the loud frames (within 30 dB of the
   * loudest): the steady partials multi-f0 works on. Each peak's power is the sum over
   * its main lobe. Also returns the mean total power of those frames.
   */
  async function steadyPartials(x, rate, tick) {
    // About 340 ms: resolves partials ~12 Hz apart, the spacing of a low minor second.
    const length = nextPow2(0.34 * rate)
    const hop = length / 4
    const frames = Math.max(1, Math.ceil(x.length / hop) + 1)
    const spec = await spectra(x, rate, hop, frames, length, tick)
    const loudest = Math.max(...spec.frames.map((f) => f.total))
    const bins = spec.frames[0].power.length
    const mean = new Float64Array(bins)
    let count = 0
    let total = 0
    spec.frames.forEach((frame) => {
      if (frame.total < loudest * 1e-3) return
      for (let k = 0; k < bins; k++) mean[k] += frame.power[k]
      total += frame.total
      count++
    })
    const half = Math.max(1, Math.round(spec.mainlobe * 0.75))
    const partials = []
    let max = 0
    for (let k = 0; k < bins; k++) max = Math.max(max, mean[k])
    const reach = Math.round(spec.mainlobe * 8)
    for (let k = 2; k < bins - 2; k++) {
      const m = mean[k]
      if (m < max * 1e-7 || m < mean[k - 1] || m <= mean[k + 1]) continue
      // A partial stands 10 dB above its neighbourhood; averaged noise doesn't.
      const around = Array.from(mean.subarray(Math.max(0, k - reach), Math.min(bins, k + reach + 1))).sort((a, b) => a - b)
      if (m < 10 * around[Math.floor(around.length / 2)]) continue
      const a = 10 * Math.log10(mean[k - 1] + 1e-30)
      const b = 10 * Math.log10(m)
      const c = 10 * Math.log10(mean[k + 1] + 1e-30)
      const den = a - 2 * b + c
      const p = den < 0 ? clamp((0.5 * (a - c)) / den, -0.5, 0.5) : 0
      let power = 0
      for (let j = Math.max(0, k - half); j <= Math.min(bins - 1, k + half); j++) power += mean[j]
      partials.push({ freq: (k + p) * spec.binHz, power: power / Math.max(count, 1) })
    }
    return { partials, total: total / Math.max(count, 1) }
  }

  // ── Onsets ───────────────────────────────────────────────────────────────────

  /** Spectral-flux onsets (in frames) with an adaptive median threshold. */
  function onsets(frames, level) {
    const flux = new Float64Array(frames.length)
    for (let f = 1; f < frames.length; f++) {
      const a = frames[f - 1].power
      const b = frames[f].power
      let s = 0
      for (let k = 0; k < b.length; k++) {
        const d = Math.log10(b[k] + 1e-12) - Math.log10(a[k] + 1e-12)
        if (d > 0) s += d * Math.sqrt(b[k])
      }
      flux[f] = s
    }
    const peak = Math.max(...flux, 1e-30)
    const found = []
    // The last 50 ms are left out: the analysis window runs off the end there.
    for (let f = 1; f < frames.length - 1 - Math.round(0.05 / HOP_SECONDS); f++) {
      if (flux[f] < flux[f - 1] || flux[f] < flux[f + 1]) continue
      const lo = Math.max(0, f - 20)
      const hi = Math.min(frames.length, f + 20)
      const local = median(flux.subarray(lo, hi))
      // A new note also makes the sound louder: 3 dB within 25 ms over the 30 ms before.
      const before = Math.min(...level.subarray(Math.max(0, f - 6), Math.max(1, f)))
      const after = Math.max(...level.subarray(f, Math.min(level.length, f + 5)))
      const rises = f < 6 || after >= 1.41 * before
      if (flux[f] > 0.2 * peak && flux[f] > 3 * local && rises && (!found.length || f - found[found.length - 1] > 10)) found.push(f)
    }
    return found
  }

  // ── Analysis ─────────────────────────────────────────────────────────────────

  /** Peak-normalises, trims silence below −60 dB and cuts to 10 s. */
  function prepare(x, rate) {
    let peak = 0
    for (const s of x) peak = Math.max(peak, Math.abs(s))
    if (peak === 0) return { x: new Float32Array(Math.round(rate * 0.1)), cut: false, offset: 0 }
    const gate = peak * 1e-3
    let first = 0
    while (first < x.length && Math.abs(x[first]) < gate) first++
    let last = x.length - 1
    while (last > first && Math.abs(x[last]) < gate) last--
    first = Math.max(0, first - Math.round(rate * 0.002))
    const length = Math.min(last + 1 - first, Math.round(MAX_SECONDS * rate))
    const out = new Float32Array(length)
    for (let i = 0; i < length; i++) out[i] = x[first + i] / peak
    return { x: out, cut: last + 1 - first > length, offset: first, gain: 1 / peak }
  }

  /**
   * Analyses a prepared mono sound. Returns frame-rate data and the tier decision
   * (design §1), before any thinning.
   */
  async function analyse(x, rate, { progress, pause, tier: forced, chord = "one" } = {}) {
    const tick = pacer(progress, pause)
    const hop = rate * HOP_SECONDS
    const frames = Math.max(2, Math.ceil(x.length / hop) + 1)
    const stage = (from, to) => (f) => tick(from + (to - from) * f)

    const pitch = await yin(x, rate, hop, frames, stage(0, 0.2))
    // Frame loudness gates voicing.
    const rmsWindow = Math.round(rate * 0.02)
    const level = new Float64Array(frames)
    for (let f = 0; f < frames; f++) {
      let s = 0
      let n = 0
      for (let i = Math.round(f * hop - rmsWindow / 2); i < f * hop + rmsWindow / 2; i++) {
        if (i >= 0 && i < x.length) {
          s += x[i] * x[i]
          n++
        }
      }
      level[f] = n ? Math.sqrt(s / n) : 0
    }
    const loudest = Math.max(...level)
    const voicedYin = Array.from(pitch.f0, (f0, f) => f0 > 0 && pitch.ap[f] < 0.25 && level[f] > loudest * 10 ** (-50 / 20))
    const f0Median = median(pitch.f0.filter((_, f) => voicedYin[f]))
    const hasPitch = voicedYin.filter(Boolean).length >= 6 && Number.isFinite(f0Median)

    // Smooth YIN octave slips against the median before fitting.
    const coarse = Float64Array.from(pitch.f0, (v, f) => {
      if (!voicedYin[f] || !hasPitch) return 0
      let r = v / f0Median
      while (r > 1.6) r /= 2
      while (r < 0.63) r *= 2
      return f0Median * r
    })

    // The survey: one window for every feature the tier rules read. Long enough to
    // resolve partials 4 bins apart at 46 ms, or five periods of a low f0.
    const surveyLength = Math.round(clamp(Math.max(0.046 * rate, hasPitch ? (5 * rate) / f0Median : 0), 0.023 * rate, 0.15 * rate))
    const survey = await spectra(x, rate, hop, frames, surveyLength, stage(0.2, 0.45))
    const totalPower = survey.frames.reduce((s, fr) => s + fr.total, 0)

    // Harmonic share E_H with one f0.
    const fitted = hasPitch ? await harmonicFit(survey, coarse, voicedYin, rate, () => tick(0.45)) : { B: 0, f0: new Float64Array(frames), power: 0, loose: 0, jumps: 0, fill: 0, fundamental: false, plateaus: 0 }
    const harmonicShare = fitted.power / Math.max(totalPower, 1e-30)

    // The stable-sinusoid share E_S.
    const surveyTracks = await track(survey.frames, survey.binHz, -70, () => tick(0.45))
    const stableShare = stablePower(surveyTracks, survey.binHz) / Math.max(totalPower, 1e-30)

    // Multi-f0 on the long-window average spectrum.
    const averaged = await steadyPartials(x, rate, stage(0.45, 0.55))
    const poly = multiF0(averaged.partials, { total: averaged.total })

    // Onsets and whether the pitch set changes between them.
    const onsetFrames = onsets(survey.frames, level)
    const spec = survey
    const chroma = (from, to) => {
      const c = new Float64Array(12)
      for (let f = from; f < to; f++) {
        for (const p of spec.frames[f].peaks) {
          const bin = ((Math.round(12 * Math.log2(p.freq / 440)) % 12) + 12) % 12
          c[bin] += p.amp * p.amp
        }
      }
      const norm = Math.hypot(...c) || 1
      return c.map((v) => v / norm)
    }
    let changes = 0
    for (let i = 1; i < onsetFrames.length; i++) {
      const a = chroma(onsetFrames[i - 1], onsetFrames[i])
      const b = chroma(onsetFrames[i], onsetFrames[i + 1] ?? frames)
      let dot = 0
      for (let k = 0; k < 12; k++) dot += a[k] * b[k]
      if (dot < 0.8) changes++
    }

    // Decay: does the level fall 40 dB within 1.5 s of its peak?
    const peakFrame = level.indexOf(loudest)
    // A sound that ends within 1.5 s of its peak counts as having decayed.
    const shortDecay = frames - peakFrame < 1.5 / HOP_SECONDS || level.slice(peakFrame, peakFrame + Math.round(1.5 / HOP_SECONDS)).some((v) => v < loudest * 0.01)

    const f0s = poly.sources.map((s) => s.f0).sort((a, b) => a - b)
    // Sources that are all whole multiples of the lowest are one note's harmonics.
    const unrelated = f0s.some((f) => {
      const r = f / f0s[0]
      return Math.abs(1200 * Math.log2(r / Math.max(1, Math.round(r)))) > 15
    })
    const features = {
      harmonicShare,
      looseShare: fitted.loose / Math.max(totalPower, 1e-30),
      plateaus: fitted.plateaus,
      jumps: fitted.jumps,
      fill: fitted.fill,
      fundamental: fitted.fundamental,
      stableShare,
      chordShare: poly.explained,
      sources: poly.sources.length,
      unrelated,
      onsets: onsetFrames.length,
      changes,
      shortDecay,
      f0: hasPitch ? f0Median : 0,
      B: fitted.B,
      surveyLength,
    }
    let tier = forced ?? pickTier(features)
    // E2 chose "as one sound" for chords (docs/cathulhu/report.md); "apart" asks for the notes.
    if (tier === "C" && chord !== "apart") tier = "c"

    // The model's own window: five periods for a note; long for bells and chords,
    // whose partials sit close together; 46 ms for hits and textures.
    const modelLength = Math.round(
      tier === "H" ? clamp(hasPitch ? (5 * rate) / f0Median : 0.046 * rate, 0.023 * rate, 0.15 * rate) : tier === "I" ? 0.093 * rate : tier === "C" || tier === "c" ? 0.186 * rate : 0.046 * rate,
    )
    let model = { spec: survey, tracks: surveyTracks, fitted }
    if (modelLength !== surveyLength) {
      const spec2 = await spectra(x, rate, hop, frames, modelLength, stage(0.55, 0.95))
      model = {
        spec: spec2,
        tracks: tier === "H" || tier === "C" ? [] : await track(spec2.frames, spec2.binHz, -70, () => tick(0.95)),
        fitted: tier === "H" ? await harmonicFit(spec2, coarse, voicedYin, rate, () => tick(0.95)) : fitted,
      }
    }
    void spec
    return { rate, hop, frames, x, spec: model.spec, pitch, f0: model.fitted.f0, B: model.fitted.B, tracks: model.tracks, poly, onsetFrames, level, features, tier }
  }

  /** f0 per frame and B from one spectrogram; the power the harmonics explain; jumps. */
  async function harmonicFit(spec, coarse, voiced, rate, tick = async () => {}) {
    const frames = spec.frames.length
    const B = await fitInharmonicity(spec.frames, coarse, voiced, rate, tick)
    const f0 = new Float64Array(frames)
    for (let f = 0; f < frames; f++) {
      if (!voiced[f]) continue
      const found = matchHarmonics(spec.frames[f].peaks, coarse[f], B, 40, rate)
      f0[f] = refineF0(found, B) || coarse[f]
    }
    // Two shares: a tight one (5 cents + 1/8 bin), which a chord's tempered third
    // doesn't pass, and a loose one (1.5 % + 1/4 bin), which a real note with vibrato
    // and jitter does.
    let power = 0
    let loose = 0
    const low = new Float64Array(8)
    for (let f = 0; f < frames; f++) {
      if (!f0[f]) continue
      for (const h of matchHarmonics(spec.frames[f].peaks, f0[f], B, MAX_HARMONICS, rate, spec.binHz / 8)) {
        power += (h.amp * h.amp) / 2
        if (h.k <= 8) low[h.k - 1] += h.amp * h.amp
      }
      for (const h of matchHarmonics(spec.frames[f].peaks, f0[f], B, MAX_HARMONICS, rate, -spec.binHz / 4)) loose += (h.amp * h.amp) / 2
    }
    // A real note shows its fundamental and most of its first 8 harmonics (within
    // 30 dB of the strongest); the "virtual pitch" under a chord doesn't.
    const strongest = Math.max(...low)
    const audible = Array.from(low).filter((p, i) => f0.some((v) => v > 0 && v * (i + 1) < rate * 0.45))
    const fill = audible.length ? audible.filter((p) => p >= strongest * 1e-3).length / audible.length : 0
    const fundamental = strongest > 0 && low[0] >= strongest * 1e-3
    let jumps = 0
    let previous = 0
    let voicedCount = 0
    for (let f = 0; f < frames; f++) {
      if (!f0[f]) continue
      if (previous && Math.abs(1200 * Math.log2(f0[f] / previous)) > 50) jumps++
      previous = f0[f]
      voicedCount++
    }
    // Pitch plateaus: runs of ≥ 50 ms whose f0 stays within 50 cents, grouped by
    // pitch. A phrase has several; one note (even with vibrato or a slip of the
    // tracker at its ends) has one.
    const plateaus = []
    let start = -1
    for (let f = 0; f <= frames; f++) {
      const same = f < frames && f0[f] > 0 && start >= 0 && Math.abs(1200 * Math.log2(f0[f] / f0[start])) <= 50
      if (same) continue
      if (start >= 0 && f - start >= 0.05 / HOP_SECONDS) {
        const hz = median(f0.subarray(start, f))
        if (!plateaus.some((p) => Math.abs(1200 * Math.log2(hz / p)) <= 50)) plateaus.push(hz)
      }
      start = f < frames && f0[f] > 0 ? f : -1
    }
    return { B, f0, power, loose, jumps: jumps / Math.max(voicedCount, 1), fill, fundamental, plateaus: plateaus.length }
  }

  /** Energy in sinusoidal tracks (≥ 50 ms, smooth) whose frequency stays within 1 %. */
  function stablePower(tracks, binHz) {
    let power = 0
    for (const t of tracks) {
      if (t.freq.length < Math.ceil(0.05 / HOP_SECONDS)) continue
      t.shape = trackShape(t, binHz)
      if (t.shape.jitter <= SINUSOID_JITTER && t.shape.range <= 1.01) power += trackEnergy(t)
    }
    return power
  }

  const THRESHOLDS = { harmonic: 0.8, note: 0.4, stable: 0.6, offHarmonic: 0.15 }

  /** The tier rules of design §1, in order. */
  function pickTier(f) {
    // A phrase: the pitch set changes at an onset, and the f0 sits on several pitches.
    if (f.changes >= 1 && f.plateaus >= 2) return "G"
    // One clear note: one f0 explains most of the sound, with its fundamental and most
    // low harmonics present. (Vibrato smears partials enough to fool multi-f0.)
    if (f.harmonicShare >= THRESHOLDS.harmonic && f.jumps < 0.1 && f.fundamental && f.fill >= 0.75) return "H"
    // Two or more notes that aren't one note's harmonics, explaining most of the sound.
    if (f.sources >= 2 && f.unrelated && f.chordShare >= THRESHOLDS.harmonic) return "C"
    // A bell: stable partials explain far more of it than any one f0 does.
    if (f.stableShare >= THRESHOLDS.stable && f.looseShare < f.stableShare - THRESHOLDS.offHarmonic) return "I"
    if (f.looseShare >= THRESHOLDS.note && f.jumps < 0.1) return "H"
    if (f.stableShare >= THRESHOLDS.stable) return "I"
    if (f.shortDecay) return "N"
    return "G"
  }

  // ── Building the frame model of a tier ───────────────────────────────────────

  /**
   * Noise band levels (dB of band RMS amplitude, mean-square units) per frame, from
   * the power spectrum with the bins under modelled sinusoids removed.
   */
  function noiseBands(analysis, sinusoidsAt) {
    const { spec, frames, rate } = analysis
    const out = new Float64Array(frames * NB).fill(FLOOR_DB)
    const half = Math.ceil(spec.mainlobe)
    const W = bandLeakage(spec, rate)
    const measured = new Float64Array(NB)
    for (let f = 0; f < frames; f++) {
      measured.fill(0)
      const power = spec.frames[f].power
      const keep = new Uint8Array(power.length).fill(1)
      const sinusoidPower = new Float64Array(NB)
      for (const { hz, amp } of sinusoidsAt(f)) {
        const k = Math.round(hz / spec.binHz)
        for (let j = Math.max(0, k - half); j <= Math.min(power.length - 1, k + half); j++) keep[j] = 0
        const b = bandOf(hz)
        if (b >= 0) sinusoidPower[b] += (amp * amp) / 2
      }
      for (let b = 0; b < NB; b++) {
        const lo = BAND_EDGES[b]
        const hi = Math.min(BAND_EDGES[b + 1], rate * 0.49)
        if (hi <= lo) continue
        const k0 = Math.ceil(lo / spec.binHz)
        const k1 = Math.floor(hi / spec.binHz)
        let sum = 0
        let kept = 0
        let all = 0
        let whole = 0
        for (let k = k0; k <= k1; k++) {
          all++
          whole += power[k]
          if (keep[k]) {
            sum += power[k]
            kept++
          }
        }
        if (all === 0) continue
        // Where enough bins are free of partials, they are the band's noise (scaled up
        // to the whole band). Where partials cover the band, the noise is what is left
        // after taking the partials' power away.
        const p = kept >= Math.max(2, 0.3 * all) ? (sum * all) / kept : Math.max(0, whole - sinusoidPower[b])
        measured[b] = p > whole * 1e-4 && p > 0 ? p : 0
      }
      const P = unleak(W, measured)
      for (let b = 0; b < NB; b++) out[f * NB + b] = P[b]
    }
    // A narrow band's power, read from one short frame, is a chi-square guess with a
    // few degrees of freedom (±3 dB). Average each band over ~2/bandwidth seconds, in
    // power, so the model doesn't flicker; wide bands keep their 5 ms detail.
    const smoothed = new Float64Array(frames * NB)
    for (let b = 0; b < NB; b++) {
      const width = BAND_EDGES[b + 1] - BAND_EDGES[b]
      const reach = clamp(Math.round(2 / (width * HOP_SECONDS)), 0, 6)
      for (let f = 0; f < frames; f++) {
        let s = 0
        let n = 0
        for (let g = Math.max(0, f - reach); g <= Math.min(frames - 1, f + reach); g++) {
          s += out[g * NB + b]
          n++
        }
        smoothed[f * NB + b] = s / n
      }
    }
    for (let i = 0; i < out.length; i++) out[i] = smoothed[i] > 0 ? 10 * Math.log10(smoothed[i]) : FLOOR_DB
    return out
  }

  /**
   * The frame model of a tier: { tier, rate, times, sources, lanes, noise }. Amplitudes
   * are dB; FLOOR_DB means silent.
   */
  function frameModel(analysis, { maxLanes = MAX_LANES, maxHarmonics = MAX_HARMONICS } = {}) {
    const { tier, frames, spec, rate, B } = analysis
    const times = Float64Array.from({ length: frames }, (_, f) => f * HOP_SECONDS)
    const model = { tier, rate, times, sources: [], lanes: null, noise: null }
    if (tier === "H" || tier === "C") {
      const sourceF0s = tier === "H" ? [null] : analysis.poly.sources.map((s) => s.f0)
      for (const reference of sourceF0s) {
        const track = new Float64Array(frames)
        for (let f = 0; f < frames; f++) {
          if (reference === null) {
            track[f] = analysis.f0[f]
          } else {
            // A chord source: refine its fixed f0 on this frame's peaks, within ±50 cents.
            const found = matchHarmonics(spec.frames[f].peaks, reference, 0, 12, rate)
            const g = refineF0(found, 0)
            track[f] = g && Math.abs(1200 * Math.log2(g / reference)) < 50 ? g : reference
            if (!found.some((h) => h.amp > 0)) track[f] = 0
          }
        }
        const voicedHz = median(track.filter((v) => v > 0))
        // The synth has 128 oscillators per voice; chord sources share them.
        const K = clamp(Math.floor(Math.min(rate * 0.45, 20000) / (voicedHz * Math.sqrt(1 + B * 1))), 1, Math.floor(maxHarmonics / sourceF0s.length))
        const amp = new Float64Array(frames * K).fill(FLOOR_DB)
        for (let f = 0; f < frames; f++) {
          if (!track[f]) continue
          const found = matchHarmonics(spec.frames[f].peaks, track[f], reference === null ? B : 0, K, rate)
          for (const h of found) amp[f * K + h.k - 1] = dB(h.amp)
        }
        model.sources.push({ K, B: reference === null ? B : 0, f0: track, amp, rootHz: voicedHz })
      }
      // Chord sources share harmonics: split each shared peak's energy between them.
      if (model.sources.length > 1) splitShared(model, analysis)
    } else {
      // Lanes from tracks, strongest first, packed into lanes by time.
      const minLength = tier === "G" ? Math.ceil(0.03 / HOP_SECONDS) : Math.ceil(0.05 / HOP_SECONDS)
      const cap = tier === "N" ? Math.min(16, maxLanes) : maxLanes
      const candidates = analysis.tracks
        .filter((t) => t.freq.length >= minLength && (t.shape ?? trackShape(t, spec.binHz)).jitter <= SINUSOID_JITTER)
        .sort((a, b) => trackEnergy(b) - trackEnergy(a))
      const lanes = []
      for (const t of candidates) {
        const end = t.start + t.freq.length
        let lane = lanes.find((l) => l.every(([s, e]) => end + 2 <= s || t.start >= e + 2))
        if (!lane) {
          if (lanes.length >= cap) continue
          lane = []
          lanes.push(lane)
        }
        lane.push([t.start, end, t])
      }
      const L = lanes.length
      const freq = new Float64Array(frames * L)
      const amp = new Float64Array(frames * L).fill(FLOOR_DB)
      const moving = new Uint8Array(L)
      lanes.forEach((lane, l) => {
        lane.sort((a, b) => a[0] - b[0])
        for (const [start, , t] of lane) {
          t.freq.forEach((hz, i) => {
            freq[(start + i) * L + l] = hz
            amp[(start + i) * L + l] = dB(t.amp[i])
          })
        }
        // Silent frames take the frequency of the nearest sounding frame, so nothing glides.
        let last = 0
        for (let f = 0; f < frames; f++) {
          if (freq[f * L + l]) last = freq[f * L + l]
          else if (last) freq[f * L + l] = last
        }
        for (let f = frames - 1; f >= 0; f--) {
          if (freq[f * L + l]) last = freq[f * L + l]
          else freq[f * L + l] = last || 440
        }
        let lo = Infinity
        let hi = 0
        for (let f = 0; f < frames; f++) {
          if (amp[f * L + l] > FLOOR_DB) {
            lo = Math.min(lo, freq[f * L + l])
            hi = Math.max(hi, freq[f * L + l])
          }
        }
        moving[l] = tier === "G" || hi / lo > 2 ** (2 / 1200) ? 1 : 0
      })
      model.lanes = { L, freq, amp, moving }
    }
    model.noise = noiseBands(analysis, (f) => {
      const at = []
      for (const s of model.sources) {
        if (!s.f0[f]) continue
        for (let k = 1; k <= s.K; k++) if (s.amp[f * s.K + k - 1] > FLOOR_DB) at.push({ hz: s.f0[f] * stretch(k, s.B), amp: fromDb(s.amp[f * s.K + k - 1]) })
      }
      if (model.lanes) {
        const { L, freq, amp } = model.lanes
        for (let l = 0; l < L; l++) if (amp[f * L + l] > FLOOR_DB) at.push({ hz: freq[f * L + l], amp: fromDb(amp[f * L + l]) })
      }
      return at
    })
    model.rootHz = model.sources.length ? model.sources[0].rootHz : analysis.features.f0 > 0 && tier !== "G" ? analysis.features.f0 : 261.6255653005986
    if (tier === "C") model.rootHz = Math.min(...model.sources.map((s) => s.rootHz))
    model.duration = analysis.x.length / rate
    return model
  }

  /** Two chord sources matching the same peak share its power by their smoothed levels. */
  function splitShared(model, analysis) {
    const { frames, spec, rate } = analysis
    for (let f = 0; f < frames; f++) {
      const claims = new Map()
      model.sources.forEach((s, si) => {
        if (!s.f0[f]) return
        for (let k = 1; k <= s.K; k++) {
          const hz = s.f0[f] * k
          if (hz > rate * 0.49) break
          const p = nearest(spec.frames[f].peaks, hz, Math.min(0.25 * s.f0[f], 0.03 * hz + 0.1 * s.f0[f]))
          if (!p) continue
          if (!claims.has(p)) claims.set(p, [])
          claims.get(p).push([si, k])
        }
      })
      for (const [p, list] of claims) {
        if (list.length < 2) continue
        // Expected level of each claimant: the mean of its neighbouring harmonics.
        const expect = list.map(([si, k]) => {
          const s = model.sources[si]
          const n = [k - 1, k + 1].filter((j) => j >= 1 && j <= s.K).map((j) => fromDb(s.amp[f * s.K + j - 1]))
          return Math.max(n.reduce((a, b) => a + b, 0) / Math.max(n.length, 1), 1e-9) ** 2
        })
        const sum = expect.reduce((a, b) => a + b, 0)
        list.forEach(([si, k], i) => {
          const s = model.sources[si]
          s.amp[f * s.K + k - 1] = dB(p.amp * Math.sqrt(expect[i] / sum))
        })
      }
    }
  }

  // ── Hold region ──────────────────────────────────────────────────────────────

  /**
   * The steadiest window of ≥ 150 ms after the attack whose level stays within 20 dB
   * of the peak; else the last 200 ms. Returns [startSeconds, endSeconds].
   */
  function holdRegion(model) {
    const F = model.times.length
    const level = new Float64Array(F)
    const flux = new Float64Array(F)
    const vector = (f) => frameVector(model, f)
    let previous = vector(0)
    for (let f = 0; f < F; f++) {
      const v = vector(f)
      let peak = FLOOR_DB
      for (const d of v.values) peak = Math.max(peak, d)
      level[f] = peak
      let s = 0
      for (let i = 0; i < v.values.length; i++) s += Math.abs(v.values[i] - previous.values[i])
      flux[f] = s / Math.max(v.values.length, 1)
      previous = v
    }
    const top = Math.max(...level)
    const peakAt = level.indexOf(top)
    const width = Math.round(0.15 / HOP_SECONDS)
    let best = -1
    let bestScore = Infinity
    for (let f = peakAt + 10; f + width < F; f++) {
      let s = 0
      let ok = true
      for (let i = f; i < f + width; i++) {
        s += flux[i]
        if (level[i] < top - 20) ok = false
      }
      if (ok && s < bestScore) {
        bestScore = s
        best = f
      }
    }
    if (best < 0) return [Math.max(0, model.duration - 0.2), model.duration]
    return [model.times[best], model.times[best + width]]
  }

  // ── Breakpoints and coding ───────────────────────────────────────────────────

  /**
   * One frame as a vector of dB-like values, for thinning and for the hold search.
   * Quiet components are clamped at 60 dB under the frame's loudest so they don't
   * dominate; f0 and moving lane frequencies count 10 cents as 1 dB.
   */
  function frameVector(model, f) {
    const values = []
    let peak = FLOOR_DB
    for (const s of model.sources) for (let k = 0; k < s.K; k++) peak = Math.max(peak, s.amp[f * s.K + k])
    if (model.lanes) for (let l = 0; l < model.lanes.L; l++) peak = Math.max(peak, model.lanes.amp[f * model.lanes.L + l])
    for (let b = 0; b < NB; b++) peak = Math.max(peak, model.noise[f * NB + b])
    const floor = Math.max(peak - 60, FLOOR_DB)
    for (const s of model.sources) {
      values.push(s.f0[f] > 0 ? (1200 * Math.log2(s.f0[f] / s.rootHz)) / 10 : 0)
      for (let k = 0; k < s.K; k++) values.push(Math.max(s.amp[f * s.K + k], floor))
    }
    if (model.lanes) {
      const { L, amp, freq, moving } = model.lanes
      for (let l = 0; l < L; l++) {
        values.push(Math.max(amp[f * L + l], floor))
        if (moving[l]) values.push((1200 * Math.log2(freq[f * L + l] / 440)) / 10)
      }
    }
    for (let b = 0; b < NB; b++) values.push(Math.max(model.noise[f * NB + b], floor))
    return { values, floor }
  }

  /**
   * Keeps a subset of frames so that linear interpolation (in dB and cents) between
   * kept frames stays within `epsilon` dB RMS of every dropped frame. Onsets keep every
   * frame for 50 ms; gaps never exceed 255 ms.
   */
  function thin(model, epsilon, onsetFrames = [], vectors = frameVectors(model)) {
    const F = model.times.length
    const dense = new Uint8Array(F)
    for (const o of [0, ...onsetFrames]) for (let f = o; f < Math.min(F, o + Math.round(0.05 / HOP_SECONDS)); f++) dense[f] = 1
    const maxGap = Math.floor(0.255 / HOP_SECONDS)
    // Does linear interpolation from a to c stay within ε of every frame between?
    const fits = (a, c) => {
      const va = vectors[a]
      const vc = vectors[c]
      for (let i = a + 1; i < c; i++) {
        const u = (i - a) / (c - a)
        const vi = vectors[i]
        let s = 0
        for (let j = 0; j < vi.length; j++) {
          const d = vi[j] - (va[j] + (vc[j] - va[j]) * u)
          s += d * d
        }
        if (s > epsilon * epsilon * vi.length) return false
      }
      return true
    }
    const keep = [0]
    let a = 0
    while (a < F - 1) {
      let b = a + 1
      if (!dense[a]) {
        // The furthest reachable frame: the first dense frame, the gap limit or the end.
        let limit = a + 1
        while (limit + 1 < F && limit + 1 - a <= maxGap && !dense[limit]) limit++
        // Grow the gap by doubling, then bisect between the last fit and the first miss.
        let good = a + 1
        let bad = limit + 1
        for (let c = a + 2; c <= limit; c = a + 2 * (c - a)) {
          if (fits(a, c)) good = c
          else {
            bad = c
            break
          }
        }
        // Doubling never missed: try the limit itself.
        if (bad === limit + 1 && good < limit) {
          if (fits(a, limit)) good = limit
          else bad = limit
        }
        while (bad - good > 1) {
          const mid = (good + bad) >> 1
          if (mid <= limit && fits(a, mid)) good = mid
          else bad = mid
        }
        b = good
      }
      keep.push(b)
      a = b
    }
    return select(model, keep)
  }

  const frameVectors = (model) => Array.from({ length: model.times.length }, (_, f) => frameVector(model, f).values)

  /** A model with only the frames in `keep`. */
  function select(model, keep) {
    const pick = (array, width) => {
      const out = new Float64Array(keep.length * width)
      keep.forEach((f, i) => out.set(array.subarray(f * width, (f + 1) * width), i * width))
      return out
    }
    return {
      ...model,
      times: Float64Array.from(keep, (f) => model.times[f]),
      sources: model.sources.map((s) => ({ ...s, f0: Float64Array.from(keep, (f) => s.f0[f]), amp: pick(s.amp, s.K) })),
      lanes: model.lanes && { ...model.lanes, freq: pick(model.lanes.freq, model.lanes.L), amp: pick(model.lanes.amp, model.lanes.L) },
      noise: pick(model.noise, NB),
    }
  }

  const TIER_CODE = { H: 0, I: 1, C: 2, N: 3, G: 4, c: 5 }
  const laneCode = (hz) => clamp(Math.round(Math.log2(hz / LANE_BASE_HZ) / LANE_UNIT), 0, 65535)
  const laneHz = (code) => LANE_BASE_HZ * 2 ** (code * LANE_UNIT)
  const quarterCents = (hz) => clamp(Math.round(4 * 1200 * Math.log2(hz / MIDI0_HZ)), 0, 65535)
  const fromQuarterCents = (q) => MIDI0_HZ * 2 ** (q / 4800)
  const bCode = (B) => (B > 0 ? clamp(Math.round(10000 * Math.log10(B / 1e-7)), 1, 65535) : 0)
  const fromBCode = (c) => (c ? 1e-7 * 10 ** (c / 10000) : 0)
  // Amplitudes: 0.5 dB steps under the frame's gain; 255 is silence.
  const SILENT = 255

  /**
   * Encodes a breakpoint model into bytes (format: design §5.2). Quantisation is closed
   * loop: moving lane frequencies are coded as steps from the decoded previous value.
   */
  function encode(model) {
    const F = model.times.length
    const S = model.sources.length
    const L = model.lanes ? model.lanes.L : 0
    const bytes = []
    const u8 = (v) => bytes.push(clamp(Math.round(v), 0, 255))
    const u16 = (v) => {
      const c = clamp(Math.round(v), 0, 65535)
      bytes.push(c & 255, c >> 8)
    }
    const i16 = (v) => u16((clamp(Math.round(v), -32768, 32767) + 65536) % 65536)
    // Header, 32 bytes.
    bytes.push(67, 84, 72, VERSION)
    u8(TIER_CODE[model.tier])
    u8(S)
    u8(L)
    u8(NB)
    u16(F)
    u16(quarterCents(model.rootHz))
    const hold = model.hold ?? [0, model.duration]
    const index = (t) => {
      let i = 0
      while (i + 1 < F && model.times[i + 1] <= t + 1e-9) i++
      return i
    }
    u16(index(hold[0]))
    u16(index(hold[1]))
    u8(model.refVelocity ?? 100)
    u8(1)
    u16(Math.round(model.duration * 1000))
    while (bytes.length < 32) bytes.push(0)
    for (const s of model.sources) {
      u8(s.K)
      u8(0)
      u16(bCode(s.B))
      u16(quarterCents(s.rootHz))
    }
    const lanes = model.lanes
    const base = []
    for (let l = 0; l < L; l++) {
      let first = 0
      for (let f = 0; f < F; f++) {
        if (lanes.amp[f * L + l] > FLOOR_DB) {
          first = f
          break
        }
      }
      base.push(laneCode(lanes.freq[first * L + l]))
      u16(base[l])
      u8(lanes.moving[l])
      u8(0)
    }
    let previousMs = 0
    for (let f = 0; f < F; f++) {
      const ms = Math.round(model.times[f] * 1000)
      u8(f === 0 ? ms : clamp(ms - previousMs, 1, 255))
      previousMs = f === 0 ? ms : previousMs + clamp(ms - previousMs, 1, 255)
    }
    const decodedLane = base.slice()
    for (let f = 0; f < F; f++) {
      let peak = FLOOR_DB
      for (const s of model.sources) for (let k = 0; k < s.K; k++) peak = Math.max(peak, s.amp[f * s.K + k])
      for (let l = 0; l < L; l++) peak = Math.max(peak, lanes.amp[f * L + l])
      for (let b = 0; b < NB; b++) peak = Math.max(peak, model.noise[f * NB + b])
      const gain = clamp(Math.ceil((peak - FLOOR_DB) * 2), 0, 254)
      const gainDb = FLOOR_DB + gain / 2
      u8(gain)
      const level = (d) => (d <= FLOOR_DB ? SILENT : clamp(Math.round((gainDb - d) * 2), 0, 254))
      for (const s of model.sources) {
        i16(s.f0[f] > 0 ? 12000 * Math.log2(s.f0[f] / fromQuarterCents(quarterCents(s.rootHz))) : -32768)
        for (let k = 0; k < s.K; k++) u8(level(s.amp[f * s.K + k]))
      }
      for (let l = 0; l < L; l++) {
        u8(level(lanes.amp[f * L + l]))
        if (!lanes.moving[l]) continue
        const target = laneCode(lanes.freq[f * L + l])
        const step = Math.round((target - decodedLane[l]) / 8)
        if (step >= -127 && step <= 127) {
          bytes.push((step + 256) % 256)
          decodedLane[l] += step * 8
        } else {
          bytes.push(128)
          u16(target)
          decodedLane[l] = target
        }
      }
      for (let b = 0; b < NB; b++) u8(level(model.noise[f * NB + b]))
    }
    return Uint8Array.from(bytes)
  }

  /** Decodes bytes into a breakpoint model, as the Rust decoder does. Throws on bad input. */
  function decode(bytes) {
    let at = 0
    const need = (n) => {
      if (at + n > bytes.length) throw new Error("model truncated")
    }
    const u8 = () => (need(1), bytes[at++])
    const u16 = () => (need(2), (at += 2), bytes[at - 2] | (bytes[at - 1] << 8))
    const i16 = () => {
      const v = u16()
      return v >= 32768 ? v - 65536 : v
    }
    if (bytes[0] !== 67 || bytes[1] !== 84 || bytes[2] !== 72) throw new Error("not a Cathulhu model")
    if (bytes[3] !== VERSION) throw new Error(`model version ${bytes[3]}`)
    at = 4
    const tier = TIERS[u8()]
    const S = u8()
    const L = u8()
    const nb = u8()
    const F = u16()
    const rootHz = fromQuarterCents(u16())
    const hold0 = u16()
    const hold1 = u16()
    const refVelocity = u8()
    u8()
    const duration = u16() / 1000
    if (!tier || nb !== NB || S > MAX_SOURCES || L > MAX_LANES || F < 1) throw new Error("bad header")
    at = 32
    const sources = []
    for (let s = 0; s < S; s++) {
      const K = u8()
      u8()
      const B = fromBCode(u16())
      const sourceRoot = fromQuarterCents(u16())
      sources.push({ K, B, rootHz: sourceRoot, f0: new Float64Array(F), amp: new Float64Array(F * K) })
    }
    const lanes = L ? { L, freq: new Float64Array(F * L), amp: new Float64Array(F * L), moving: new Uint8Array(L) } : null
    const codes = []
    for (let l = 0; l < L; l++) {
      codes.push(u16())
      lanes.moving[l] = u8()
      u8()
    }
    const times = new Float64Array(F)
    let ms = 0
    for (let f = 0; f < F; f++) {
      ms += u8()
      times[f] = ms / 1000
    }
    const noise = new Float64Array(F * NB)
    for (let f = 0; f < F; f++) {
      const gainDb = FLOOR_DB + u8() / 2
      const level = (q) => (q === SILENT ? FLOOR_DB : gainDb - q / 2)
      for (const s of sources) {
        const c = i16()
        s.f0[f] = c === -32768 ? 0 : s.rootHz * 2 ** (c / 12000)
        for (let k = 0; k < s.K; k++) s.amp[f * s.K + k] = level(u8())
      }
      for (let l = 0; l < L; l++) {
        lanes.amp[f * L + l] = level(u8())
        if (lanes.moving[l]) {
          const step = u8()
          if (step === 128) codes[l] = u16()
          else codes[l] += (step >= 128 ? step - 256 : step) * 8
        }
        lanes.freq[f * L + l] = laneHz(codes[l])
      }
      for (let b = 0; b < NB; b++) noise[f * NB + b] = level(u8())
    }
    return { tier, rootHz, refVelocity, duration, times, sources, lanes, noise, hold: [times[Math.min(hold0, F - 1)], times[Math.min(hold1, F - 1)]] }
  }

  // ── The reference synth (mirrored by plugins/cathulhu/src/synth.rs) ──────────

  const CONTROL = 32
  // follow and noiseFollow: the dev-half medians of E3b and E3c (docs/cathulhu/report.md).
  const DEFAULTS = { tone: 0, bright: 0, follow: 0.9, shift: 0, stretch: 0, snap: 0, speed: 1, position: 0, hold: 0, blur: 0, noiseFollow: 0, velocityBright: 1 }
  // Velocity response measured in E3e (design §3); replaced by the fitted values.
  // Gain ∝ velocity is a convention (NSynth is level-normalised); the tilt is E3e's fit.
  const VELOCITY = { gainExponent: 1, tiltPer6dB: 0.47 }

  /** White noise in [−1, 1): xorshift32 read as a signed integer, as nxs_dsp::Noise. */
  function noiseSource(seed) {
    let s = seed >>> 0 || 1
    return () => {
      s ^= s << 13
      s >>>= 0
      s ^= s >>> 17
      s ^= s << 5
      s >>>= 0
      return (s | 0) / 2147483648
    }
  }

  /** Per-breakpoint band envelopes of the lane amplitudes, for the lane formant rule. */
  function laneEnvelopes(model) {
    if (!model.lanes) return null
    const { L, freq, amp } = model.lanes
    const F = model.times.length
    const env = new Float64Array(F * NB).fill(FLOOR_DB)
    for (let f = 0; f < F; f++) {
      const power = new Float64Array(NB)
      for (let l = 0; l < L; l++) {
        const a = amp[f * L + l]
        if (a <= FLOOR_DB) continue
        const b = bandOf(freq[f * L + l])
        if (b >= 0) power[b] += 10 ** (a / 10)
      }
      for (let b = 0; b < NB; b++) if (power[b] > 0) env[f * NB + b] = 10 * Math.log10(power[b])
      // Fill empty bands from their neighbours so lookups never fall into a hole.
      fillGaps(env.subarray(f * NB, (f + 1) * NB))
    }
    return env
  }
  function bandOf(hz) {
    if (hz < BAND_EDGES[0] || hz >= BAND_EDGES[NB]) return -1
    let b = 0
    while (hz >= BAND_EDGES[b + 1]) b++
    return b
  }
  function fillGaps(row) {
    const known = []
    for (let b = 0; b < row.length; b++) if (row[b] > FLOOR_DB) known.push(b)
    if (!known.length) return
    for (let b = 0; b < row.length; b++) {
      if (row[b] > FLOOR_DB) continue
      const after = known.find((k) => k > b)
      const before = [...known].reverse().find((k) => k < b)
      row[b] = before === undefined ? row[after] : after === undefined ? row[before] : row[before] + ((row[after] - row[before]) * (b - before)) / (after - before)
    }
  }
  const bandCentre = (b) => Math.sqrt(BAND_EDGES[b] * BAND_EDGES[b + 1])
  /** A band envelope's value at `hz`, interpolated between band centres on log f. */
  function envelopeAt(row, hz) {
    if (hz <= bandCentre(0)) return row[0]
    for (let b = 0; b + 1 < NB; b++) {
      const c1 = bandCentre(b + 1)
      if (hz <= c1) {
        const c0 = bandCentre(b)
        const u = Math.log(hz / c0) / Math.log(c1 / c0)
        return row[b] + (row[b + 1] - row[b]) * u
      }
    }
    return row[NB - 1]
  }

  /**
   * Renders a note. `ratio` is the pitch ratio against the model's root, `velocity`
   * 1..127, `seconds` the length, `gate` how long the key is held (Infinity: always).
   * Params as DEFAULTS. Returns a Float32Array.
   *
   * This is the reference for plugins/cathulhu/src/synth.rs, step for step: control
   * every 32 samples, linear amplitude ramps, phases in [−0.5, 0.5) that always
   * advance, one white-noise sample per output sample through two SVFs per band.
   */
  function renderer(model, { rate, ratio = 1, velocity, seconds, gate = Infinity, params = {}, seed = 1 } = {}) {
    const p = { ...DEFAULTS, ...params }
    const v = model.refVelocity ?? 100
    velocity ??= v
    const frames = Math.round(seconds * rate)
    const out = new Float32Array(frames)
    const F = model.times.length
    const laneEnv = laneEnvelopes(model)
    const fadeLo = 0.4 * rate
    const fadeHi = 0.45 * rate
    const velocityDb = 20 * VELOCITY.gainExponent * Math.log10(velocity / v)
    const velocityTilt = VELOCITY.tiltPer6dB * p.velocityBright * (velocityDb / 6)
    const S = model.sources.length
    const perSource = S ? Math.floor(MAX_HARMONICS / S) : 0
    const L = model.lanes ? model.lanes.L : 0
    const oscCount = S * perSource + L
    const phase = new Float64Array(oscCount)
    const incr = new Float64Array(oscCount)
    const ampNow = new Float64Array(oscCount)
    const ampTarget = new Float64Array(oscCount)
    const white = noiseSource(seed)
    const svf = Array.from({ length: NB }, () => ({ g: 0, k: 0, a1: 0, s: new Float64Array(4), gainNow: 0, gainTarget: 0, on: false, norm: 0 }))
    const noiseRatio = ratio ** p.noiseFollow
    for (let b = 0; b < NB; b++) {
      const lo = BAND_EDGES[b] * noiseRatio
      const hi = BAND_EDGES[b + 1] * noiseRatio
      const fc = Math.sqrt(lo * hi)
      if (fc >= fadeHi) continue
      // Each stage is 1/0.6436 as wide as the band, so the cascade's −3 dB width is the band.
      const stage = (hi - lo) / 0.6436
      svf[b].g = Math.tan((Math.PI * fc) / rate)
      svf[b].k = stage / fc
      svf[b].a1 = 1 / (1 + svf[b].g * (svf[b].g + svf[b].k))
      svf[b].on = true
      // Unit-variance noise (uniform × √3) through a cascade with an equivalent noise
      // bandwidth of π/4 × one stage's width has power 2·ENBW/rate.
      svf[b].norm = Math.sqrt(rate / (2 * (Math.PI / 4) * stage)) * Math.sqrt(3)
    }

    let tau = Math.min(p.position * model.duration, model.duration)
    const [hold0, hold1] = model.hold ?? [model.duration, model.duration]
    let wander = 0
    let wanderVelocity = 0
    const wanderRandom = noiseSource(seed * 7 + 3)

    // Where τ falls: breakpoint j and the fraction u towards j + 1.
    const locate = (t) => {
      let lo = 0
      let hi = F - 1
      while (lo < hi) {
        const mid = (lo + hi + 1) >> 1
        if (model.times[mid] <= t) lo = mid
        else hi = mid - 1
      }
      const j = lo
      const u = j + 1 < F ? clamp((t - model.times[j]) / (model.times[j + 1] - model.times[j]), 0, 1) : 0
      return [j, u]
    }
    // Blur reads the model at five points across ±blur × 500 ms and averages (in dB).
    const TAPS = [-1, -0.5, 0, 0.5, 1]
    const valueAt = (array, width, taps, i) => {
      let sum = 0
      for (const [j, u] of taps) {
        const a = array[j * width + i]
        const b = array[Math.min(j + 1, F - 1) * width + i]
        sum += a + (b - a) * u
      }
      return sum / taps.length
    }

    // Resumable: step(n) renders up to n more control chunks and says whether it is done.
    let start = 0
    function step(chunks) {
      for (let done = 0; start < frames && done < chunks; start += CONTROL, done++) {
      const n = Math.min(CONTROL, frames - start)
      const gated = start / rate < gate
      // ── Model time ──
      if (p.hold && gated && tau >= hold0 && hold1 > hold0) {
        // Wander inside the hold region: a slow, smoothed random walk.
        wanderVelocity = (wanderVelocity + 0.02 * wanderRandom()) * 0.98
        wander = clamp(wander + wanderVelocity * 0.002, 0, 1)
        tau = hold0 + (hold1 - hold0) * wander
      } else {
        tau = Math.min(tau + (p.speed * n) / rate, model.duration)
      }
      const centre = locate(tau)
      const reach = p.blur * 0.5
      const taps = reach > 0 ? TAPS.map((d) => locate(clamp(tau + d * reach, 0, model.duration))) : [centre]
      const [j, u] = centre
      const attackDb = tau < 0.05 ? p.snap * 12 * (1 - tau / 0.05) : 0
      const toneDb = p.tone > 0 ? dB(1 - p.tone) : 0
      const tilt = p.bright + velocityTilt
      const fade = (hz) => (hz > fadeLo ? (fadeHi - hz) / (fadeHi - fadeLo) : 1)

      let o = 0
      for (const s of model.sources) {
        const f0a = s.f0[j]
        const f0b = s.f0[Math.min(j + 1, F - 1)]
        const f0 = f0a && f0b ? f0a + (f0b - f0a) * u : f0a || f0b
        const B = p.stretch < 0 ? s.B * (1 + p.stretch) : s.B + p.stretch * p.stretch * 2e-3
        // The envelope is read at the harmonic number k · ratio^(1 − follow) / 2^shift.
        const scale = ratio ** (1 - p.follow) / 2 ** p.shift
        for (let k = 1; k <= perSource; k++, o++) {
          ampTarget[o] = 0
          if (!f0) continue
          const hz = ratio * f0 * stretch(k, B)
          if (hz >= fadeHi) continue
          const h = k * scale
          if (h > s.K + 1) continue
          const lo = clamp(Math.floor(h), 1, s.K)
          const hi = Math.min(s.K, lo + 1)
          const w = clamp(h - lo, 0, 1)
          let a = valueAt(s.amp, s.K, taps, lo - 1)
          if (hi !== lo) a += (valueAt(s.amp, s.K, taps, hi - 1) - a) * w
          if (h > s.K) a += (FLOOR_DB - a) * (h - s.K)
          if (a <= FLOOR_DB + 1) continue
          const d = a + attackDb + velocityDb + tilt * Math.log2(stretch(k, B)) + toneDb
          ampTarget[o] = fromDb(d) * fade(hz)
          incr[o] = hz / rate
        }
      }
      if (L) {
        const { freq, amp } = model.lanes
        const row = laneEnv.subarray(j * NB, (j + 1) * NB)
        const rowNext = laneEnv.subarray(Math.min(j + 1, F - 1) * NB, (Math.min(j + 1, F - 1) + 1) * NB)
        for (let l = 0; l < L; l++, o++) {
          ampTarget[o] = 0
          const fa = freq[j * L + l]
          const fb = freq[Math.min(j + 1, F - 1) * L + l]
          const f = fa + (fb - fa) * u
          const hz = ratio * f * (p.stretch ? (f / 40) ** (0.05 * p.stretch) : 1)
          if (hz >= fadeHi) continue
          let a = valueAt(amp, L, taps, l)
          if (a <= FLOOR_DB + 1) continue
          // Lane formant rule: move the amplitude along the band envelope's shape.
          // (interpolated between the two breakpoints, so it never steps)
          if (p.follow < 1 || p.shift) {
            const q = hz / ratio ** p.follow / 2 ** p.shift
            const now = envelopeAt(row, q) - envelopeAt(row, f)
            a += now + (envelopeAt(rowNext, q) - envelopeAt(rowNext, f) - now) * u
          }
          const d = a + attackDb + velocityDb + tilt * Math.log2(Math.max(hz, 20) / 500) + toneDb
          ampTarget[o] = fromDb(d) * fade(hz)
          incr[o] = hz / rate
        }
      }
      const pivot = S && model.sources[0].f0[j] ? model.sources[0].f0[j] * ratio : 500
      const airDb = p.tone < 0 ? dB(1 + p.tone) : 0
      for (let b = 0; b < NB; b++) {
        const band = svf[b]
        if (!band.on) continue
        const d = valueAt(model.noise, NB, taps, b)
        const c = bandCentre(b) * noiseRatio
        band.gainTarget = d <= FLOOR_DB + 1 ? 0 : fromDb(d + attackDb + velocityDb + Math.max(tilt * Math.log2(Math.max(c / pivot, 1e-3)), -60) + airDb) * band.norm
      }

      // ── Audio ──
      for (let i = 0; i < n; i++) {
        const ramp = (i + 1) / n
        let sum = 0
        for (let q = 0; q < oscCount; q++) {
          sum += (ampNow[q] + (ampTarget[q] - ampNow[q]) * ramp) * Math.sin(2 * Math.PI * phase[q])
          phase[q] += incr[q]
          phase[q] -= Math.floor(phase[q] + 0.5)
        }
        const x0 = white()
        for (let b = 0; b < NB; b++) {
          const band = svf[b]
          if (!band.on) continue
          // Two trapezoidal SVFs (Simper), band-pass outputs normalised to unity peak.
          const { g, k, a1, s } = band
          let v1 = a1 * (s[0] + g * (x0 - s[1]))
          let v2 = s[1] + g * v1
          s[0] = 2 * v1 - s[0]
          s[1] = 2 * v2 - s[1]
          const x1 = k * v1
          v1 = a1 * (s[2] + g * (x1 - s[3]))
          v2 = s[3] + g * v1
          s[2] = 2 * v1 - s[2]
          s[3] = 2 * v2 - s[3]
          sum += (band.gainNow + (band.gainTarget - band.gainNow) * ramp) * k * v1
        }
        out[start + i] = sum
      }
      for (let q = 0; q < oscCount; q++) ampNow[q] = ampTarget[q]
      for (const band of svf) band.gainNow = band.gainTarget
    }
      return start >= frames
    }
    return { out, step }
  }

  /** Renders a whole note at once (see `renderer`). */
  function render(model, options) {
    const r = renderer(model, options)
    r.step(Infinity)
    return r.out
  }

  /** The same, yielding to the page about every 1.4 s of audio at 44.1 kHz. */
  async function renderAsync(model, options, tick) {
    const r = renderer(model, options)
    while (!r.step(2000)) await tick()
    return r.out
  }

  // ── Analysis by synthesis ────────────────────────────────────────────────────

  /**
   * Refines a breakpoint model against the target `x` (design §8.2): render, compare
   * the energy in each lane's or band's region frame by frame, move each breakpoint
   * half way (in dB) towards the target, keep the pass only if the MR-STFT loss falls.
   */
  async function refine(model, x, rate, { passes = 8, tick = async () => {}, onLoss } = {}) {
    const size = nextPow2(rate * 0.04)
    const hop = size / 4
    const target = M.stft(x, size, hop, "hann")
    const binHz = rate / size
    const bins = target.bins
    let current = model
    let fraction = 0
    const pace = () => tick(fraction)
    // One render per pass: the render that judges a pass is the next pass's input.
    let y = await renderAsync(current, { rate, seconds: x.length / rate }, pace)
    let loss = M.mrstft(x, y)
    const history = [loss]
    onLoss?.(history)
    for (let pass = 0; pass < passes; pass++) {
      fraction = pass / passes
      const ours = M.stft(y, size, hop, "hann")
      const next = clone(current)
      const F = current.times.length
      const accT = []
      const accR = []
      const slot = (key, count) => {
        accT.push(new Float64Array(F * count))
        accR.push(new Float64Array(F * count))
        return accT.length - 1
      }
      const sourceSlots = current.sources.map((s) => slot("s", s.K))
      const laneSlot = current.lanes ? slot("l", current.lanes.L) : -1
      const noiseSlot = slot("n", NB)
      const add = (which, width, j, u, i, t, r) => {
        accT[which][j * width + i] += (1 - u) * t
        accR[which][j * width + i] += (1 - u) * r
        if (j + 1 < F) {
          accT[which][(j + 1) * width + i] += u * t
          accR[which][(j + 1) * width + i] += u * r
        }
      }
      const energy = (spec, f, lo, hi) => {
        let s = 0
        for (let k = Math.max(0, lo); k <= Math.min(bins - 1, hi); k++) {
          const m = spec.mag[f * bins + k]
          s += m * m
        }
        return s
      }
      const halfWidth = 2
      for (let f = 0; f < target.frames; f++) {
        const t = (f * hop) / rate
        let j = 0
        while (j + 1 < F && current.times[j + 1] <= t) j++
        const u = j + 1 < F ? clamp((t - current.times[j]) / (current.times[j + 1] - current.times[j]), 0, 1) : 0
        const used = new Uint8Array(bins)
        current.sources.forEach((s, si) => {
          const f0a = s.f0[j]
          const f0b = s.f0[Math.min(j + 1, F - 1)]
          const f0 = f0a && f0b ? f0a + (f0b - f0a) * u : f0a || f0b
          if (!f0) return
          // Harmonic regions stop half way to the neighbours.
          const w = Math.max(0, Math.min(halfWidth, Math.floor(f0 / (2 * binHz))))
          for (let k = 1; k <= s.K; k++) {
            const c = Math.round((f0 * stretch(k, s.B)) / binHz)
            if (c >= bins - 1) break
            add(sourceSlots[si], s.K, j, u, k - 1, energy(target, f, c - w, c + w), energy(ours, f, c - w, c + w))
            for (let q = c - w; q <= c + w; q++) if (q >= 0 && q < bins) used[q] = 1
          }
        })
        if (current.lanes) {
          const { L, freq } = current.lanes
          for (let l = 0; l < L; l++) {
            const fa = freq[j * L + l]
            const fb = freq[Math.min(j + 1, F - 1) * L + l]
            const c = Math.round((fa + (fb - fa) * u) / binHz)
            if (c >= bins - 1) continue
            add(laneSlot, L, j, u, l, energy(target, f, c - halfWidth, c + halfWidth), energy(ours, f, c - halfWidth, c + halfWidth))
            for (let q = c - halfWidth; q <= c + halfWidth; q++) if (q >= 0 && q < bins) used[q] = 1
          }
        }
        for (let b = 0; b < NB; b++) {
          const k0 = Math.ceil(BAND_EDGES[b] / binHz)
          const k1 = Math.min(bins - 1, Math.floor(BAND_EDGES[b + 1] / binHz))
          let tsum = 0
          let rsum = 0
          for (let k = k0; k <= k1; k++) {
            if (used[k]) continue
            tsum += target.mag[f * bins + k] ** 2
            rsum += ours.mag[f * bins + k] ** 2
          }
          add(noiseSlot, NB, j, u, b, tsum, rsum)
        }
      }
      const update = (array, which, width) => {
        for (let i = 0; i < F * width; i++) {
          const t = accT[which][i]
          const r = accR[which][i]
          if (array[i] <= FLOOR_DB || t <= 0 || r <= 0) continue
          array[i] = Math.max(FLOOR_DB + 1, array[i] + clamp(0.5 * 10 * Math.log10(t / r), -6, 6))
        }
      }
      next.sources.forEach((s, si) => update(s.amp, sourceSlots[si], s.K))
      if (next.lanes) update(next.lanes.amp, laneSlot, next.lanes.L)
      // Noise bands that are silent but have target energy left can come alive.
      for (let i = 0; i < F * NB; i++) {
        const t = accT[noiseSlot][i]
        const r = accR[noiseSlot][i]
        if (next.noise[i] > FLOOR_DB && t > 0 && r > 0) next.noise[i] = Math.max(FLOOR_DB + 1, next.noise[i] + clamp(0.5 * 10 * Math.log10(t / r), -6, 6))
      }
      const yNext = await renderAsync(next, { rate, seconds: x.length / rate }, pace)
      const nextLoss = M.mrstft(x, yNext)
      await tick((pass + 1) / passes)
      if (nextLoss < loss) {
        const gain = (loss - nextLoss) / loss
        current = next
        y = yNext
        loss = nextLoss
        history.push(loss)
        onLoss?.(history)
        if (gain < 0.01) break
      } else {
        break
      }
    }
    return { model: current, history }
  }

  /**
   * Sharpens onsets (design §8.2, a temporal pass after the spectral ones). The
   * analysis window, up to 150 ms long, smears each onset over its first frames: the
   * model rises late and leaks energy before the onset. Onsets keep dense breakpoints
   * (5 ms apart), so here each of those is moved, as a whole, towards the original's
   * energy within ±2.5 ms of it. A pass is kept only if the MR-STFT loss doesn't rise
   * by more than 1 %.
   */
  async function sharpen(model, x, rate, { passes = 4, onsets = [0], tick = async () => {} } = {}) {
    // Each onset to the sample: the first point (1 ms RMS) within 20 dB of the next
    // 30 ms's peak, searched ±10 ms around the detected frame. Breakpoints go in just
    // before it and at it, so the model can step where the sound steps (Δt ≥ 1 ms).
    const ms = Math.max(1, Math.round(0.001 * rate))
    const before = new Set()
    for (const t of onsets) {
      const env = []
      const from = Math.max(0, Math.round((t - 0.01) * rate))
      const to = Math.min(x.length - ms, Math.round((t + 0.04) * rate))
      for (let i = from; i < to; i += ms) {
        let s = 0
        for (let j = i; j < i + ms; j++) s += x[j] * x[j]
        env.push([i, s])
      }
      if (env.length < 3) continue
      const peak = Math.max(...env.slice(0, Math.round(0.04 * 1000)).map(([, s]) => s))
      const hit = env.find(([, s]) => s >= peak * 0.01)
      if (!hit) continue
      const at = hit[0] / rate
      if (at < 0.002) continue
      model = insertBreakpoint(insertBreakpoint(model, at - 0.001), at)
      before.add(Math.round((at - 0.001) * 1000))
    }
    const F = model.times.length
    const half = Math.round(0.0025 * rate)
    // A breakpoint just before an onset reads the 5 ms before it; others ±2.5 ms.
    const energy = (signal, t) => {
      const c = Math.round(t * rate)
      const pre = before.has(Math.round(t * 1000))
      let s = 0
      for (let i = Math.max(0, pre ? c - 2 * half : c - half); i < Math.min(signal.length, pre ? c : c + half); i++) s += signal[i] * signal[i]
      return s
    }
    const dense = []
    for (let j = 0; j < F; j++) {
      const before = j > 0 ? model.times[j] - model.times[j - 1] : 0
      const after = j + 1 < F ? model.times[j + 1] - model.times[j] : 1
      if (Math.min(after, before || after) <= 0.0055) dense.push(j)
    }
    if (!dense.length) return model
    // The model is causal, so only the stretch up to the last onset region needs
    // rendering, and the loss only looks at the onset regions (−50 ms … +150 ms).
    const last = Math.max(...dense.map((j) => model.times[j]))
    const seconds = Math.min(x.length / rate, last + 0.2)
    const regions = []
    for (const j of dense) {
      const from = Math.max(0, Math.round((model.times[j] - 0.05) * rate))
      const to = Math.min(Math.round(seconds * rate), Math.round((model.times[j] + 0.15) * rate))
      if (regions.length && from <= regions[regions.length - 1][1]) regions[regions.length - 1][1] = Math.max(regions[regions.length - 1][1], to)
      else regions.push([from, to])
    }
    const gather = (signal) => {
      const out = new Float32Array(regions.reduce((s, [a, b]) => s + b - a, 0))
      let at = 0
      for (const [a, b] of regions) {
        out.set(signal.subarray(a, b), at)
        at += b - a
      }
      return out
    }
    const reference = gather(x)
    let current = model
    let y = await renderAsync(current, { rate, seconds }, tick)
    let loss = M.mrstft(reference, gather(y))
    for (let pass = 0; pass < passes; pass++) {
      const next = clone(current)
      const shift = (array, width, j, delta) => {
        for (let i = j * width; i < (j + 1) * width; i++) if (array[i] > FLOOR_DB) array[i] = clamp(array[i] + delta, FLOOR_DB + 1, 20)
      }
      for (const j of dense) {
        const target = energy(x, current.times[j])
        const ours = energy(y, current.times[j])
        if (ours <= 1e-12) continue
        // Silence before an onset pulls the breakpoint down hard; elsewhere move 70 %.
        const delta = target <= 1e-12 ? -20 : clamp(0.7 * 10 * Math.log10(target / ours), -20, 12)
        for (const s of next.sources) shift(s.amp, s.K, j, delta)
        if (next.lanes) shift(next.lanes.amp, next.lanes.L, j, delta)
        shift(next.noise, NB, j, delta)
      }
      const yNext = await renderAsync(next, { rate, seconds }, tick)
      const nextLoss = M.mrstft(reference, gather(yNext))
      if (nextLoss > loss * 1.01) break
      current = next
      y = yNext
      loss = Math.min(loss, nextLoss)
    }
    return current
  }

  /**
   * A model with one more breakpoint at `t` (rounded to 1 ms), its values
   * interpolated as the synth would read them. Nothing changes if one is within 1 ms.
   */
  function insertBreakpoint(model, t) {
    t = Math.round(t * 1000) / 1000
    const F = model.times.length
    if (model.times.some((v) => Math.abs(v - t) < 0.0009) || t <= 0 || t >= model.times[F - 1]) return model
    let j = 0
    while (j + 1 < F && model.times[j + 1] <= t) j++
    const u = (t - model.times[j]) / (model.times[j + 1] - model.times[j])
    const grow = (array, width, mix) => {
      const out = new Float64Array((F + 1) * width)
      out.set(array.subarray(0, (j + 1) * width), 0)
      for (let i = 0; i < width; i++) out[(j + 1) * width + i] = mix(array[j * width + i], array[(j + 1) * width + i])
      out.set(array.subarray((j + 1) * width), (j + 2) * width)
      return out
    }
    const lerp = (a, b) => a + (b - a) * u
    const times = new Float64Array(F + 1)
    times.set(model.times.subarray(0, j + 1))
    times[j + 1] = t
    times.set(model.times.subarray(j + 1), j + 2)
    return {
      ...model,
      times,
      sources: model.sources.map((s) => ({ ...s, f0: grow(s.f0, 1, (a, b) => (a && b ? lerp(a, b) : a || b)), amp: grow(s.amp, s.K, lerp) })),
      lanes: model.lanes && { ...model.lanes, freq: grow(model.lanes.freq, model.lanes.L, lerp), amp: grow(model.lanes.amp, model.lanes.L, lerp) },
      noise: grow(model.noise, NB, lerp),
    }
  }

  function clone(model) {
    return {
      ...model,
      times: Float64Array.from(model.times),
      sources: model.sources.map((s) => ({ ...s, f0: Float64Array.from(s.f0), amp: Float64Array.from(s.amp) })),
      lanes: model.lanes && { ...model.lanes, freq: Float64Array.from(model.lanes.freq), amp: Float64Array.from(model.lanes.amp), moving: Uint8Array.from(model.lanes.moving) },
      noise: Float64Array.from(model.noise),
    }
  }

  /** Thins with ε doubling from 0.5 dB, then drops the weakest lanes or harmonics, until it fits. */
  async function fit(model, onsetFrames, budget = MAX_BYTES, tick = async () => {}) {
    let current = model
    for (let attempt = 0; attempt < 6; attempt++) {
      const vectors = frameVectors(current)
      for (let epsilon = 0.5; epsilon <= 8; epsilon *= 2) {
        const thinned = thin(current, epsilon, onsetFrames, vectors)
        const bytes = encode(thinned)
        if (bytes.length <= budget) return { model: thinned, epsilon, bytes }
        await tick()
      }
      current = shrink(current)
    }
    throw new Error("model does not fit")
  }

  /** Keeps the strongest three quarters of the lanes or harmonics. */
  function shrink(model) {
    const keepCount = (n) => Math.max(1, Math.floor(n * 0.75))
    const next = clone(model)
    const F = model.times.length
    next.sources = model.sources.map((s) => {
      const K = keepCount(s.K)
      const amp = new Float64Array(F * K)
      for (let f = 0; f < F; f++) amp.set(s.amp.subarray(f * s.K, f * s.K + K), f * K)
      return { ...s, K, amp }
    })
    if (model.lanes) {
      const { L, freq, amp, moving } = model.lanes
      const energy = Array.from({ length: L }, (_, l) => {
        let e = 0
        for (let f = 0; f < F; f++) e += fromDb(amp[f * L + l]) ** 2
        return [e, l]
      }).sort((a, b) => b[0] - a[0])
      const kept = energy.slice(0, keepCount(L)).map(([, l]) => l)
      const L2 = kept.length
      const f2 = new Float64Array(F * L2)
      const a2 = new Float64Array(F * L2)
      for (let f = 0; f < F; f++) {
        kept.forEach((l, i) => {
          f2[f * L2 + i] = freq[f * L + l]
          a2[f * L2 + i] = amp[f * L + l]
        })
      }
      next.lanes = { L: L2, freq: f2, amp: a2, moving: Uint8Array.from(kept, (l) => moving[l]) }
    }
    return next
  }

  /**
   * The whole pipeline (design §8.1) on a mono signal. Options: progress(fraction),
   * pause() (await between chunks), tier (force one), chord ("auto" | "one"),
   * refine (passes, default 8), refVelocity.
   */
  async function learn(signal, rate, options = {}) {
    const { progress, pause, passes = 8, refVelocity = 100 } = options
    const tick = pacer(progress, pause)
    const prepared = prepare(signal, rate)
    const analysis = await analyse(prepared.x, rate, { ...options, progress: (f) => progress?.(f * 0.5) })
    await tick(0.5)
    const frameLevel = frameModel(analysis)
    await tick(0.5)
    frameLevel.refVelocity = refVelocity
    frameLevel.hold = holdRegion(frameLevel)
    await tick(0.5)
    let { model, epsilon } = await fit(frameLevel, analysis.onsetFrames, MAX_BYTES, () => tick(0.5))
    const refined = passes ? await refine(decode(encode(model)), prepared.x, rate, { passes, tick: (f) => tick(0.5 + 0.45 * f), onLoss: options.onLoss }) : { model, history: [] }
    if (passes) {
      const onsets = [0, ...analysis.onsetFrames.map((f) => f * HOP_SECONDS)]
      const sharp = await sharpen(refined.model, prepared.x, rate, { onsets, tick: () => tick(0.97) })
      // The onset breakpoints cost a few bytes; a model at the limit keeps its old onsets.
      if (encode(sharp).length <= MAX_BYTES) refined.model = sharp
    }
    model = refined.model
    const bytes = encode(model)
    progress?.(1)
    return { model: decode(bytes), bytes, epsilon, history: refined.history, features: analysis.features, tier: analysis.tier, cut: prepared.cut, prepared }
  }

  /** Base64 of the model bytes, as stored in the custom state. */
  function toBase64(bytes) {
    let s = ""
    for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
    return btoa(s)
  }
  function fromBase64(text) {
    const s = atob(text)
    return Uint8Array.from(s, (c) => c.charCodeAt(0))
  }

  root.CathulhuLearn = {
    bandLeakage,
    unleak,
    VERSION,
    MAX_BYTES,
    MAX_SECONDS,
    NB,
    BAND_EDGES,
    MAX_HARMONICS,
    MAX_LANES,
    FLOOR_DB,
    THRESHOLDS,
    VELOCITY,
    DEFAULTS,
    yin,
    spectra,
    track,
    multiF0,
    prepare,
    analyse,
    pickTier,
    frameModel,
    holdRegion,
    thin,
    fit,
    encode,
    decode,
    render,
    refine,
    learn,
    toBase64,
    fromBase64,
    laneHz,
    laneCode,
  }
})(globalThis)
