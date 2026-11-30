// A reference track for Custom mode: decoded and measured in the UI, on the user's
// machine. Nothing is uploaded; only the 62 band values go into the custom state.
//
// The measurement is "ltas-1", the same one the genre tables were built with
// (tools/genre-tables/ltas.py) and the plugin learns with (crates/dsp/src/spectrum.rs):
// the mean over every audible frame of a whole file, in dB re its K-weighted power.
// test.mjs checks it against the fixture both of those reproduce.
//
// The UI document has no workers, so `measure` analyses a few frames at a time and
// yields between them: a four-minute song takes about a second without freezing the
// page.
;(function (root) {
  const BANDS = 31
  const centre = (i) => 1000 * 2 ** ((i - 17) / 3)
  const frameSize = (rate) => (rate <= 50000 ? 8192 : rate <= 100000 ? 16384 : 32768)
  // A frame counts when its K-weighted power is above −70 LUFS.
  const AUDIBLE = 10 ** ((-70 + 0.691) / 10)
  // Files longer than this are measured over their first ten minutes.
  const MAX_SECONDS = 600
  // The tables were built mostly from 44.1 kHz files; the measurement barely depends
  // on the rate, but decoding at the same one keeps the band edges the same.
  const DECODE_RATE = 44100

  // |H|² of the two K-weighting stages at `hz` (crates/dsp/src/loudness.rs).
  function kPowerGain(rate) {
    const stage = (b, a) => (w) => {
      const [c1, s1, c2, s2] = [Math.cos(w), Math.sin(w), Math.cos(2 * w), Math.sin(2 * w)]
      const br = b[0] + b[1] * c1 + b[2] * c2
      const bi = -b[1] * s1 - b[2] * s2
      const ar = 1 + a[0] * c1 + a[1] * c2
      const ai = -a[0] * s1 - a[1] * s2
      return (br * br + bi * bi) / (ar * ar + ai * ai)
    }
    let [f0, gain, q] = [1681.974450955533, 3.999843853973347, 0.7071752369554196]
    let k = Math.tan((Math.PI * f0) / rate)
    const vh = 10 ** (gain / 20)
    const vb = vh ** 0.4996667741545416
    let a0 = 1 + k / q + k * k
    const shelf = stage(
      [(vh + (vb * k) / q + k * k) / a0, (2 * (k * k - vh)) / a0, (vh - (vb * k) / q + k * k) / a0],
      [(2 * (k * k - 1)) / a0, (1 - k / q + k * k) / a0],
    )
    ;[f0, q] = [38.13547087602444, 0.5003270373238773]
    k = Math.tan((Math.PI * f0) / rate)
    a0 = 1 + k / q + k * k
    const highPass = stage([1, -2, 1], [(2 * (k * k - 1)) / a0, (1 - k / q + k * k) / a0])
    return (hz) => {
      const w = (2 * Math.PI * hz) / rate
      return shelf(w) * highPass(w)
    }
  }

  // In-place radix-2 complex FFT, as crates/dsp/src/fft.rs.
  function makeFft(n) {
    const cos = new Float64Array(n / 2)
    const sin = new Float64Array(n / 2)
    for (let i = 0; i < n / 2; i++) {
      cos[i] = Math.cos((2 * Math.PI * i) / n)
      sin[i] = -Math.sin((2 * Math.PI * i) / n)
    }
    return (re, im) => {
      for (let i = 1, j = 0; i < n; i++) {
        let bit = n >> 1
        for (; j & bit; bit >>= 1) j ^= bit
        j ^= bit
        if (i < j) {
          ;[re[i], re[j]] = [re[j], re[i]]
          ;[im[i], im[j]] = [im[j], im[i]]
        }
      }
      for (let len = 2; len <= n; len <<= 1) {
        const step = n / len
        for (let start = 0; start < n; start += len) {
          for (let k = 0; k < len / 2; k++) {
            const wr = cos[k * step]
            const wi = sin[k * step]
            const a = start + k
            const b = a + len / 2
            const tr = re[b] * wr - im[b] * wi
            const ti = re[b] * wi + im[b] * wr
            re[b] = re[a] - tr
            im[b] = im[a] - ti
            re[a] += tr
            im[a] += ti
          }
        }
      }
    }
  }

  /**
   * Measures ltas-1 of a stereo signal. Returns { mid, side, frames } (dB re
   * loudness, 31 bands each), or null if nothing in it is audible. `yieldEvery`
   * frames it awaits `pause()` (a macrotask in the UI) and reports `progress(0..1)`.
   */
  async function measure(left, right, rate, { pause = null, yieldEvery = 24, progress = () => {} } = {}) {
    const n = frameSize(rate)
    const half = n / 2
    const window = new Float64Array(n)
    let sumSq = 0
    for (let i = 0; i < n; i++) {
      window[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / n)
      sumSq += window[i] * window[i]
    }
    const norm = 2 / (n * sumSq)
    const binHz = rate / n
    const bands = []
    for (let b = 0; b < BANDS; b++) {
      const c = centre(b)
      const lo = c * 2 ** (-1 / 6)
      const hi = Math.min(c * 2 ** (1 / 6), rate / 2)
      const first = Math.max(Math.floor(lo / binHz - 0.5), 1)
      const last = Math.min(Math.ceil(hi / binHz + 0.5), half - 1)
      const weights = []
      for (let k = first; k <= last; k++) {
        const [a, z] = [(k - 0.5) * binHz, (k + 0.5) * binHz]
        weights.push(Math.max((Math.min(z, hi) - Math.max(a, lo)) / binHz, 0))
      }
      bands.push({ first, weights })
    }
    const kGain = kPowerGain(rate)
    const kWeights = new Float64Array(half)
    for (let k = 1; k < half; k++) kWeights[k] = kGain(k * binHz)

    const fft = makeFft(n)
    const re = new Float64Array(n)
    const im = new Float64Array(n)
    const pm = new Float64Array(half)
    const ps = new Float64Array(half)
    const sumMid = new Float64Array(BANDS)
    const sumSide = new Float64Array(BANDS)
    let sumK = 0
    let kept = 0
    const length = Math.min(left.length, right.length)
    const starts = length >= n ? Math.floor((length - n) / half) + 1 : 0
    for (let f = 0; f < starts; f++) {
      const s = f * half
      // Mid in the real part, side in the imaginary part: one FFT for both.
      for (let i = 0; i < n; i++) {
        re[i] = 0.5 * (left[s + i] + right[s + i]) * window[i]
        im[i] = 0.5 * (left[s + i] - right[s + i]) * window[i]
      }
      fft(re, im)
      let kPower = 0
      for (let k = 1; k < half; k++) {
        const [zr, zi, wr, wi] = [re[k], im[k], re[n - k], -im[n - k]]
        const [mr, mi] = [0.5 * (zr + wr), 0.5 * (zi + wi)]
        const [sr, si] = [0.5 * (zi - wi), -0.5 * (zr - wr)]
        pm[k] = (mr * mr + mi * mi) * norm
        ps[k] = (sr * sr + si * si) * norm
        kPower += 2 * kWeights[k] * (pm[k] + ps[k])
      }
      if (kPower > AUDIBLE) {
        kept++
        sumK += kPower
        bands.forEach(({ first, weights }, b) => {
          for (let j = 0; j < weights.length; j++) {
            sumMid[b] += weights[j] * pm[first + j]
            sumSide[b] += weights[j] * ps[first + j]
          }
        })
      }
      if (pause && f % yieldEvery === yieldEvery - 1) {
        progress((f + 1) / starts)
        await pause()
      }
    }
    if (kept === 0) return null
    const db = (sum) => 10 * Math.log10(Math.max(sum / kept / (sumK / kept), 1e-10))
    return { mid: Array.from(sumMid, db), side: Array.from(sumSide, db), frames: kept }
  }

  /** Decodes an audio file's bytes with the browser's own decoders (no upload). */
  async function decode(bytes) {
    const context = new OfflineAudioContext(2, 1, DECODE_RATE)
    const buffer = await context.decodeAudioData(bytes)
    const frames = Math.min(buffer.length, MAX_SECONDS * buffer.sampleRate)
    const left = buffer.getChannelData(0).subarray(0, frames)
    const right = buffer.numberOfChannels > 1 ? buffer.getChannelData(1).subarray(0, frames) : left
    return { left, right, rate: buffer.sampleRate, seconds: buffer.duration }
  }

  root.FinalCatReference = { BANDS, measure, decode }
})(globalThis)
