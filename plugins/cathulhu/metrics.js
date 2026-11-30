// Cathulhu's measurements: an FFT, the multi-resolution STFT distance that learning
// minimises, and the distances the gates use (log-spectral distance, attack time,
// transient smear). The UI ships this file (learning uses mrstft); the node tests and
// tools/cathulhu load the same file, so the gates measure with the code that learns.
//
// Definitions are in docs/cathulhu/design.md §9; every one is checked on signals with
// known answers in test.mjs before any gate trusts it.
;(function (root) {
  // ── FFT ────────────────────────────────────────────────────────────────────────
  // In-place iterative radix-2 complex FFT. Twiddles are cached per size.
  const twiddles = new Map()
  function table(n) {
    let t = twiddles.get(n)
    if (!t) {
      t = { cos: new Float64Array(n / 2), sin: new Float64Array(n / 2) }
      for (let i = 0; i < n / 2; i++) {
        t.cos[i] = Math.cos((2 * Math.PI * i) / n)
        t.sin[i] = -Math.sin((2 * Math.PI * i) / n)
      }
      twiddles.set(n, t)
    }
    return t
  }
  function fft(re, im) {
    const n = re.length
    const { cos, sin } = table(n)
    for (let i = 1, j = 0; i < n; i++) {
      let bit = n >> 1
      for (; j & bit; bit >>= 1) j ^= bit
      j ^= bit
      if (i < j) {
        let t = re[i]
        re[i] = re[j]
        re[j] = t
        t = im[i]
        im[i] = im[j]
        im[j] = t
      }
    }
    for (let size = 2; size <= n; size <<= 1) {
      const half = size >> 1
      const step = n / size
      for (let start = 0; start < n; start += size) {
        for (let k = 0; k < half; k++) {
          const c = cos[k * step]
          const s = sin[k * step]
          const a = start + k
          const b = a + half
          const tr = re[b] * c - im[b] * s
          const ti = re[b] * s + im[b] * c
          re[b] = re[a] - tr
          im[b] = im[a] - ti
          re[a] += tr
          im[a] += ti
        }
      }
    }
  }

  const windows = new Map()
  /** A periodic window of length n, cached: "hann" or "bh" (4-term Blackman–Harris). */
  function window(kind, n) {
    const key = `${kind}${n}`
    let w = windows.get(key)
    if (!w) {
      w = new Float64Array(n)
      for (let i = 0; i < n; i++) {
        const x = (2 * Math.PI * i) / n
        w[i] =
          kind === "hann"
            ? 0.5 - 0.5 * Math.cos(x)
            : 0.35875 - 0.48829 * Math.cos(x) + 0.14128 * Math.cos(2 * x) - 0.01168 * Math.cos(3 * x)
      }
      windows.set(key, w)
    }
    return w
  }

  /**
   * Magnitude spectrogram: frames of `size` samples every `hop`, Hann window, the
   * signal zero-padded by half a frame at both ends. Returns { frames, bins, mag }
   * with mag[f * bins + k], k = 0..size/2.
   */
  function stft(x, size, hop, kind = "hann") {
    const w = window(kind, size)
    const bins = size / 2 + 1
    const pad = size / 2
    const frames = Math.max(1, Math.floor((x.length + 2 * pad - size) / hop) + 1)
    const mag = new Float32Array(frames * bins)
    const re = new Float64Array(size)
    const im = new Float64Array(size)
    for (let f = 0; f < frames; f++) {
      const start = f * hop - pad
      for (let i = 0; i < size; i++) {
        const j = start + i
        re[i] = j >= 0 && j < x.length ? x[j] * w[i] : 0
        im[i] = 0
      }
      fft(re, im)
      for (let k = 0; k < bins; k++) mag[f * bins + k] = Math.hypot(re[k], im[k])
    }
    return { frames, bins, mag }
  }

  // ── Distances ─────────────────────────────────────────────────────────────────

  const MR_SIZES = [2048, 1024, 512, 256, 128, 64]

  /**
   * Multi-resolution STFT distance (design §9): the mean over sizes of spectral
   * convergence plus mean absolute log-magnitude difference. Compares the common
   * length. 0 for identical signals.
   */
  function mrstft(reference, candidate, sizes = MR_SIZES) {
    const n = Math.min(reference.length, candidate.length)
    const a = reference.subarray(0, n)
    const b = candidate.subarray(0, n)
    let total = 0
    for (const size of sizes) {
      const A = stft(a, size, size / 4).mag
      const B = stft(b, size, size / 4).mag
      let diff = 0
      let ref = 0
      let log = 0
      for (let i = 0; i < A.length; i++) {
        const d = A[i] - B[i]
        diff += d * d
        ref += A[i] * A[i]
        log += Math.abs(Math.log(A[i] + 1e-5) - Math.log(B[i] + 1e-5))
      }
      total += Math.sqrt(diff / Math.max(ref, 1e-20)) + log / A.length
    }
    return total / sizes.length
  }

  /**
   * Log-spectral distance in dB (design §9): per 2048-point frame, the RMS over bins of
   * the dB difference with both floored at −80 dB re the reference's loudest bin; the
   * mean over frames whose reference energy is within 60 dB of the loudest frame.
   */
  function lsd(reference, candidate, size = 2048) {
    const n = Math.min(reference.length, candidate.length)
    const A = stft(reference.subarray(0, n), size, size / 4)
    const B = stft(candidate.subarray(0, n), size, size / 4)
    const { frames, bins } = A
    let peak = 0
    const energy = new Float64Array(frames)
    for (let f = 0; f < frames; f++) {
      for (let k = 0; k < bins; k++) {
        const v = A.mag[f * bins + k]
        energy[f] += v * v
        if (v > peak) peak = v
      }
    }
    const loudest = Math.max(...energy)
    const floor = peak * 1e-4
    let sum = 0
    let counted = 0
    for (let f = 0; f < frames; f++) {
      if (energy[f] < loudest * 1e-6) continue
      let s = 0
      for (let k = 0; k < bins; k++) {
        const d = 20 * Math.log10(Math.max(A.mag[f * bins + k], floor) / Math.max(B.mag[f * bins + k], floor))
        s += d * d
      }
      sum += Math.sqrt(s / bins)
      counted++
    }
    return counted ? sum / counted : 0
  }

  /** Sliding RMS over `ms`, sampled every `step` ms. */
  function envelope(x, rate, ms = 2, step = 0.25) {
    const width = Math.max(1, Math.round((rate * ms) / 1000))
    const stride = Math.max(1, Math.round((rate * step) / 1000))
    const out = new Float64Array(Math.max(1, Math.floor((x.length - width) / stride) + 1))
    for (let b = 0; b < out.length; b++) {
      let s = 0
      for (let i = b * stride; i < b * stride + width; i++) s += x[i] * x[i]
      out[b] = Math.sqrt(s / width)
    }
    return { values: out, ms: (stride / rate) * 1000 }
  }

  /**
   * Attack time in ms: the 10 % → 90 % rise of the 2 ms sliding RMS towards its first
   * maximum (found by climbing from the first point within 1 dB of the global peak),
   * with linear interpolation between points.
   */
  function attackTime(x, rate) {
    const { values, ms } = envelope(x, rate)
    let peak = 0
    for (const v of values) peak = Math.max(peak, v)
    if (peak === 0) return 0
    let top = values.findIndex((v) => v >= peak * 0.891)
    while (top + 1 < values.length && values[top + 1] >= values[top]) top++
    const level = (fraction) => {
      const target = values[top] * fraction
      for (let i = 0; i <= top; i++) {
        if (values[i] >= target) {
          const before = i > 0 ? values[i - 1] : 0
          return i - 1 + (target - before) / Math.max(values[i] - before, 1e-30)
        }
      }
      return top
    }
    return (level(0.9) - level(0.1)) * ms
  }

  /** One-pole-pair high-pass (two cascaded first-order sections) at `hz`. */
  function highPass(x, rate, hz) {
    const a = Math.exp((-2 * Math.PI * hz) / rate)
    let y = Float64Array.from(x)
    for (let pass = 0; pass < 2; pass++) {
      const out = new Float64Array(y.length)
      let prevIn = 0
      let prevOut = 0
      for (let i = 0; i < y.length; i++) {
        prevOut = a * (prevOut + y[i] - prevIn)
        prevIn = y[i]
        out[i] = prevOut
      }
      y = out
    }
    return y
  }

  /** Transient smear in ms: the attack time of the energy above `hz` (design §9). */
  function smear(x, rate, hz = 2000) {
    return attackTime(highPass(x, rate, hz), rate)
  }

  /** Scales `candidate` so its RMS over the common span equals `reference`'s. */
  function levelMatch(reference, candidate) {
    const n = Math.min(reference.length, candidate.length)
    let a = 0
    let b = 0
    for (let i = 0; i < n; i++) {
      a += reference[i] * reference[i]
      b += candidate[i] * candidate[i]
    }
    const g = b > 0 ? Math.sqrt(a / b) : 0
    return candidate.map((s) => s * g)
  }

  root.CathulhuMetrics = { fft, window, stft, mrstft, lsd, envelope, attackTime, smear, highPass, levelMatch, MR_SIZES }
})(globalThis)
