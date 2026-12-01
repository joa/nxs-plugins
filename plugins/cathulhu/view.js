// Cathulhu's page: learning a dropped sound, saving the model, and drawing it.
//
// The dropped file is decoded and analysed here, on the producer's machine. Nothing is
// uploaded or saved but the model (learn.js): the audio stays in this page until the
// next sound, so the producer can learn it again as another tier.
;(function () {
  const L = globalThis.CathulhuLearn
  NXS.mount()

  // State keys besides the model; the DSP reads only "model".
  const STATE_LIMIT = 65536
  const DECODE_RATE = 44100
  const TIER_WORDS = { H: "a note", I: "a bell", C: "a chord", c: "a chord", N: "a hit", G: "a texture" }

  const display = document.querySelector(".model")
  const canvas = display.querySelector("canvas")
  const message = display.querySelector(".message")
  const facts = display.querySelector(".facts")
  const force = display.querySelector(".force")
  const tierText = document.querySelector(".tier")
  const picker = document.querySelector(".learn input")

  // Speed and its synced twin share one cell; Sync only swaps which one is visible.
  const free = document.querySelector(".speed .free")
  const synced = document.querySelector(".speed .synced")
  NXS.param(8).onChange((p) => {
    free.style.visibility = p.plain >= 0.5 ? "hidden" : "visible"
    synced.style.visibility = p.plain >= 0.5 ? "visible" : "hidden"
  })

  let model = null
  let playheads = null
  let audio = null // { signal, rate } of the last dropped sound, never saved
  let learning = false
  // ── Drawing: time across, log frequency up (40 Hz – 20 kHz) ──
  //
  // The model is thousands of strokes and changes only with the state or the size, so
  // it is drawn once into a canvas of its own. While notes play, a frame copies that
  // picture and draws only the playheads over it.
  const picture = document.createElement("canvas")
  let stale = true
  const pad = 14
  const styles = getComputedStyle(document.body)
  const accent = styles.getPropertyValue("--nxs-accent").trim()
  const accent2 = styles.getPropertyValue("--nxs-accent-2").trim()
  // The canvas's size, kept from the observer: reading it while drawing would lay the
  // page out again on every buffer.
  let w = 0
  let h = 0

  // ── Learning ──

  async function decode(file) {
    const bytes = await file.arrayBuffer()
    const context = new OfflineAudioContext(1, 1, DECODE_RATE)
    const buffer = await context.decodeAudioData(bytes)
    const signal = new Float32Array(buffer.length)
    for (let c = 0; c < buffer.numberOfChannels; c++) {
      const data = buffer.getChannelData(c)
      for (let i = 0; i < data.length; i++) signal[i] += data[i] / buffer.numberOfChannels
    }
    return { signal, rate: buffer.sampleRate, channels: buffer.numberOfChannels }
  }

  const bar = () => message.querySelector(".bar i")

  async function learn(tier) {
    if (!audio || learning) return
    learning = true
    force.classList.remove("is-on")
    message.innerHTML = `Listening…<div class="bar"><i></i></div><div class="loss"></div>`
    const lossText = message.querySelector(".loss")
    try {
      const result = await L.learn(audio.signal, audio.rate, {
        tier: tier === "c" ? "C" : tier,
        chord: tier === "C" ? "apart" : "one",
        progress: (f) => (bar().style.width = `${Math.round(100 * f)}%`),
        pause: () => new Promise((resolve) => setTimeout(resolve, 0)),
        onLoss: (history) => {
          if (history.length > 1) lossText.textContent = `refining: ${Math.round(100 * (1 - history[history.length - 1] / history[0]))} % closer`
        },
      })
      const text = L.toBase64(result.bytes)
      const about = {
        bytes: result.bytes.length,
        epsilon: result.epsilon,
        cut: result.cut,
        mono: audio.channels > 1,
        refined: result.history.length > 1 ? +(1 - result.history[result.history.length - 1] / result.history[0]).toFixed(3) : 0,
      }
      const next = { cathulhu: 1, tier: result.model.tier, model: text, about }
      // Over 64 KiB the host refuses the save and wipes the state: never send that.
      const size = new TextEncoder().encode(JSON.stringify(next)).length
      if (size > STATE_LIMIT || text.length > 64000) throw new Error(`the model came out at ${size} bytes`)
      NXS.state.set(next)
      show(next)
      force.classList.add("is-on")
      for (const b of force.querySelectorAll("button")) b.setAttribute("aria-pressed", String(b.dataset.tier === result.model.tier))
    } catch (error) {
      message.textContent = `Couldn't learn that one: ${error.message}`
    } finally {
      learning = false
    }
  }

  async function take(file) {
    if (!file || learning) return
    message.textContent = "Reading…"
    try {
      audio = await decode(file)
    } catch {
      message.textContent = "That file isn't a sound this browser can read."
      return
    }
    await learn(undefined)
  }

  picker.addEventListener("change", () => take(picker.files[0]))
  for (const b of force.querySelectorAll("button")) b.addEventListener("click", () => learn(b.dataset.tier))
  let dragDepth = 0
  document.addEventListener("dragenter", (e) => {
    e.preventDefault()
    dragDepth++
    display.classList.add("is-drop")
  })
  document.addEventListener("dragleave", () => {
    if (--dragDepth <= 0) display.classList.remove("is-drop")
  })
  document.addEventListener("dragover", (e) => {
    e.preventDefault()
    e.dataTransfer.dropEffect = "copy"
  })
  document.addEventListener("drop", (e) => {
    e.preventDefault()
    dragDepth = 0
    display.classList.remove("is-drop")
    take(e.dataTransfer.files[0])
  })

  // ── Showing the state ──

  function show(value) {
    model = null
    if (value && typeof value === "object" && typeof value.model === "string") {
      try {
        model = L.decode(L.fromBase64(value.model))
      } catch {
        model = null
      }
    }
    if (!model) {
      tierText.innerHTML = "the built-in pluck"
      message.innerHTML = learning ? message.innerHTML : "Drop a sound here (up to 10 s), or use “Learn a sound…”"
      facts.textContent = ""
    } else {
      const words = model.tier === "C" ? `a chord, ${model.sources.length} notes` : TIER_WORDS[model.tier]
      tierText.innerHTML = `learned as <b>${words}</b>`
      message.textContent = ""
      const about = value.about ?? {}
      const parts = [`${model.duration.toFixed(1)} s`, `${((about.bytes ?? 0) / 1024).toFixed(1)} KB`]
      if (about.refined) parts.push(`refined ${Math.round(about.refined * 100)} %`)
      if (about.cut) parts.push("cut to 10 s")
      if (about.mono) parts.push("summed to mono")
      facts.textContent = parts.join(" · ")
    }
    stale = true
    NXS.frame(draw)
  }
  NXS.state.onChange(show)

  NXS.onBuffer("voices", (data) => {
    if (playheads && data.every((v, i) => v === playheads[i])) return
    playheads = data.slice()
    NXS.frame(draw)
  })
  new ResizeObserver(() => {
    w = canvas.clientWidth
    h = canvas.clientHeight
    stale = true
    NXS.frame(draw)
  }).observe(canvas)


  function draw() {
    const ratio = window.devicePixelRatio || 1
    if (!w || !h) return
    const width = Math.round(w * ratio)
    const height = Math.round(h * ratio)
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width
      canvas.height = height
    }
    if (stale) {
      stale = false
      picture.width = width
      picture.height = height
      const p = picture.getContext("2d")
      p.setTransform(ratio, 0, 0, ratio, 0, 0)
      p.clearRect(0, 0, w, h)
      if (model) drawModel(p)
    }
    const g = canvas.getContext("2d")
    g.setTransform(1, 0, 0, 1, 0, 0)
    g.clearRect(0, 0, width, height)
    if (!model) return
    g.drawImage(picture, 0, 0)
    g.setTransform(ratio, 0, 0, ratio, 0, 0)
    drawPlayheads(g)
  }

  function drawModel(g) {
    const x = (t) => pad + ((w - 2 * pad) * t) / Math.max(model.duration, 1e-3)
    const y = (hz) => h - pad - ((h - 2 * pad) * Math.log(Math.max(hz, 40) / 40)) / Math.log(500)
    const F = model.times.length
    const peak = Math.max(...model.sources.flatMap((s) => Array.from(s.amp)), ...(model.lanes ? Array.from(model.lanes.amp) : []), ...Array.from(model.noise))
    const alpha = (d) => Math.max(0, Math.min(1, (d - peak + 60) / 60))

    // Hold region.
    if (model.hold && model.hold[1] > model.hold[0]) {
      g.fillStyle = "rgb(255 255 255 / 0.04)"
      g.fillRect(x(model.hold[0]), pad, x(model.hold[1]) - x(model.hold[0]), h - 2 * pad)
    }
    // Noise floor: bands as soft columns.
    for (let f = 0; f + 1 < F; f++) {
      for (let b = 0; b < L.NB; b++) {
        const a = alpha(model.noise[f * L.NB + b]) * 0.35
        if (a < 0.02) continue
        g.fillStyle = `color-mix(in srgb, ${accent2} ${Math.round(a * 100)}%, transparent)`
        g.fillRect(x(model.times[f]), y(L.BAND_EDGES[b + 1]), x(model.times[f + 1]) - x(model.times[f]) + 0.5, y(L.BAND_EDGES[b]) - y(L.BAND_EDGES[b + 1]))
      }
    }
    // Partials as lines.
    g.lineWidth = 1.5
    g.lineCap = "round"
    const segment = (t0, f0, t1, f1, d) => {
      const a = alpha(d)
      if (a < 0.03) return
      g.strokeStyle = `color-mix(in srgb, ${accent} ${Math.round(a * 100)}%, transparent)`
      g.beginPath()
      g.moveTo(x(t0), y(f0))
      g.lineTo(x(t1), y(f1))
      g.stroke()
    }
    for (const s of model.sources) {
      for (let f = 0; f + 1 < F; f++) {
        if (!s.f0[f] || !s.f0[f + 1]) continue
        for (let k = 1; k <= s.K; k++) {
          const factor = k * Math.sqrt(1 + s.B * k * k)
          segment(model.times[f], s.f0[f] * factor, model.times[f + 1], s.f0[f + 1] * factor, Math.max(s.amp[f * s.K + k - 1], s.amp[(f + 1) * s.K + k - 1]))
        }
      }
    }
    if (model.lanes) {
      const { L: lanes, freq, amp } = model.lanes
      for (let f = 0; f + 1 < F; f++) {
        for (let l = 0; l < lanes; l++) {
          segment(model.times[f], freq[f * lanes + l], model.times[f + 1], freq[(f + 1) * lanes + l], Math.min(amp[f * lanes + l], amp[(f + 1) * lanes + l]))
        }
      }
    }
  }

  // A playhead per sounding voice.
  function drawPlayheads(g) {
    if (playheads) {
      g.strokeStyle = accent2
      g.lineWidth = 2
      g.lineCap = "round"
      for (let v = 0; v < playheads.length / 2; v++) {
        const at = playheads[2 * v]
        if (at < 0) continue
        g.globalAlpha = Math.min(1, 0.35 + 4 * playheads[2 * v + 1])
        const px = pad + (w - 2 * pad) * at
        g.beginPath()
        g.moveTo(px, pad)
        g.lineTo(px, h - pad)
        g.stroke()
      }
      g.globalAlpha = 1
    }
  }
})()
