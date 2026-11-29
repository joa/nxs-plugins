/*
 * nxs UI kit: params, host messages and the shared controls.
 *
 * A plugin page is mostly markup. Controls are declared with data attributes and
 * mounted by `NXS.mount()`:
 *
 *   <div data-nxs-knob="0"></div>                 a knob for param 0
 *   <div data-nxs-knob="0" data-nxs-size="small">  a small knob
 *   <div data-nxs-knob="2" data-nxs-invert>        turning right lowers the value
 *   <div data-nxs-knob="2" data-nxs-label="Tense">  a knob with its own label
 *   <button data-nxs-toggle="4"></button>          an on/off pill for a two-choice param
 *   <div data-nxs-choice="10"></div>               one button per choice (segmented)
 *   <canvas data-nxs-scope="scope"></canvas>      a scope for the DSP buffer "scope"
 *   <div data-nxs-envelope></div>                  the ADSR block (plugin.json "envelope")
 *
 * Plugin-specific behaviour hooks in through the same API the controls use:
 *
 *   NXS.param(1).onChange((p) => console.log(p.plain))
 *
 * The packer inlines this file after `window.NXS_PLUGIN` (name, theme, params).
 *
 * Performance: nothing runs while nothing changes. Knobs redraw on value changes only,
 * the scope redraws when a new buffer arrives (about 30 times a second) and only if it
 * differs from the last one.
 */
;(() => {
  "use strict"

  const plugin = window.NXS_PLUGIN ?? { name: "", params: [] }

  // ---------- Values: normalized (0..1, what the host stores) <-> plain (DSP units) ----------

  const CURVE_POWER = { linear: 1, squared: 2, cubed: 3, sqrt: 1 / 2, cbrt: 1 / 3 }
  const clamp01 = (x) => Math.min(1, Math.max(0, x))

  function toPlain(spec, n) {
    n = clamp01(n)
    let v
    if (spec.curve === "exponential") {
      v = Math.exp(Math.log(spec.min) + n * Math.log(spec.max / spec.min))
    } else {
      v = spec.min + Math.pow(n, CURVE_POWER[spec.curve] ?? 1) * (spec.max - spec.min)
    }
    return isStepped(spec) ? snap(spec, v) : v
  }

  function toNormalized(spec, v) {
    if (spec.max === spec.min) return 0
    if (spec.curve === "exponential") return clamp01(Math.log(v / spec.min) / Math.log(spec.max / spec.min))
    const linear = clamp01((v - spec.min) / (spec.max - spec.min))
    return Math.pow(linear, 1 / (CURVE_POWER[spec.curve] ?? 1))
  }

  const isStepped = (spec) => spec.stepped || (spec.choices?.length ?? 0) > 0

  function snap(spec, v) {
    const snapped = spec.min + Math.round((v - spec.min) / spec.step) * spec.step
    return Math.min(spec.max, Math.max(spec.min, snapped))
  }

  function format(spec, v) {
    if (spec.choices?.length) return spec.choices[Math.round((v - spec.min) / spec.step)] ?? ""
    switch (spec.unit) {
      case "db":
        return spec.min <= -60 && v <= spec.min ? "−∞ dB" : `${v.toFixed(1)} dB`
      case "percent":
        return `${Math.round(v * 100)}%`
      case "seconds":
        if (v < 0.01) return `${(v * 1000).toFixed(1)} ms`
        if (v < 1) return `${Math.round(v * 1000)} ms`
        if (v < 10) return `${v.toFixed(2)} s`
        return `${v.toFixed(1)} s`
      default: {
        const decimals = spec.step >= 1 ? 0 : Math.min(3, Math.ceil(-Math.log10(spec.step)))
        return `${v.toFixed(decimals)}${spec.label ? ` ${spec.label}` : ""}`
      }
    }
  }

  // ---------- Host bridge ----------

  // Opened outside a host (e.g. straight from disk): echo our own edits back so the
  // page still behaves.
  const send =
    window.IPlugSendMsg ??
    ((message) => {
      if (message.msg === "SPVFUI") queueMicrotask(() => window.SPVFD?.(message.paramIdx, message.value))
    })

  class Param {
    constructor(spec, normalized) {
      this.spec = spec
      this.id = spec.id
      this.normalized = normalized
      this.gesture = false
      this.listeners = []
    }

    get plain() {
      return toPlain(this.spec, this.normalized)
    }

    get defaultNormalized() {
      return toNormalized(this.spec, this.spec.default)
    }

    text() {
      return format(this.spec, this.plain)
    }

    onChange(listener) {
      this.listeners.push(listener)
      listener(this)
    }

    /** Sets the value from the UI. Stepped params are snapped first. */
    set(normalized) {
      let n = clamp01(normalized)
      if (isStepped(this.spec)) n = toNormalized(this.spec, toPlain(this.spec, n))
      if (n === this.normalized) return
      this.update(n)
      send({ msg: "SPVFUI", paramIdx: this.id, value: n })
    }

    /** Wrap continuous edits (drags) so the host records one undo step. */
    begin() {
      this.gesture = true
      send({ msg: "BPCFUI", paramIdx: this.id })
    }

    end() {
      this.gesture = false
      send({ msg: "EPCFUI", paramIdx: this.id })
    }

    reset() {
      this.set(this.defaultNormalized)
    }

    /** Called for changes from the host. Ignored mid-drag, where we are the source. */
    receive(normalized) {
      if (!this.gesture && normalized !== this.normalized) this.update(normalized)
    }

    update(normalized) {
      this.normalized = normalized
      for (const listener of this.listeners) listener(this)
    }
  }

  const initial = window.__spaceMeta?.initialParams ?? {}
  const params = new Map(
    plugin.params.map((spec) => {
      const n = initial[spec.id] ?? toNormalized(spec, spec.default)
      return [spec.id, new Param(spec, n)]
    }),
  )

  window.SPVFD = (id, normalized) => params.get(id)?.receive(normalized)

  const bufferListeners = new Map()
  window.__vstOnProcessorBuffers = (buffers) => {
    for (const [name, listeners] of bufferListeners) {
      const data = buffers[name]
      if (data) for (const listener of listeners) listener(data)
    }
  }

  function onBuffer(name, listener) {
    if (!bufferListeners.has(name)) bufferListeners.set(name, [])
    bufferListeners.get(name).push(listener)
  }

  // ---------- Knob ----------

  const SVG = "http://www.w3.org/2000/svg"
  const ARC = 75 // the arc covers 270° of 360°, i.e. 75% of the circle
  const DRAG_PIXELS = 320 // vertical CSS px for the full range (160 px on screen)

  function svg(tag, attributes) {
    const element = document.createElementNS(SVG, tag)
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value)
    return element
  }

  /**
   * A knob. With `invert`, turning right *lowers* the value: for params whose plain
   * unit runs against their meaning (Rd, where low is tense, on a "Tenseness" knob).
   */
  function knob(element, param, { label = param.spec.name, size, invert = false } = {}) {
    // Knob position (0 = fully left) for a normalized value, and back.
    const position = (n) => (invert ? 1 - n : n)
    element.classList.add("nxs-knob")
    if (size) element.classList.add(`is-${size}`)
    element.tabIndex = 0
    element.setAttribute("role", "slider")
    element.setAttribute("aria-label", param.spec.name)
    element.setAttribute("aria-valuemin", param.spec.min)
    element.setAttribute("aria-valuemax", param.spec.max)

    // A physical knob, back to front: the groove the value arc runs in, the arc with a
    // soft glow (an LED ring), the cap's shadow on the panel, the cap (lit from the top
    // left by a shared gradient, see `defs`), its bevelled rim, and an engraved pointer.
    // Both arcs are the same circle; `pathLength=100` lets the dash array be a percentage.
    // Rotating by 135° starts the arc at the lower left (7:30 on a clock).
    const ring = { cx: 50, cy: 50, r: 44, pathLength: 100, transform: "rotate(135 50 50)" }
    const icon = svg("svg", { viewBox: "0 0 100 100", "aria-hidden": "true" })
    const track = svg("circle", { ...ring, class: "track", "stroke-dasharray": `${ARC} 100` })
    const glow = svg("circle", { ...ring, class: "glow" })
    const value = svg("circle", { ...ring, class: "value" })
    const shadow = svg("circle", { cx: 50, cy: 53.5, r: 34, class: "shadow" })
    const body = svg("circle", { cx: 50, cy: 50, r: 33, class: "body" })
    const rim = svg("circle", { cx: 50, cy: 50, r: 32.5, class: "rim" })
    const pointer = svg("g", { class: "pointer" })
    pointer.append(
      svg("line", { x1: 50, y1: 23, x2: 50, y2: 35, class: "groove" }),
      svg("line", { x1: 51.2, y1: 23.6, x2: 51.2, y2: 35.6, class: "edge" }),
    )
    icon.append(track, glow, value, shadow, body, rim, pointer)

    const name = Object.assign(document.createElement("div"), { className: "name", textContent: label })
    const readout = Object.assign(document.createElement("div"), { className: "readout" })
    element.replaceChildren(icon, name, readout)

    param.onChange((p) => {
      const n = position(p.normalized)
      // A zero-length dash still draws a round cap: hide it at 0.
      value.setAttribute("stroke-dasharray", `${n * ARC} 100`)
      glow.setAttribute("stroke-dasharray", `${n * ARC} 100`)
      value.style.opacity = n > 0.001 ? "1" : "0"
      glow.style.opacity = n > 0.001 ? "" : "0"
      pointer.setAttribute("transform", `rotate(${-135 + n * 270} 50 50)`)
      readout.textContent = p.text()
      element.setAttribute("aria-valuenow", p.plain)
      element.setAttribute("aria-valuetext", p.text())
    })

    // Drag vertically; hold Shift for fine control.
    let drag = null
    element.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return
      element.setPointerCapture(event.pointerId)
      element.focus()
      drag = { y: event.clientY, start: position(param.normalized) }
      element.classList.add("is-active")
      param.begin()
    })
    element.addEventListener("pointermove", (event) => {
      if (!drag) return
      const scale = event.shiftKey ? 0.1 : 1
      param.set(position(drag.start + ((drag.y - event.clientY) / DRAG_PIXELS) * scale))
    })
    const release = () => {
      if (!drag) return
      drag = null
      element.classList.remove("is-active")
      param.end()
    }
    element.addEventListener("pointerup", release)
    element.addEventListener("pointercancel", release)

    // One wheel notch, key press or double-click is one complete edit (one undo step).
    element.addEventListener("dblclick", () => param.reset())
    element.addEventListener(
      "wheel",
      (event) => {
        event.preventDefault()
        const direction = (event.deltaY < 0 ? 1 : -1) * (invert ? -1 : 1)
        param.set(param.normalized + nudge(param, direction, event.shiftKey))
      },
      { passive: false },
    )
    element.addEventListener("keydown", (event) => {
      const keys = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1 }
      if (event.key in keys) param.set(param.normalized + nudge(param, keys[event.key] * (invert ? -1 : 1), event.shiftKey))
      else if (event.key === "Home") param.set(position(0))
      else if (event.key === "End") param.set(position(1))
      else return
      event.preventDefault()
    })
  }

  /** One step up or down: a whole step for stepped params, else 1% (0.1% with Shift). */
  function nudge(param, direction, fine) {
    const { spec } = param
    if (isStepped(spec)) {
      return toNormalized(spec, snap(spec, param.plain + direction * spec.step)) - param.normalized
    }
    return direction * (fine ? 0.001 : 0.01)
  }

  // ---------- Toggle ----------

  /** An on/off pill for a param with two choices (e.g. Off/On). One click, one edit. */
  function toggle(element, param, { label = param.spec.name } = {}) {
    element.classList.add("nxs-toggle")
    element.type = "button"
    element.textContent = label
    element.addEventListener("click", () => param.set(param.normalized >= 0.5 ? 0 : 1))
    param.onChange((p) => element.setAttribute("aria-pressed", String(p.normalized >= 0.5)))
  }

  // ---------- Choice ----------

  /**
   * A segmented control: one button per choice of a stepped param. One click, one
   * edit. Uses the param's own choice labels unless `labels` are given.
   */
  function choice(element, param, { labels = param.spec.choices } = {}) {
    element.classList.add("nxs-choice")
    element.setAttribute("role", "radiogroup")
    element.setAttribute("aria-label", param.spec.name)
    const buttons = labels.map((text, i) => {
      const button = Object.assign(document.createElement("button"), { type: "button", textContent: text })
      button.setAttribute("role", "radio")
      button.addEventListener("click", () => param.set(toNormalized(param.spec, param.spec.min + i * param.spec.step)))
      return button
    })
    element.replaceChildren(...buttons)
    param.onChange((p) => {
      const index = Math.round((p.plain - p.spec.min) / p.spec.step)
      buttons.forEach((b, i) => b.setAttribute("aria-checked", String(i === index)))
    })
  }

  // ---------- Custom state ----------

  /**
   * The device's custom state (one JSON value, saved with the project). `get()` is the
   * current value (undefined if none), `set(value)` saves it, `onChange(listener)`
   * hears changes from elsewhere (undo, a collaborator) and is called once at once.
   */
  const state = (() => {
    let value = window.__vstCustomState ?? window.__spaceMeta?.customState
    const listeners = []
    window.__vstOnCustomState = (next) => {
      value = next
      for (const listener of listeners) listener(value)
    }
    return {
      get: () => value,
      set(next) {
        value = next
        window.IPlugSendMsg?.({ msg: "vstSetCustomState", state: JSON.stringify(next) })
      },
      onChange(listener) {
        listeners.push(listener)
        listener(value)
      },
    }
  })()

  // ---------- Envelope ----------

  // Offsets inside the envelope block; see crates/nxs/src/envelope.rs.
  const ENV = { attack: 0, decay: 1, sustain: 2, release: 3, sync: 4, attackSync: 5, decaySync: 6, releaseSync: 7 }

  /**
   * The ADSR block every voice plugin shares: a picture of the curve, four knobs and
   * a Sync pill. With Sync on, the A, D and R knobs switch to note lengths.
   */
  function envelope(element, base) {
    const p = (offset) => params.get(base + offset)
    element.classList.add("nxs-envelope")

    const head = Object.assign(document.createElement("div"), { className: "nxs-envelope-head" })
    const title = Object.assign(document.createElement("span"), { className: "nxs-label", textContent: "Envelope" })
    const sync = document.createElement("button")
    toggle(sync, p(ENV.sync))
    head.append(title, sync)

    const curve = svg("svg", { class: "nxs-envelope-curve", "aria-hidden": "true" })
    const fill = svg("path", { class: "fill" })
    const line = svg("path", { class: "line" })
    const dots = [0, 1, 2].map(() => svg("circle", { r: 4.5, class: "dot" }))
    curve.append(fill, line, ...dots)

    // Each time knob exists twice, free (seconds) and synced (note lengths). CSS shows
    // the one that matches Sync, so both settings survive switching.
    const knobs = Object.assign(document.createElement("div"), { className: "nxs-envelope-knobs" })
    const add = (offset, label, mode) => {
      const holder = document.createElement("div")
      if (mode) holder.dataset.mode = mode
      knob(holder, p(offset), { label, size: "small" })
      knobs.append(holder)
    }
    add(ENV.attack, "Attack", "free")
    add(ENV.attackSync, "Attack", "sync")
    add(ENV.decay, "Decay", "free")
    add(ENV.decaySync, "Decay", "sync")
    add(ENV.sustain, "Sustain")
    add(ENV.release, "Release", "free")
    add(ENV.releaseSync, "Release", "sync")

    element.replaceChildren(head, curve, knobs)

    let width = 0
    let height = 0
    function draw() {
      if (!width) return
      const synced = p(ENV.sync).normalized >= 0.5
      element.classList.toggle("is-synced", synced)

      // Segment widths follow the knob positions, not the absolute times: that keeps a
      // 5 ms attack visible next to a 2 s release, and works the same for note lengths.
      const knobPosition = (free, inSync) => p(synced ? inSync : free).normalized
      const segment = (position) => 0.03 + 0.27 * position
      const a = segment(knobPosition(ENV.attack, ENV.attackSync))
      const d = segment(knobPosition(ENV.decay, ENV.decaySync))
      const r = segment(knobPosition(ENV.release, ENV.releaseSync))
      const s = 0.18
      const sustain = p(ENV.sustain).plain

      const pad = 8
      const scale = (width - 2 * pad) / (3 * segment(1) + s)
      const y = (level) => height - pad - level * (height - 2 * pad)
      const x0 = pad
      const xa = x0 + a * scale
      const xd = xa + d * scale
      const xs = xd + s * scale
      const xr = xs + r * scale

      // Decay and release fall exponentially to -60 dB over their time, like the DSP.
      const points = [[x0, y(0)], [xa, y(1)]]
      const STEPS = 16
      for (let i = 1; i <= STEPS; i++) {
        const t = i / STEPS
        points.push([xa + t * (xd - xa), y(sustain + (1 - sustain) * Math.pow(0.001, t))])
      }
      points.push([xs, y(sustain)])
      for (let i = 1; i <= STEPS; i++) {
        const t = i / STEPS
        points.push([xs + t * (xr - xs), y(sustain * Math.pow(0.001, t))])
      }
      const path = points.map(([px, py], i) => `${i ? "L" : "M"}${px.toFixed(1)} ${py.toFixed(1)}`).join("")
      line.setAttribute("d", path)
      fill.setAttribute("d", `${path}L${xr.toFixed(1)} ${y(0)}Z`)
      const joints = [[xa, y(1)], [xd, y(sustain)], [xs, y(sustain)]]
      joints.forEach(([cx, cy], i) => {
        dots[i].setAttribute("cx", cx.toFixed(1))
        dots[i].setAttribute("cy", cy.toFixed(1))
      })
    }

    new ResizeObserver(() => {
      width = curve.clientWidth
      height = curve.clientHeight
      curve.setAttribute("viewBox", `0 0 ${width} ${height}`)
      draw()
    }).observe(curve)
    for (let offset = 0; offset < 8; offset++) p(offset).onChange(draw)
  }

  // ---------- Scope ----------

  function scope(canvas, bufferName) {
    canvas.classList.add("nxs-scope")
    const context = canvas.getContext("2d")
    let last = null
    let color = getComputedStyle(canvas).getPropertyValue("--nxs-accent").trim()

    // One canvas pixel per CSS px. Studio shows the UI at half size, so on a 2x display
    // that is exactly one device pixel; more would only cost memory and fill rate.
    function resize() {
      canvas.width = canvas.clientWidth
      canvas.height = canvas.clientHeight
      draw()
    }

    function draw() {
      const { width, height } = canvas
      context.clearRect(0, 0, width, height)
      context.strokeStyle = "rgb(255 255 255 / 0.06)"
      context.lineWidth = 2
      context.beginPath()
      context.moveTo(0, height / 2)
      context.lineTo(width, height / 2)
      context.stroke()
      if (!last) return

      const pad = 24
      const amplitude = height / 2 - pad
      context.beginPath()
      for (let i = 0; i < last.length; i++) {
        const x = (i / (last.length - 1)) * width
        const y = height / 2 - Math.max(-1, Math.min(1, last[i])) * amplitude
        if (i === 0) context.moveTo(x, y)
        else context.lineTo(x, y)
      }
      context.lineJoin = "round"
      context.strokeStyle = color
      // A wide faint stroke under a thin bright one reads as a glow, without blur.
      context.globalAlpha = 0.18
      context.lineWidth = 12
      context.stroke()
      context.globalAlpha = 1
      context.lineWidth = 3.5
      context.stroke()
    }

    onBuffer(bufferName, (data) => {
      if (document.hidden || sameSamples(data, last)) return
      last = data
      draw()
    })

    new ResizeObserver(resize).observe(canvas)

    return {
      /** Sets the trace colour (any CSS colour). */
      setColor(value) {
        color = value
        draw()
      },
    }
  }

  function sameSamples(a, b) {
    if (!a || !b || a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
    return true
  }

  // ---------- Mounting ----------

  const scopes = new Map()

  /**
   * Gradients every knob shares, defined once: SVG paint servers are looked up by id
   * across the whole document. Their colours are CSS custom properties, so a theme
   * restyles them like everything else.
   */
  function defs() {
    if (document.getElementById("nxs-defs")) return
    const holder = svg("svg", { id: "nxs-defs", width: 0, height: 0, "aria-hidden": "true" })
    holder.style.position = "absolute"
    const cap = svg("radialGradient", { id: "nxs-knob-cap", cx: "38%", cy: "30%", r: "78%" })
    cap.append(svg("stop", { offset: "0", class: "cap-light" }), svg("stop", { offset: "1", class: "cap-dark" }))
    const rim = svg("linearGradient", { id: "nxs-knob-rim", x1: 0, y1: 0, x2: 0, y2: 1 })
    rim.append(svg("stop", { offset: "0", class: "rim-light" }), svg("stop", { offset: "0.55", class: "rim-mid" }), svg("stop", { offset: "1", class: "rim-dark" }))
    const all = svg("defs", {})
    all.append(cap, rim)
    holder.append(all)
    document.body.prepend(holder)
  }

  function mount(root = document) {
    document.body.classList.add(`nxs-theme-${plugin.theme}`)
    defs()
    for (const element of root.querySelectorAll("[data-nxs-text]")) {
      element.textContent = plugin[element.dataset.nxsText] ?? ""
    }
    for (const element of root.querySelectorAll("[data-nxs-knob]")) {
      const param = params.get(Number(element.dataset.nxsKnob))
      const options = {
        size: element.dataset.nxsSize,
        invert: "nxsInvert" in element.dataset,
        label: element.dataset.nxsLabel,
      }
      if (param) knob(element, param, Object.fromEntries(Object.entries(options).filter(([, v]) => v !== undefined)))
      else console.warn(`nxs: no param ${element.dataset.nxsKnob}`)
    }
    for (const element of root.querySelectorAll("[data-nxs-choice]")) {
      const param = params.get(Number(element.dataset.nxsChoice))
      if (param) choice(element, param)
      else console.warn(`nxs: no param ${element.dataset.nxsChoice}`)
    }
    for (const element of root.querySelectorAll("[data-nxs-toggle]")) {
      const param = params.get(Number(element.dataset.nxsToggle))
      if (param) toggle(element, param)
    }
    for (const element of root.querySelectorAll("[data-nxs-envelope]")) {
      if (plugin.envelope) envelope(element, plugin.envelope.base)
      else console.warn("nxs: data-nxs-envelope needs an envelope entry in plugin.json")
    }
    for (const canvas of root.querySelectorAll("canvas[data-nxs-scope]")) {
      scopes.set(canvas.dataset.nxsScope, scope(canvas, canvas.dataset.nxsScope))
    }
  }

  // Studio sizes the frame for us; 800x600 is the default, so no resize message.

  window.NXS = {
    plugin,
    param: (id) => params.get(id),
    scope: (name) => scopes.get(name),
    onBuffer,
    state,
    mount,
    toPlain,
    toNormalized,
    format,
  }
})()
