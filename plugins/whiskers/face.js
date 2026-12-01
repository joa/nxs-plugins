// The cat in Whiskers' display: one whisker per note, each vibrating with its modes.
//
// The DSP sends "whiskers": for each of up to 8 notes, its key (−1: none) and the
// amplitude of each of its modes (up to 10). A whisker is drawn as a string from the
// cheek to the edge, displaced by the sum of its modes' standing waves: mode k bends
// it in k half-waves, as far as that mode is loud. Each new buffer moves the phases
// on, so a ringing whisker shimmers and a silent one lies still. The kit drops a
// buffer equal to the last, so in silence nothing is drawn at all.
//
// The face itself (head, eyes, nose) never changes: it is drawn once per size into a
// canvas of its own and copied under the whiskers.

/* global NXS */
// eslint-disable-next-line no-unused-vars
const Face = (() => {
  const STRIDE = 11
  const MAX = 8
  const NOTE_NAMES = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"]
  // The head of icon.svg, in its own 260-unit coordinates.
  const HEAD = "M58 120 L56 30 L104 66 Q130 58 156 66 L204 30 L202 120 C206 176 172 214 130 214 C88 214 54 176 58 120 Z"
  const EARS = "M70 58 L72 92 L94 72 Z M190 58 L188 92 L166 72 Z"

  function mount(canvas, { hits, match }) {
    const ctx = canvas.getContext("2d")
    const css = getComputedStyle(document.body)
    const color = (name) => css.getPropertyValue(name).trim()
    const colors = {
      cheek: color("--wk-cheek"),
      tip: color("--wk-tip"),
      violet: color("--wk-violet"),
      pink: color("--wk-pink"),
      accent: color("--nxs-accent"),
      ink: color("--nxs-ink-dim"),
    }
    let W = 0
    let H = 0
    let scale = 1
    let face = null // the static face, drawn once per size
    let geometry = null
    let data = new Float32Array(MAX * STRIDE).fill(0)
    for (let w = 0; w < MAX; w++) data[w * STRIDE] = -1
    let step = 0

    // Sized from its box whenever the box changes, never once at load: a host may lay
    // the frame out at zero size first (Audiotool does).
    new ResizeObserver(() => {
      const dpr = window.devicePixelRatio || 1
      W = canvas.clientWidth
      H = canvas.clientHeight
      if (W === 0 || H === 0) return
      canvas.width = Math.round(W * dpr)
      canvas.height = Math.round(H * dpr)
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
      scale = dpr
      layout()
      NXS.frame(draw)
    }).observe(canvas)

    // Where everything goes for the current size: the icon's head, scaled to the
    // display's height, and eight whisker anchors (four a side, low notes left).
    function layout() {
      const s = (H * 0.92) / 184
      const ox = W / 2 - 130 * s
      const oy = H * 0.04 - 30 * s
      const at = (x, y) => [ox + x * s, oy + y * s]
      // A fan: the roots close together on the cheeks, the tips spread over the
      // display's height, with room past each tip for the note's name.
      const anchors = []
      for (let side = 0; side < 2; side++) {
        for (let i = 0; i < 4; i++) {
          // Bottom whisker first: within a side, notes rise upwards.
          const [x0, y0] = at(side === 0 ? 100 : 160, 192 - i * 8)
          const x1 = side === 0 ? 64 : W - 64
          const y1 = H * (0.86 - i * 0.16)
          anchors.push({ x0, y0, x1, y1 })
        }
      }
      geometry = { s, ox, oy, anchors }
      face = paintFace()
    }

    function paintFace() {
      const off = document.createElement("canvas")
      off.width = Math.round(W * scale)
      off.height = Math.round(H * scale)
      const c = off.getContext("2d")
      c.setTransform(scale, 0, 0, scale, 0, 0)
      const { s, ox, oy } = geometry
      c.save()
      c.translate(ox, oy)
      c.scale(s, s)
      const head = new Path2D(HEAD)
      const tube = c.createLinearGradient(40, 20, 220, 230)
      tube.addColorStop(0, colors.accent)
      tube.addColorStop(0.55, colors.violet)
      tube.addColorStop(1, colors.pink)
      c.fillStyle = "#0b0b22"
      c.fill(head)
      // The glow under the line: a few widening, fading strokes (no filters).
      for (const [width, alpha] of [[16, 0.08], [11, 0.14], [7, 0.3]]) {
        c.globalAlpha = alpha
        c.strokeStyle = tube
        c.lineWidth = width
        c.lineJoin = "round"
        c.stroke(head)
      }
      c.globalAlpha = 1
      c.lineWidth = 4.5
      c.stroke(head)
      c.globalAlpha = 0.8
      c.strokeStyle = colors.violet
      c.lineWidth = 3
      c.stroke(new Path2D(EARS))
      c.globalAlpha = 1
      // Eyes.
      for (const x of [102, 158]) {
        const eye = c.createRadialGradient(x, 124, 2, x, 128, 20)
        eye.addColorStop(0, "#fff1c9")
        eye.addColorStop(0.45, colors.cheek)
        eye.addColorStop(1, "#d9733a")
        c.fillStyle = eye
        c.beginPath()
        c.ellipse(x, 128, 17, 19, 0, 0, 2 * Math.PI)
        c.fill()
        c.fillStyle = "#14102e"
        c.beginPath()
        c.ellipse(x, 129, 5, 14, 0, 0, 2 * Math.PI)
        c.fill()
        c.fillStyle = "rgb(255 255 255 / 0.9)"
        c.beginPath()
        c.arc(x - 6, 120, 3.6, 0, 2 * Math.PI)
        c.fill()
      }
      // Nose and mouth.
      c.fillStyle = colors.pink
      c.fill(new Path2D("M121 160 L139 160 L130 171 Z"))
      c.strokeStyle = colors.pink
      c.lineWidth = 3.5
      c.lineCap = "round"
      c.stroke(new Path2D("M130 171 Q130 182 118 184 M130 171 Q130 182 142 184"))
      c.restore()
      return off
    }

    /** A mode's amplitude as a share of the most a whisker shows (−90..−20 dB). */
    const loudness = (amplitude) => {
      if (!(amplitude > 0)) return 0
      const db = 20 * Math.log10(amplitude)
      return Math.min(1, Math.max(0, (db + 90) / 70))
    }

    function draw() {
      if (!geometry || W === 0) return
      ctx.clearRect(0, 0, W, H)
      ctx.drawImage(face, 0, 0, W, H)
      step += 1
      const notes = []
      for (let w = 0; w < MAX; w++) if (data[w * STRIDE] >= 0) notes.push(w)
      const left = Math.ceil(notes.length / 2)
      // Positions: the lowest notes on the left side, bottom up; the rest right.
      const place = (rank) => (rank < left ? rank : 4 + rank - left)
      const used = new Set(notes.map((_, rank) => place(rank)))
      // Unused whiskers: a faint still line, so the face never changes shape.
      ctx.lineCap = "round"
      for (let p = 0; p < 8; p++) {
        if (used.has(p)) continue
        const a = geometry.anchors[p]
        ctx.globalAlpha = 0.14
        ctx.strokeStyle = colors.ink
        ctx.lineWidth = 2
        ctx.beginPath()
        ctx.moveTo(a.x0, a.y0)
        ctx.lineTo(a.x0 + 0.55 * (a.x1 - a.x0), a.y0 + 0.55 * (a.y1 - a.y0))
        ctx.stroke()
      }
      notes.forEach((w, rank) => whisker(geometry.anchors[place(rank)], w))
      ctx.globalAlpha = 1
    }

    function whisker(a, w) {
      const base = w * STRIDE
      const key = data[base]
      const amps = []
      let total = 0
      for (let k = 1; k < STRIDE; k++) {
        const l = loudness(data[base + k])
        amps.push(l)
        total = Math.max(total, l)
      }
      const dx = a.x1 - a.x0
      const dy = a.y1 - a.y0
      const length = Math.hypot(dx, dy)
      const nx = -dy / length
      const ny = dx / length
      const N = 48
      const path = new Path2D()
      for (let i = 0; i <= N; i++) {
        const s = i / N
        let d = 0
        amps.forEach((l, k) => {
          if (l === 0) return
          const half = k + 1
          // Each mode turns at its own rate, so the shape keeps changing.
          d += ((l * 12) / Math.sqrt(half)) * Math.sin(half * Math.PI * s) * Math.cos(step * (0.9 + 0.37 * half))
        })
        const x = a.x0 + dx * s + nx * d
        const y = a.y0 + dy * s + ny * d
        if (i === 0) path.moveTo(x, y)
        else path.lineTo(x, y)
      }
      const gradient = ctx.createLinearGradient(a.x0, a.y0, a.x1, a.y1)
      gradient.addColorStop(0, colors.cheek)
      gradient.addColorStop(1, colors.tip)
      ctx.strokeStyle = gradient
      // Glow, then the string; both brighter the louder the whisker.
      ctx.globalAlpha = 0.12 + 0.3 * total
      ctx.lineWidth = 9
      ctx.stroke(path)
      ctx.globalAlpha = 0.45 + 0.55 * total
      ctx.lineWidth = 3
      ctx.stroke(path)
      // The note at the tip.
      ctx.globalAlpha = 0.5 + 0.5 * total
      ctx.fillStyle = colors.tip
      ctx.font = "600 15px ui-monospace, Menlo, Consolas, monospace"
      ctx.textAlign = a.x1 < W / 2 ? "right" : "left"
      ctx.textBaseline = "middle"
      const name = `${NOTE_NAMES[key % 12]}${Math.floor(key / 12) - 1}`
      ctx.fillText(name, a.x1 + (a.x1 < W / 2 ? -10 : 10), a.y1)
    }

    // Modes keep changing far below what a whisker shows (−90 dB) until the DSP
    // silences them at −140 dB: those buffers would redraw the same still picture for
    // seconds. Draw only if something shows, or the notes changed, or it just went still.
    let stillKeys = null
    NXS.onBuffer("whiskers", (buffer) => {
      data = Float32Array.from(buffer)
      let keys = ""
      let shows = false
      for (let w = 0; w < MAX; w++) {
        keys += data[w * STRIDE] + ","
        for (let k = 1; k < STRIDE; k++) if (loudness(data[w * STRIDE + k]) > 0) shows = true
      }
      if (!shows && keys === stillKeys) return
      stillKeys = shows ? null : keys
      NXS.frame(draw)
    })

    // Hits per band (held by the DSP for the UI to see) and the loudness match: text
    // and classes, changed only when they change.
    let last = []
    NXS.onBuffer("status", (status) => {
      const now = Array.from(status)
      NXS.frame(() => {
        for (let b = 0; b < 3; b++) {
          const on = now[1 + b] > 0 || now[4] > 0
          if (hits[b].classList.contains("on") !== on) hits[b].classList.toggle("on", on)
        }
        if (now[0] !== last[0]) match.textContent = `${now[0] >= 0 ? "+" : "−"}${Math.abs(now[0]).toFixed(1)} dB`
        last = now
      })
    })
  }

  return { mount }
})()
