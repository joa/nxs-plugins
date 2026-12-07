/*
 * nxs UI kit: params, host messages and the shared controls.
 *
 * A plugin page is mostly markup. Controls are declared with data attributes and
 * mounted by `NXS.mount()`:
 *
 *   <div data-nxs-knob="0"></div>                 a knob for param 0
 *   <div data-nxs-knob="0" data-nxs-size="small">  a small knob ("mini": the size envelopes
 *                                                  and LFOs use, for knobs beside them)
 *   <div data-nxs-knob="2" data-nxs-invert>        turning right lowers the value
 *   <div data-nxs-knob="2" data-nxs-label="Tense">  a knob with its own label
 *   <button data-nxs-toggle="4"></button>          an on/off pill for a two-choice param
 *                                                  (data-nxs-label: its own text)
 *   <div data-nxs-choice="10"></div>               one button per choice (segmented)
 *   <div data-nxs-choice="1" data-nxs-labels="A|B">  ...with short button labels
 *   <div data-nxs-menu="1"></div>                  a compact picker for many choices: the
 *                                                  current one with arrows, a grid on click
 *   ...data-nxs-notes="10:no data|24:no data"      dims those choices and says why
 *   <canvas data-nxs-scope="scope"></canvas>      a scope for the DSP buffer "scope"
 *   ...data-nxs-scale="auto"                       scaled to the trace's own peak
 *   <div data-nxs-envelope></div>                  the (first) ADSR block of plugin.json
 *   <div data-nxs-envelope="29"></div>             the ADSR block whose base id is 29
 *   <div data-nxs-lfo="39"></div>                  the LFO block whose base id is 39
 *   ...data-nxs-layout="row"                       (envelope or LFO) screen beside the knobs
 *   <div data-nxs-tabs="Amp|Filter">               panes on tabs: one [data-nxs-pane] child
 *                                                  per label, stacked so nothing jumps;
 *                                                  data-nxs-live="<buffer>" lights a tab
 *   <div data-nxs-sequence="vol" data-nxs-range="0:15" data-nxs-playhead="buf:0">
 *                                                  a tracker macro kept in custom state
 *
 * Live state from the DSP, drawn by the controls themselves:
 *   - buffer "env-<base>": where each voice is on an envelope (nxs::EnvelopeView)
 *   - buffer "lfo-<base>": each voice's LFO phase (nxs::LfoView)
 *   - buffer "modulation": [id, plain, id, plain, ...] the value a modulated param has
 *     right now (an id below 0 is an empty slot); its knob shows it on the ring
 *
 * A value typed as text (Marjaryasana's delay: "54 ms", "2400 smp") is a field, made
 * from script because the plugin parses the text:
 *   NXS.field(element, { text: () => "54 ms", commit: (typed) => ok, step: (dir, big) => {} })
 *
 * Plugin-specific behaviour hooks in through the same API the controls use:
 *
 *   NXS.param(1).onChange((p) => console.log(p.plain))
 *
 * The packer inlines this file after `window.NXS_PLUGIN` (name, theme, params).
 *
 * Performance: many plugin UIs can be open at once in the studio's tab, so a UI does
 * no work while nothing changes and little when something does.
 *   - Values are stored the moment they arrive (params, buffers, custom state), but
 *     drawing waits for the next frame: `NXS.frame(draw)` queues `draw` once however
 *     often it is asked for, so a burst of automation or a preset is one redraw.
 *     Plugin scripts draw the same way.
 *   - A buffer equal to the last one of its name never reaches a listener (the DSP
 *     keeps sending them in silence).
 *   - Controls write only what changed, keep their elements instead of rebuilding
 *     them, and read layout only when a gesture starts or a size changes.
 *   - Live markers on a hidden tab pane (or the LFO's More page) don't redraw.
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
        if (v < 0.00995) return `${(v * 1000).toFixed(1)} ms`
        // The thresholds sit where rounding would carry ("10.0 ms", "1000 ms", "10.00 s").
        if (v < 0.9995) return `${Math.round(v * 1000)} ms`
        if (v < 9.995) return `${v.toFixed(2)} s`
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
      this.modulationListeners = []
      this.modulated = null
    }

    /** The value the DSP plays right now (plain), or null when nothing modulates it. */
    modulate(plain) {
      if (plain === this.modulated) return
      this.modulated = plain
      for (const listener of this.modulationListeners) listener(plain)
    }

    onModulation(listener) {
      this.modulationListeners.push(listener)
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

  // ---------- Frames ----------

  // Every host message is its own task: under fast automation SPVFD arrives hundreds
  // of times a second, and buffers about 30 times. Values are stored as they arrive (so
  // logic that reacts to them never waits), but drawing waits for the next frame:
  // `frame(draw)` queues `draw` once, however often it is asked for, and the browser
  // runs the queue before it paints. Nothing is queued while nothing changes.
  const queued = new Set()
  let scheduled = false
  function frame(draw) {
    queued.add(draw)
    if (scheduled) return
    scheduled = true
    requestAnimationFrame(flush)
  }
  function flush() {
    scheduled = false
    // A draw may ask for another (a preset sets params whose views then redraw): those
    // run in this same frame, a few rounds at most.
    for (let round = 0; queued.size && round < 4; round++) {
      const draws = [...queued]
      queued.clear()
      for (const draw of draws) draw()
    }
  }

  // The DSP keeps sending its buffers while nothing changes (in silence, all zeros).
  // A buffer equal to the last one of its name is dropped here, so no listener sees it.
  const bufferListeners = new Map()
  const lastBuffers = new Map()
  window.__vstOnProcessorBuffers = (buffers) => {
    for (const [name, listeners] of bufferListeners) {
      const data = buffers[name]
      if (!data) continue
      const last = lastBuffers.get(name)
      if (sameSamples(data, last)) continue
      if (last && last.length === data.length) last.set(data)
      else lastBuffers.set(name, Float64Array.from(data))
      for (const listener of listeners) listener(data)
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
  // A free knob (seconds, Hz) and the synced knob after it (note lengths) share one
  // slot, as wide as the wider of the two. Sync only swaps which is visible, so the
  // knobs beside them never move.
  function pairSyncKnobs(row) {
    for (const free of row.querySelectorAll(':scope > [data-mode="free"]')) {
      const synced = free.nextElementSibling
      const slot = Object.assign(document.createElement("div"), { className: "nxs-sync-slot" })
      free.before(slot)
      slot.append(free, synced)
    }
  }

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
    // Modulation: a thin arc from the set value to where the DSP is right now, and a
    // dot at its end, both on the ring. Hidden while nothing modulates the param.
    const modArc = svg("circle", { ...ring, class: "mod" })
    const modDot = svg("circle", { r: 5.5, class: "mod-dot" })
    modArc.style.display = modDot.style.display = "none"
    icon.append(track, glow, value, modArc, shadow, body, rim, pointer, modDot)

    const name = Object.assign(document.createElement("div"), { className: "name", textContent: label })
    const readout = Object.assign(document.createElement("div"), { className: "readout" })
    // Reserve room for the longest text this param can show, so a new value (a preset,
    // a drag) never changes the knob's width and shifts its neighbours.
    readout.style.minWidth = `${widestText(param.spec)}ch`
    element.replaceChildren(icon, name, readout)

    // What is on screen, so a redraw touches only what changed.
    let shown = null
    let shownText = null
    let shownModulation = null
    // On a tab that isn't shown, a knob moves nothing on screen: automation of a hidden
    // knob writes nothing until its pane is shown again.
    const hidden = hiddenPane(element)
    function draw() {
      if (hidden()) return
      const n = position(param.normalized)
      if (n !== shown) {
        shown = n
        // A zero-length dash still draws a round cap: hide it at 0.
        value.setAttribute("stroke-dasharray", `${n * ARC} 100`)
        glow.setAttribute("stroke-dasharray", `${n * ARC} 100`)
        value.style.opacity = n > 0.001 ? "1" : "0"
        glow.style.opacity = n > 0.001 ? "" : "0"
        pointer.setAttribute("transform", `rotate(${-135 + n * 270} 50 50)`)
        element.setAttribute("aria-valuenow", param.plain)
      }
      const text = param.text()
      if (text !== shownText) {
        shownText = text
        readout.textContent = text
        element.setAttribute("aria-valuetext", text)
      }
      drawModulation()
    }
    draw()
    param.onChange(() => frame(draw))
    onShown(element, draw)

    function drawModulation() {
      if (hidden()) return
      const plain = param.modulated
      const show = plain !== null && Number.isFinite(plain)
      const key = show ? `${plain} ${param.normalized}` : null
      if (key === shownModulation) return
      shownModulation = key
      modArc.style.display = modDot.style.display = show ? "" : "none"
      if (!show) return
      const from = position(param.normalized)
      const to = position(toNormalized(param.spec, Math.min(param.spec.max, Math.max(param.spec.min, plain))))
      const [low, high] = from < to ? [from, to] : [to, from]
      modArc.setAttribute("stroke-dasharray", `${((high - low) * ARC).toFixed(2)} 100`)
      modArc.setAttribute("stroke-dashoffset", `${(-low * ARC).toFixed(2)}`)
      const angle = ((135 + to * 270) * Math.PI) / 180
      modDot.setAttribute("cx", (50 + 44 * Math.cos(angle)).toFixed(2))
      modDot.setAttribute("cy", (50 + 44 * Math.sin(angle)).toFixed(2))
    }
    param.onModulation(() => frame(drawModulation))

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

  /**
   * The most characters a param's readout can need: every step of a stepped param, or
   * 201 positions across the range. Readouts use the monospaced font, so characters
   * measure the width without a layout pass.
   */
  function widestText(spec) {
    const steps = isStepped(spec) ? Math.round((spec.max - spec.min) / spec.step) : 200
    let widest = 0
    for (let i = 0; i <= Math.min(steps, 1000); i++) {
      const plain = isStepped(spec) ? spec.min + i * spec.step : toPlain(spec, i / steps)
      widest = Math.max(widest, [...format(spec, snap(spec, plain))].length)
    }
    return widest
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
    let shown = null
    const draw = () => {
      const on = String(param.normalized >= 0.5)
      if (on !== shown) element.setAttribute("aria-pressed", (shown = on))
    }
    draw()
    param.onChange(() => frame(draw))
  }

  // ---------- Choice ----------

  /**
   * A segmented control: one button per choice of a stepped param. One click, one
   * edit. Uses the param's own choice labels unless `labels` are given; then each
   * button keeps the full choice name as its tooltip and accessible name.
   */
  function choice(element, param, { labels = param.spec.choices } = {}) {
    element.classList.add("nxs-choice")
    element.setAttribute("role", "radiogroup")
    element.setAttribute("aria-label", param.spec.name)
    const buttons = labels.map((text, i) => {
      const button = Object.assign(document.createElement("button"), { type: "button", textContent: text })
      button.setAttribute("role", "radio")
      const full = param.spec.choices?.[i]
      if (full && full !== text) {
        button.title = full
        button.setAttribute("aria-label", full)
      }
      button.addEventListener("click", () => param.set(toNormalized(param.spec, param.spec.min + i * param.spec.step)))
      return button
    })
    element.replaceChildren(...buttons)
    let shown = null
    const draw = () => {
      const index = Math.round((param.plain - param.spec.min) / param.spec.step)
      if (index === shown) return
      shown = index
      buttons.forEach((b, i) => b.setAttribute("aria-checked", String(i === index)))
    }
    draw()
    param.onChange(() => frame(draw))
  }

  // ---------- Step buttons ----------

  /**
   * The icon of a round step button: a chevron (previous, next) or a minus or plus,
   * drawn on a 12-unit grid so it sits exactly in the middle. A text glyph would sit
   * where its font puts it, which is never quite the centre.
   */
  function stepIcon(kind) {
    const paths = {
      previous: "M7.75 2.5 L4.25 6 L7.75 9.5",
      next: "M4.25 2.5 L7.75 6 L4.25 9.5",
      minus: "M2.5 6 H9.5",
      plus: "M2.5 6 H9.5 M6 2.5 V9.5",
    }
    const icon = svg("svg", { viewBox: "0 0 12 12", class: "nxs-step-icon", "aria-hidden": "true" })
    icon.append(svg("path", { d: paths[kind] }))
    return icon
  }

  // ---------- Menu ----------

  /**
   * A picker for a stepped param with many choices (a genre, a preset list): one
   * compact button showing the current choice, arrows either side to step, and a grid
   * of every choice that opens over the page on click. One pick, one edit.
   *
   * Nothing jumps: the button stacks every label in one grid cell and only shows the
   * current one, so it is always as wide as the widest. The grid is an overlay.
   * `notes` ({ index: text }) dims a choice and adds its reason as a tooltip; dimmed
   * choices can still be picked.
   */
  function menu(element, param, { notes = {} } = {}) {
    const choices = param.spec.choices ?? []
    const at = (i) => toNormalized(param.spec, param.spec.min + i * param.spec.step)
    const current = () => Math.round((param.plain - param.spec.min) / param.spec.step)
    const pick = (i) => param.set(at(Math.min(choices.length - 1, Math.max(0, i))))

    element.classList.add("nxs-menu")
    const step = (icon, delta, name) => {
      const b = Object.assign(document.createElement("button"), { type: "button", className: "nxs-menu-step" })
      b.append(stepIcon(icon))
      b.setAttribute("aria-label", name)
      b.addEventListener("click", () => pick(current() + delta))
      return b
    }
    const face = Object.assign(document.createElement("button"), { type: "button", className: "nxs-menu-face" })
    face.setAttribute("aria-haspopup", "listbox")
    face.setAttribute("aria-expanded", "false")
    face.setAttribute("aria-label", param.spec.name)
    const labels = choices.map((text, i) => {
      const span = Object.assign(document.createElement("span"), { textContent: text })
      if (notes[i]) span.classList.add("is-dim")
      return span
    })
    face.replaceChildren(...labels)

    const grid = Object.assign(document.createElement("div"), { className: "nxs-menu-grid", hidden: true })
    grid.setAttribute("role", "listbox")
    grid.setAttribute("aria-label", param.spec.name)
    const items = choices.map((text, i) => {
      const item = Object.assign(document.createElement("button"), { type: "button", textContent: text })
      item.setAttribute("role", "option")
      if (notes[i]) {
        item.classList.add("is-dim")
        item.title = `${text}: ${notes[i]}`
      }
      item.addEventListener("click", () => {
        pick(i)
        close()
      })
      return item
    })
    grid.replaceChildren(...items)

    const outside = (event) => {
      if (!element.contains(event.target)) close()
    }
    function close() {
      grid.hidden = true
      face.setAttribute("aria-expanded", "false")
      document.removeEventListener("pointerdown", outside, true)
    }
    face.addEventListener("click", () => {
      if (!grid.hidden) return close()
      grid.hidden = false
      // Centred under the face, then nudged back inside the page if it would spill;
      // above the face when there is no room below (a menu near the page's foot).
      grid.style.marginLeft = "0px"
      grid.classList.remove("is-above")
      const margin = 8
      const page = document.documentElement
      if (grid.getBoundingClientRect().bottom > page.clientHeight - margin) grid.classList.add("is-above")
      const box = grid.getBoundingClientRect()
      const shift = Math.min(0, page.clientWidth - margin - box.right) + Math.max(0, margin - box.left)
      grid.style.marginLeft = `${shift}px`
      face.setAttribute("aria-expanded", "true")
      document.addEventListener("pointerdown", outside, true)
      // preventScroll: focusing must never scroll the page under the overlay.
      items[current()]?.focus({ preventScroll: true })
    })
    element.addEventListener("keydown", (event) => {
      if (event.key === "Escape") close()
      else if (event.target === face && (event.key === "ArrowLeft" || event.key === "ArrowUp")) pick(current() - 1)
      else if (event.target === face && (event.key === "ArrowRight" || event.key === "ArrowDown")) pick(current() + 1)
      else return
      event.preventDefault()
    })
    element.replaceChildren(
      step("previous", -1, `Previous ${param.spec.name}`),
      face,
      step("next", 1, `Next ${param.spec.name}`),
      grid,
    )
    let shown = null
    const hidden = hiddenPane(element)
    const draw = () => {
      const index = current()
      if (index === shown || hidden()) return
      // Only the choice that was current and the new one change.
      for (const i of [shown, index]) {
        if (i === null || !items[i]) continue
        labels[i]?.classList.toggle("is-current", i === index)
        items[i].setAttribute("aria-selected", String(i === index))
      }
      shown = index
      face.title = notes[index] ? `${choices[index]}: ${notes[index]}` : choices[index] ?? ""
    }
    items.forEach((b) => b.setAttribute("aria-selected", "false"))
    draw()
    param.onChange(() => frame(draw))
    onShown(element, draw)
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
  const ENV = { attack: 0, decay: 1, sustain: 2, release: 3, sync: 4, attackSync: 5, decaySync: 6, releaseSync: 7, loop: 8 }
  const STAGES = ["A", "D", "S", "R"]

  // Live state arrives in buffers the controls subscribe to; each draws only when its
  // buffer changed, so in silence (all zeros) nothing redraws.
  const sameArray = (a, b) => a && b && a.length === b.length && a.every((x, i) => x === b[i])

  // Something on a tab pane that isn't shown moves nothing on screen, so its live
  // markers don't redraw; the pane says when it is shown again ("nxs-shown").
  // Both look the pane up when asked, not when made: blocks such as the envelope build
  // their knobs before they are in the page.
  const hiddenPane = (element) => () => {
    const pane = element.closest("[data-nxs-pane]")
    return pane !== null && !pane.classList.contains("is-shown")
  }
  const onShown = (element, draw) =>
    document.addEventListener("nxs-shown", (event) => {
      if (event.target.contains(element)) frame(draw)
    })

  // Every curve screen gets its own gradient (ids must be unique in the page).
  let gradients = 0
  function fadeGradient(owner) {
    const id = `nxs-fade-${++gradients}`
    const defs = svg("defs", {})
    const gradient = svg("linearGradient", { id, x1: 0, y1: 0, x2: 0, y2: 1 })
    gradient.append(
      svg("stop", { offset: 0, "stop-color": "currentColor", "stop-opacity": 0.32 }),
      svg("stop", { offset: 1, "stop-color": "currentColor", "stop-opacity": 0 }),
    )
    defs.append(gradient)
    owner.append(defs)
    return `url(#${id})`
  }

  /**
   * The ADSR block every voice plugin shares: a picture of the curve, four knobs, a
   * Sync pill (and a Loop pill if the block has Loop). The curve shows the stages; while
   * notes sound, the stage a voice is in lights up and a ringed marker rides the curve
   * where that voice is (from the DSP's "env-<base>" buffer).
   */
  function envelope(element, block) {
    const { base, title, loop } = block
    const p = (offset) => params.get(base + offset)
    element.classList.add("nxs-envelope")
    if (element.dataset.nxsLayout === "row") element.classList.add("is-row")

    const head = Object.assign(document.createElement("div"), { className: "nxs-envelope-head" })
    const label = Object.assign(document.createElement("span"), { className: "nxs-label", textContent: title })
    const pills = Object.assign(document.createElement("div"), { className: "nxs-pills" })
    if (loop) {
      const loopPill = document.createElement("button")
      toggle(loopPill, p(ENV.loop), { label: "Loop" })
      pills.append(loopPill)
    }
    const sync = document.createElement("button")
    // "Sync", whatever the block's param prefix ("Filter Sync" is the host's name).
    toggle(sync, p(ENV.sync), { label: "Sync" })
    pills.append(sync)
    head.append(label, pills)

    const curve = svg("svg", { class: "nxs-envelope-curve", "aria-hidden": "true" })
    const fill = svg("path", { class: "fill", fill: fadeGradient(curve) })
    const loopArc = svg("path", { class: "loop" })
    const segments = STAGES.map((_, i) => svg("path", { class: i === 2 ? "seg sustain" : "seg" }))
    const labels = STAGES.map((text) => {
      const t = svg("text", { class: "stage-label", "text-anchor": "middle" })
      t.textContent = text
      return t
    })
    const markers = svg("g", { class: "markers" })
    curve.append(fill, loopArc, ...segments, ...labels, markers)

    // Each time knob exists twice, free (seconds) and synced (note lengths). CSS shows
    // the one that matches Sync, so both settings survive switching.
    const knobs = Object.assign(document.createElement("div"), { className: "nxs-envelope-knobs" })
    const add = (offset, name, mode) => {
      const holder = document.createElement("div")
      if (mode) holder.dataset.mode = mode
      knob(holder, p(offset), { label: name, size: "mini" })
      knobs.append(holder)
    }
    add(ENV.attack, "Attack", "free")
    add(ENV.attackSync, "Attack", "sync")
    add(ENV.decay, "Decay", "free")
    add(ENV.decaySync, "Decay", "sync")
    add(ENV.sustain, "Sustain")
    add(ENV.release, "Release", "free")
    add(ENV.releaseSync, "Release", "sync")
    pairSyncKnobs(knobs)

    // The curve shows data and takes no input, so it sits behind display glass.
    const screen = Object.assign(document.createElement("div"), { className: "nxs-display nxs-envelope-screen" })
    screen.append(curve)
    element.replaceChildren(head, screen, knobs)

    let width = 0
    let height = 0
    let geometry = null
    let voices = []

    // Where the curve is: x at each stage boundary, and y for a level.
    function layout() {
      const synced = p(ENV.sync).normalized >= 0.5
      // Segment widths follow the knob positions, not the absolute times: that keeps a
      // 5 ms attack visible next to a 2 s release, and works the same for note lengths.
      const knobPosition = (free, inSync) => p(synced ? inSync : free).normalized
      const segment = (position) => 0.03 + 0.27 * position
      const a = segment(knobPosition(ENV.attack, ENV.attackSync))
      const d = segment(knobPosition(ENV.decay, ENV.decaySync))
      const r = segment(knobPosition(ENV.release, ENV.releaseSync))
      const s = 0.18
      // Stage letters need room under the curve; tiny screens show the stages by
      // lighting them only.
      const lettered = height >= 30
      const top = 4
      const bottom = lettered ? 11 : 5
      const pad = 6
      const scale = (width - 2 * pad) / (3 * segment(1) + s)
      const y = (level) => height - bottom - level * (height - top - bottom)
      const xs = [pad]
      for (const w of [a, d, s, r]) xs.push(xs[xs.length - 1] + w * scale)
      return { synced, xs, y, lettered, sustain: p(ENV.sustain).plain, looping: loop && p(ENV.loop).normalized >= 0.5 }
    }

    // Decay and release fall exponentially to -60 dB over their time, like the DSP.
    function stagePoints(g, stage) {
      const { xs, y, sustain } = g
      const STEPS = 16
      const points = []
      const along = (x0, x1, level) => {
        for (let i = 0; i <= STEPS; i++) {
          const t = i / STEPS
          points.push([x0 + t * (x1 - x0), y(level(t))])
        }
      }
      if (stage === 0) along(xs[0], xs[1], (t) => t)
      if (stage === 1) along(xs[1], xs[2], (t) => sustain + (1 - sustain) * Math.pow(0.001, t))
      if (stage === 2) along(xs[2], xs[3], () => sustain)
      if (stage === 3) along(xs[3], xs[4], (t) => sustain * Math.pow(0.001, t))
      return points
    }

    const toPath = (points) => points.map(([px, py], i) => `${i ? "L" : "M"}${px.toFixed(1)} ${py.toFixed(1)}`).join("")

    function draw() {
      // Hidden on a tab, the curve waits: the pane redraws it when it is shown.
      if (!width || hidden()) return
      const g = (geometry = layout())
      element.classList.toggle("is-synced", g.synced)
      element.classList.toggle("is-looping", g.looping)
      const all = []
      STAGES.forEach((_, i) => {
        const points = stagePoints(g, i)
        segments[i].setAttribute("d", toPath(points))
        all.push(...points)
        labels[i].setAttribute("x", ((g.xs[i] + g.xs[i + 1]) / 2).toFixed(1))
        labels[i].setAttribute("y", (height - 3).toFixed(1))
        labels[i].style.display = g.lettered ? "" : "none"
      })
      fill.setAttribute("d", `${toPath(all)}L${g.xs[4].toFixed(1)} ${g.y(0).toFixed(1)}L${g.xs[0].toFixed(1)} ${g.y(0).toFixed(1)}Z`)
      // Looping: the end of the decay leads back to the start of the attack.
      if (g.looping) {
        const [x0, x1] = [g.xs[0], g.xs[2]]
        loopArc.setAttribute("d", `M${x1.toFixed(1)} ${g.y(g.sustain).toFixed(1)}Q${((x0 + x1) / 2).toFixed(1)} ${(height - 1).toFixed(1)} ${(x0 + 2).toFixed(1)} ${g.y(0.05).toFixed(1)}`)
      } else {
        loopArc.removeAttribute("d")
      }
      drawVoices()
    }

    const hidden = hiddenPane(element)
    onShown(element, draw)

    // One marker per sounding voice, at its stage, progress and level.
    function drawVoices() {
      if (!geometry || hidden()) return
      const { xs, y } = geometry
      const live = new Set()
      let shown = 0
      for (let i = 0; i + 2 < voices.length; i += 3) {
        const [stage, progress, level] = [voices[i], voices[i + 1], voices[i + 2]]
        if (stage < 1 || stage > 4) continue
        live.add(stage - 1)
        const k = stage - 1
        // Sustain has no length: its voices sit in the middle of the flat part.
        const t = stage === 3 ? 0.5 : Math.min(1, Math.max(0, progress))
        const x = xs[k] + t * (xs[k + 1] - xs[k])
        let marker = markers.children[shown]
        if (!marker) {
          marker = svg("g", { class: "marker" })
          marker.append(svg("circle", { r: 4, class: "ring" }), svg("circle", { r: 1.6, class: "core" }))
          markers.append(marker)
        }
        marker.setAttribute("transform", `translate(${x.toFixed(1)} ${y(Math.min(1, Math.max(0, level))).toFixed(1)})`)
        marker.style.display = ""
        shown++
      }
      for (let i = shown; i < markers.children.length; i++) markers.children[i].style.display = "none"
      segments.forEach((seg, i) => seg.classList.toggle("is-live", live.has(i)))
      labels.forEach((text, i) => text.classList.toggle("is-live", live.has(i)))
    }

    onBuffer(`env-${base}`, (data) => {
      if (sameArray(data, voices)) return
      voices = Array.from(data)
      frame(drawVoices)
    })

    new ResizeObserver(() => {
      width = curve.clientWidth
      height = curve.clientHeight
      curve.setAttribute("viewBox", `0 0 ${width} ${height}`)
      draw()
    }).observe(curve)
    // A preset or Sync changes several of these at once: one redraw for all of them.
    for (let offset = 0; offset < (loop ? 9 : 8); offset++) p(offset).onChange(() => frame(draw))
  }

  // ---------- LFO ----------

  // Offsets inside an LFO block; see crates/nxs/src/lfo.rs.
  const LFO = { rate: 0, sync: 1, rateSync: 2, retrigger: 3, shape: 4, delay: 5, fade: 6, phase: 7, smooth: 8, polarity: 9 }

  // The shapes, in the order of the Shape param, as nxs_dsp::lfo::Shape draws them (all
  // start at 0, or their first level, and rise). Sample & hold has no fixed wave: the
  // screen draws a few steps as a picture, and the markers show the real levels.
  const SH_STEPS = [0.55, -0.35, 0.9, -0.8]
  const SHAPES = [
    { name: "Triangle", at: (p) => (p < 0.25 ? 4 * p : p < 0.75 ? 2 - 4 * p : 4 * p - 4), icon: "M2 7L7 2L17 12L22 7" },
    { name: "Sine", at: (p) => Math.sin(2 * Math.PI * p), icon: "M2 7C5 0 9 0 12 7S19 14 22 7" },
    { name: "Square", at: (p) => (p < 0.5 ? 1 : -1), icon: "M2 12V2H12V12H22V2" },
    { name: "Saw Up", at: (p) => (p < 0.5 ? 2 * p : 2 * p - 2), icon: "M2 7L12 2V12L22 7" },
    { name: "Saw Down", at: (p) => (p < 0.5 ? -2 * p : 2 - 2 * p), icon: "M2 7L12 12V2L22 7" },
    { name: "S&H", at: (p) => SH_STEPS[Math.min(3, Math.floor(p * 4))], icon: "M2 9H7V3H12V11H17V5H22" },
  ]

  /**
   * An LFO block, on two tabs.
   *   Wave: one cycle of its wave (as it plays: start phase, smoothing, polarity), the
   *         shape buttons, Rate (Hz, or a note length with Sync) and the Sync pill.
   *   More: Delay, Fade In, Phase and Smooth, and the Retrig and Uni pills.
   * While notes sound, a marker rides the screen at each voice's phase and output (from
   * the DSP's "lfo-<base>" buffer), so a delay, a fade-in or sample & hold's levels
   * show as they happen. Depth knobs are the plugin's own; put them beside this element.
   */
  function lfo(element, block) {
    const { base, title } = block
    const p = (offset) => params.get(base + offset)
    element.classList.add("nxs-lfo")
    if (element.dataset.nxsLayout === "row") element.classList.add("is-row")
    element.dataset.tab = "wave"

    // ---- Head: title, tabs, and each tab's pills.
    const head = Object.assign(document.createElement("div"), { className: "nxs-envelope-head" })
    const label = Object.assign(document.createElement("span"), { className: "nxs-label", textContent: title })
    const tabs = Object.assign(document.createElement("div"), { className: "nxs-tabs" })
    tabs.setAttribute("role", "tablist")
    for (const [tab, text] of [["wave", "Wave"], ["more", "More"]]) {
      const button = Object.assign(document.createElement("button"), { type: "button", textContent: text })
      button.setAttribute("role", "tab")
      button.dataset.for = tab
      button.addEventListener("click", () => {
        element.dataset.tab = tab
        for (const b of tabs.children) b.setAttribute("aria-selected", String(b.dataset.for === tab))
        // The markers stood still while the More page was up.
        if (tab === "wave") frame(drawVoices)
      })
      button.setAttribute("aria-selected", String(tab === "wave"))
      tabs.append(button)
    }
    const pills = Object.assign(document.createElement("div"), { className: "nxs-pills" })
    const pill = (offset, text, tab) => {
      const button = document.createElement("button")
      toggle(button, p(offset), { label: text })
      button.dataset.tab = tab
      pills.append(button)
    }
    pill(LFO.sync, "Sync", "wave")
    pill(LFO.retrigger, "Retrig", "more")
    pill(LFO.polarity, "Uni", "more")
    head.append(label, tabs, pills)

    // ---- Wave tab: the screen, the shape buttons, Rate.
    const curve = svg("svg", { class: "nxs-envelope-curve", "aria-hidden": "true" })
    const fill = svg("path", { class: "fill", fill: fadeGradient(curve) })
    const centre = svg("path", { class: "centre" })
    const line = svg("path", { class: "seg" })
    const markers = svg("g", { class: "markers" })
    curve.append(centre, fill, line, markers)
    const screen = Object.assign(document.createElement("div"), { className: "nxs-display nxs-envelope-screen" })
    screen.append(curve)

    const shapes = document.createElement("div")
    choice(shapes, p(LFO.shape))
    shapes.classList.add("nxs-lfo-shapes")
    ;[...shapes.children].forEach((button, i) => {
      const icon = svg("svg", { viewBox: "0 0 24 14", "aria-hidden": "true" })
      icon.append(svg("path", { d: SHAPES[i].icon }))
      button.replaceChildren(icon)
      button.title = SHAPES[i].name
      button.setAttribute("aria-label", SHAPES[i].name)
    })
    const view = Object.assign(document.createElement("div"), { className: "nxs-lfo-view" })
    view.append(screen, shapes)

    const knobRow = (entries) => {
      const row = Object.assign(document.createElement("div"), { className: "nxs-envelope-knobs" })
      for (const [offset, name, mode] of entries) {
        const holder = document.createElement("div")
        if (mode) holder.dataset.mode = mode
        knob(holder, p(offset), { label: name, size: "mini" })
        row.append(holder)
      }
      pairSyncKnobs(row)
      return row
    }
    const wave = Object.assign(document.createElement("div"), { className: "nxs-lfo-page" })
    wave.dataset.tab = "wave"
    wave.append(view, knobRow([[LFO.rate, "Rate", "free"], [LFO.rateSync, "Rate", "sync"]]))

    // ---- More tab: the professional controls.
    const more = Object.assign(document.createElement("div"), { className: "nxs-lfo-page" })
    more.dataset.tab = "more"
    more.append(knobRow([[LFO.delay, "Delay"], [LFO.fade, "Fade In"], [LFO.phase, "Phase"], [LFO.smooth, "Smooth"]]))

    element.replaceChildren(head, wave, more)

    let width = 0
    let height = 0
    let voices = []
    const pad = 5
    const x = (phase) => pad + phase * (width - 2 * pad)
    // Bipolar output spans the screen from −1 to 1, unipolar from 0 to 1.
    const unipolar = () => p(LFO.polarity).normalized >= 0.5
    const y = (value) => {
      const v = unipolar() ? 2 * value - 1 : value
      return height / 2 - Math.max(-1, Math.min(1, v)) * (height / 2 - pad)
    }

    // One cycle as it plays: read from the start phase, through the smoothing (run for
    // a cycle first so the drawn one is settled), in the block's polarity.
    function waveform() {
      const shape = SHAPES[Math.round(p(LFO.shape).plain)] ?? SHAPES[0]
      const offset = p(LFO.phase).plain / 360
      const smooth = p(LFO.smooth).plain
      const N = 96
      const k = smooth > 0 ? 1 - Math.exp(-1 / (smooth * 0.25 * N)) : 1
      let state = shape.at(offset % 1)
      const points = []
      for (let pass = 0; pass < 2; pass++) {
        for (let i = 0; i <= N; i++) {
          const phase = i / N
          state += (shape.at((phase + offset) % 1) - state) * k
          if (pass === 1) points.push([phase, unipolar() ? 0.5 * (state + 1) : state])
        }
      }
      return points
    }

    function draw() {
      element.classList.toggle("is-synced", p(LFO.sync).normalized >= 0.5)
      if (!width || hiddenByPane()) return
      const points = waveform().map(([phase, value]) => [x(phase), y(value)])
      const path = points.map(([px, py], i) => `${i ? "L" : "M"}${px.toFixed(1)} ${py.toFixed(1)}`).join("")
      const floor = y(unipolar() ? 0 : -1)
      line.setAttribute("d", path)
      fill.setAttribute("d", `${path}L${x(1).toFixed(1)} ${floor.toFixed(1)}L${x(0).toFixed(1)} ${floor.toFixed(1)}Z`)
      const zero = y(unipolar() ? 0.5 : 0)
      centre.setAttribute("d", `M${x(0).toFixed(1)} ${zero.toFixed(1)}H${x(1).toFixed(1)}`)
      drawVoices()
    }

    const hiddenByPane = hiddenPane(element)
    onShown(element, draw)

    function drawVoices() {
      // The wave and its markers are on the Wave page only.
      if (!width || element.dataset.tab !== "wave" || hiddenByPane()) return
      let shown = 0
      for (let i = 0; i + 2 < voices.length; i += 3) {
        if (voices[i] < 0.5) continue
        let marker = markers.children[shown]
        if (!marker) {
          marker = svg("g", { class: "marker" })
          marker.append(svg("circle", { r: 4, class: "ring" }), svg("circle", { r: 1.6, class: "core" }))
          markers.append(marker)
        }
        marker.setAttribute("transform", `translate(${x(voices[i + 1]).toFixed(1)} ${y(voices[i + 2]).toFixed(1)})`)
        marker.style.display = ""
        shown++
      }
      for (let i = shown; i < markers.children.length; i++) markers.children[i].style.display = "none"
      line.classList.toggle("is-live", shown > 0)
    }

    onBuffer(`lfo-${base}`, (data) => {
      if (sameArray(data, voices)) return
      voices = Array.from(data)
      frame(drawVoices)
    })

    new ResizeObserver(() => {
      width = curve.clientWidth
      height = curve.clientHeight
      curve.setAttribute("viewBox", `0 0 ${width} ${height}`)
      draw()
    }).observe(curve)
    for (let offset = 0; offset < 10; offset++) p(offset).onChange(() => frame(draw))
  }

  // ---------- Scope ----------

  /**
   * `autoScale`: draw the trace scaled to its own range, so a quiet signal still shows
   * its shape (a chip voice swings about ±0.08). Ranges under ±0.01 (−40 dBFS) are not
   * raised further, so silence stays a flat line and hiss isn't blown up.
   */
  function scope(canvas, bufferName, { autoScale = false } = {}) {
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

      // A margin for the glow, in proportion: a fixed one would leave a short display
      // almost no room for the wave.
      const pad = Math.min(24, Math.round(height * 0.12))
      let gain = 1
      let centre = 0
      if (autoScale) {
        // The trace's own range, centred: a slow offset (a high-pass settling after a
        // note) must not squash the wave.
        let low = Infinity
        let high = -Infinity
        for (const x of last) {
          low = Math.min(low, x)
          high = Math.max(high, x)
        }
        centre = (high + low) / 2
        gain = 1 / Math.max((high - low) / 2, 0.01)
      }
      const amplitude = height / 2 - pad
      context.beginPath()
      for (let i = 0; i < last.length; i++) {
        const x = (i / (last.length - 1)) * width
        const y = height / 2 - Math.max(-1, Math.min(1, (last[i] - centre) * gain)) * amplitude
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

    const hidden = hiddenPane(canvas)
    const drawShown = () => {
      if (!hidden()) draw()
    }
    onShown(canvas, drawShown)
    onBuffer(bufferName, (data) => {
      last = data
      frame(drawShown)
    })

    new ResizeObserver(resize).observe(canvas)

    return {
      /** Sets the trace colour (any CSS colour). */
      setColor(value) {
        color = value
        frame(drawShown)
      },
    }
  }

  function sameSamples(a, b) {
    if (!a || !b || a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
    return true
  }

  // ---------- Tabs ----------

  /**
   * Panes on tabs: `<div data-nxs-tabs="Amp|Filter">` holding one `[data-nxs-pane]` per
   * label. Every pane sits in the same grid cell and the hidden ones are only made
   * invisible, so the container is always as big as its biggest pane and nothing jumps
   * when the tab changes. The tab strip uses the LFO block's look.
   *
   * A pane with `data-nxs-live="<buffer>"` lights a dot on its tab while that buffer
   * holds anything but zeros (an envelope or LFO view: a voice is using it), and with
   * `"<buffer>:<i>"` while value i is 0 or more (a step index, −1 when idle). So a
   * hidden block that moves the sound is never a surprise.
   */
  function tabs(element) {
    const labels = element.dataset.nxsTabs.split("|")
    const panes = [...element.querySelectorAll(":scope > [data-nxs-pane]")]
    element.classList.add("nxs-tabbed")
    const head = Object.assign(document.createElement("div"), { className: "nxs-tabbed-head" })
    const strip = Object.assign(document.createElement("div"), { className: "nxs-tabs" })
    strip.setAttribute("role", "tablist")
    const stack = Object.assign(document.createElement("div"), { className: "nxs-tabbed-panes" })
    const buttons = labels.map((text, i) => {
      const button = Object.assign(document.createElement("button"), { type: "button" })
      button.setAttribute("role", "tab")
      const dot = Object.assign(document.createElement("span"), { className: "nxs-tab-dot" })
      button.append(dot, document.createTextNode(text))
      button.addEventListener("click", () => show(i))
      button.addEventListener("keydown", (event) => {
        const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key]
        if (!step) return
        event.preventDefault()
        show((i + step + labels.length) % labels.length)
        buttons[(i + step + labels.length) % labels.length].focus()
      })
      return button
    })
    strip.append(...buttons)
    head.append(strip)
    // Anything else the page put in the container stays in the head, after the tabs.
    for (const child of [...element.children]) if (!child.hasAttribute("data-nxs-pane")) head.append(child)
    stack.append(...panes)
    element.replaceChildren(head, stack)

    function show(index) {
      panes.forEach((pane, i) => pane.classList.toggle("is-shown", i === index))
      buttons.forEach((b, i) => {
        b.setAttribute("aria-selected", String(i === index))
        b.tabIndex = i === index ? 0 : -1
      })
      element.dataset.tab = String(index)
      panes[index]?.dispatchEvent(new Event("nxs-shown", { bubbles: true }))
    }
    show(0)

    panes.forEach((pane, i) => {
      const live = pane.dataset.nxsLive
      if (!live) return
      const [name, at] = live.split(":")
      let lit = false
      onBuffer(name, (data) => {
        const now = at === undefined ? data.some((x) => x !== 0) : data[Number(at)] >= 0
        if (now === lit) return
        lit = now
        buttons[i].classList.toggle("is-live", now)
      })
    })
    return { show }
  }

  // ---------- Sequence ----------

  /**
   * A step sequence kept in custom state, as tracker macros are: values, a loop point
   * and a release point, saved as text under one state key ("15 13 | 11 / 4 0": `|`
   * marks the loop, `/` follows the released value).
   *
   *   <div data-nxs-sequence="vol" data-nxs-range="0:15"
   *        data-nxs-playhead="macro-pos:0"></div>
   *
   * Paint values by dragging across the bars (one state write when the drag ends);
   * click the two lanes below them to set or clear the loop and release points; or
   * type the text. While the state has no value for the key, the editor shows its
   * fallback text (`NXS.sequence(key).setFallback(text)`), e.g. a factory preset's.
   * The playhead shows the step a buffer value names (−1: none).
   */
  const MAX_STEPS = 64

  function parseSequence(text, [min, max]) {
    const values = []
    let loop = -1
    let release = -1
    for (const token of String(text ?? "").match(/-?\d+|[|/]/g) ?? []) {
      if (values.length >= MAX_STEPS) break
      if (token === "|") loop = values.length
      else if (token === "/") release = values.length - 1
      else values.push(Math.min(max, Math.max(min, Number(token))))
    }
    if (loop >= values.length) loop = -1
    if (release < 0 || release >= values.length) release = -1
    return { values, loop, release }
  }

  function sequenceText({ values, loop, release }) {
    const parts = []
    values.forEach((v, i) => {
      if (i === loop) parts.push("|")
      parts.push(String(v))
      if (i === release) parts.push("/")
    })
    return parts.join(" ")
  }

  const sequences = new Map()

  function sequence(element) {
    const key = element.dataset.nxsSequence
    const [min, max] = (element.dataset.nxsRange ?? "0:15").split(":").map(Number)
    const range = [min, max]
    let fallback = ""
    let seq = parseSequence("", range)
    let playhead = -1
    let painting = null

    element.classList.add("nxs-sequence")
    const graph = svg("svg", { class: "nxs-seq-graph", "aria-label": `${key} sequence` })
    const bars = svg("g", {})
    const zero = svg("line", { class: "nxs-seq-zero" })
    const lanes = svg("g", {})
    graph.append(zero, bars, lanes)
    const foot = Object.assign(document.createElement("div"), { className: "nxs-seq-foot" })
    const input = Object.assign(document.createElement("input"), { type: "text", className: "nxs-seq-text", spellcheck: false })
    input.setAttribute("aria-label", `${key} sequence text`)
    const length = Object.assign(document.createElement("span"), { className: "nxs-seq-length" })
    length.dataset.layoutText = ""
    const shorter = Object.assign(document.createElement("button"), { type: "button", className: "nxs-menu-step" })
    const longer = Object.assign(document.createElement("button"), { type: "button", className: "nxs-menu-step" })
    shorter.append(stepIcon("minus"))
    longer.append(stepIcon("plus"))
    shorter.setAttribute("aria-label", "One step shorter")
    longer.setAttribute("aria-label", "One step longer")
    foot.append(input, shorter, length, longer)
    element.replaceChildren(graph, foot)

    // Geometry: the bars fill the graph above two marker lanes.
    const LANE = 14
    let width = 0
    let height = 0
    const slots = () => Math.min(MAX_STEPS, Math.max(16, Math.ceil((seq.values.length + 1) / 8) * 8))
    const barsHeight = () => height - 2 * LANE - 4
    const yOf = (v) => {
      const top = 2
      const h = barsHeight() - top
      return top + ((max - v) / (max - min)) * h
    }

    function stored() {
      const value = state.get()
      return value && typeof value === "object" && key in value ? value[key] : undefined
    }

    function load() {
      const text = stored() ?? fallback
      seq = parseSequence(text, range)
      if (document.activeElement !== input) input.value = sequenceText(seq)
      draw()
    }

    function commit() {
      const current = state.get()
      const next = current && typeof current === "object" ? { ...current } : {}
      next[key] = sequenceText(seq)
      state.set(next)
      input.value = next[key]
      draw()
    }

    // The elements are made once and only updated: a bar per possible step (unused
    // ones hidden), and per lane its strip, label, mark and glyph. While the song plays
    // the playhead moves every step; that only moves a class between two bars.
    const set = (element, attributes) => {
      for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value)
    }
    const barRects = Array.from({ length: MAX_STEPS }, () => svg("rect", { rx: 1.5 }))
    bars.append(...barRects)
    const laneParts = ["loop", "rel"].map((text) => {
      const strip = svg("rect", { class: "nxs-seq-lane", x: 0, rx: 3 })
      const label = svg("text", { class: "nxs-seq-lane-label", x: 4 })
      label.textContent = text
      const mark = svg("rect", { rx: 2 })
      const glyph = svg("text", { class: "nxs-seq-mark-glyph" })
      lanes.append(strip, label, mark, glyph)
      return { strip, label, mark, glyph }
    })

    const barClass = (i) => {
      const cls = ["nxs-seq-bar"]
      if (i >= seq.values.length) cls.push("is-empty")
      if (i === playhead) cls.push("is-playing")
      if (seq.loop >= 0 && i >= seq.loop && (seq.release < 0 || i <= seq.release || seq.loop > seq.release)) cls.push("is-looped")
      return cls.join(" ")
    }

    function draw() {
      if (!width || !height) return
      const n = slots()
      const w = width / n
      const base = yOf(Math.min(max, Math.max(min, 0)))
      set(zero, { x1: 0, x2: width, y1: base, y2: base })
      barRects.forEach((rect, i) => {
        rect.style.display = i < n ? "" : "none"
        if (i >= n) return
        const inside = i < seq.values.length
        const y = yOf(inside ? seq.values[i] : 0)
        const top = Math.min(y, base)
        const h = Math.max(2, Math.abs(y - base))
        set(rect, { class: barClass(i), x: i * w + 1, y: inside ? top : base - 1, width: Math.max(1, w - 2), height: inside ? h : 2 })
      })
      const laneTop = barsHeight() + 2
      ;[
        [seq.loop, "|", "is-loop"],
        [seq.release, "/", "is-release"],
      ].forEach(([index, text, cls], row) => {
        const { strip, label, mark, glyph } = laneParts[row]
        const y = laneTop + row * (LANE + 2)
        set(strip, { y, width, height: LANE })
        set(label, { y: y + LANE - 3 })
        mark.style.display = glyph.style.display = index >= 0 ? "" : "none"
        if (index < 0) return
        set(mark, { class: `nxs-seq-mark ${cls}`, x: index * w + 1, y: y + 1, width: Math.max(2, w - 2), height: LANE - 2 })
        set(glyph, { x: index * w + w / 2, y: y + LANE - 3 })
        glyph.textContent = text
      })
      length.textContent = `${seq.values.length}`.padStart(2, " ")
    }

    // Where the graph is on the page, read once when a gesture starts: reading it on
    // every pointer move would lay the page out again each time.
    let box = null
    function at(event) {
      const n = slots()
      const i = Math.max(0, Math.min(n - 1, Math.floor(((event.clientX - box.left) / box.width) * n)))
      const y = event.clientY - box.top
      return { i, y }
    }

    graph.addEventListener("pointerdown", (event) => {
      box = graph.getBoundingClientRect()
      const { i, y } = at(event)
      if (y > barsHeight()) {
        // A lane: set or clear the loop (top) or release (bottom) point.
        if (i >= seq.values.length) return
        const lane = y > barsHeight() + LANE + 2 ? "release" : "loop"
        seq[lane] = seq[lane] === i ? -1 : i
        commit()
        return
      }
      graph.setPointerCapture(event.pointerId)
      painting = true
      paint(event)
    })
    graph.addEventListener("pointermove", (event) => {
      if (painting) paint(event)
    })
    const finish = () => {
      if (!painting) return
      painting = false
      commit()
    }
    graph.addEventListener("pointerup", finish)
    graph.addEventListener("pointercancel", finish)

    function paint(event) {
      const { i, y } = at(event)
      const h = barsHeight() - 2
      const v = Math.round(max - (Math.min(h, Math.max(0, y - 2)) / h) * (max - min))
      // Painting past the end makes the sequence longer, filling the gap with zeros.
      while (seq.values.length <= i && seq.values.length < MAX_STEPS) seq.values.push(Math.min(max, Math.max(min, 0)))
      seq.values[i] = v
      input.value = sequenceText(seq)
      frame(draw)
    }

    shorter.addEventListener("click", () => {
      if (!seq.values.length) return
      seq.values.pop()
      if (seq.loop >= seq.values.length) seq.loop = -1
      if (seq.release >= seq.values.length) seq.release = -1
      commit()
    })
    longer.addEventListener("click", () => {
      if (seq.values.length >= MAX_STEPS) return
      seq.values.push(seq.values.at(-1) ?? Math.min(max, Math.max(min, 0)))
      commit()
    })
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") input.blur()
      if (event.key === "Escape") {
        input.value = sequenceText(seq)
        input.blur()
      }
    })
    input.addEventListener("change", () => {
      seq = parseSequence(input.value, range)
      commit()
    })

    const [bufferName, index] = (element.dataset.nxsPlayhead ?? "").split(":")
    if (bufferName) {
      onBuffer(bufferName, (data) => {
        const now = Math.round(data[Number(index ?? 0)] ?? -1)
        if (now === playhead) return
        const before = playhead
        playhead = now
        frame(() => {
          for (const i of [before, playhead]) if (i >= 0 && i < MAX_STEPS) barRects[i].setAttribute("class", barClass(i))
        })
      })
    }

    new ResizeObserver(() => {
      width = graph.clientWidth
      height = graph.clientHeight
      graph.setAttribute("viewBox", `0 0 ${width} ${height}`)
      draw()
    }).observe(graph)
    state.onChange(load)

    const api = {
      setFallback(text) {
        fallback = text ?? ""
        if (stored() === undefined) load()
      },
      get text() {
        return sequenceText(seq)
      },
    }
    sequences.set(key, api)
    return api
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

  // ---------- Field (typed values) ----------

  /**
   * A text field for a value typed in words and numbers. The plugin owns the meaning:
   * `text()` says what the field shows, `commit(typed)` applies what was typed and
   * returns false (or a reason, a string) if it can't, and the optional
   * `step(direction, big)` nudges the value for the arrow keys and the wheel. Every
   * commit or nudge is one edit (one undo step per param it sets).
   *
   * Enter or leaving the field commits; Escape puts the value back. Text the plugin
   * refuses on Enter stays in the field, marked, with the reason as its title, to be
   * fixed; leaving the field instead puts the value back, still marked until the
   * next draw. `refresh()` redraws the value (on the next frame);
   * the field isn't redrawn while it is being typed in.
   */
  function field(element, { text, commit, step, label = "Value" }) {
    const input = Object.assign(document.createElement("input"), {
      type: "text",
      className: "nxs-field-input",
      spellcheck: false,
      autocomplete: "off",
    })
    input.setAttribute("aria-label", label)
    element.classList.add("nxs-field")
    element.replaceChildren(input)
    let editing = false

    function draw() {
      if (editing) return
      const value = text()
      if (input.value !== value) input.value = value
    }
    const refresh = () => frame(draw)

    function settle(reason) {
      input.toggleAttribute("aria-invalid", reason !== null)
      input.title = reason ?? ""
    }

    function apply() {
      const result = commit(input.value)
      if (result === false || typeof result === "string") {
        settle(typeof result === "string" ? result : "Not a value")
        return false
      }
      settle(null)
      return true
    }

    input.addEventListener("focus", () => {
      editing = true
      input.select()
    })
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        if (apply()) input.blur()
      } else if (event.key === "Escape") {
        settle(null)
        editing = false
        draw()
        input.blur()
      } else if (step && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        event.preventDefault()
        step(event.key === "ArrowUp" ? 1 : -1, event.shiftKey)
        settle(null)
        editing = false
        draw()
        input.select()
        editing = true
      }
    })
    input.addEventListener("blur", () => {
      // Leaving the field commits what was typed, unless the plugin refuses it; then
      // the value goes back (the reason stays visible until the next draw).
      if (input.value !== text() && !apply()) settle(null)
      editing = false
      draw()
    })
    if (step) {
      element.addEventListener(
        "wheel",
        (event) => {
          event.preventDefault()
          step(event.deltaY < 0 ? 1 : -1, event.shiftKey)
        },
        { passive: false },
      )
    }
    draw()
    return { refresh, input }
  }

  function mount(root = document) {
    document.body.classList.add(`nxs-theme-${plugin.theme}`)
    defs()
    // Tabs first: they only move the panes, which the controls below then fill.
    for (const element of root.querySelectorAll("[data-nxs-tabs]")) tabs(element)
    for (const element of root.querySelectorAll("[data-nxs-sequence]")) sequence(element)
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
      const labels = element.dataset.nxsLabels?.split("|")
      if (param) choice(element, param, labels ? { labels } : {})
      else console.warn(`nxs: no param ${element.dataset.nxsChoice}`)
    }
    for (const element of root.querySelectorAll("[data-nxs-menu]")) {
      const param = params.get(Number(element.dataset.nxsMenu))
      const notes = Object.fromEntries(
        (element.dataset.nxsNotes ?? "")
          .split("|")
          .filter(Boolean)
          .map((pair) => [Number(pair.split(":")[0]), pair.slice(pair.indexOf(":") + 1)]),
      )
      if (param) menu(element, param, { notes })
      else console.warn(`nxs: no param ${element.dataset.nxsMenu}`)
    }
    for (const element of root.querySelectorAll("[data-nxs-toggle]")) {
      const param = params.get(Number(element.dataset.nxsToggle))
      const label = element.dataset.nxsLabel
      if (param) toggle(element, param, label ? { label } : {})
    }
    for (const element of root.querySelectorAll("[data-nxs-envelope]")) {
      const blocks = plugin.envelopes ?? []
      const wanted = element.dataset.nxsEnvelope
      const block = wanted ? blocks.find((b) => b.base === Number(wanted)) : blocks[0]
      if (block) envelope(element, block)
      else console.warn(`nxs: no envelope block ${wanted ?? ""} in plugin.json`)
    }
    for (const element of root.querySelectorAll("[data-nxs-lfo]")) {
      const block = (plugin.lfos ?? []).find((b) => b.base === Number(element.dataset.nxsLfo))
      if (block) lfo(element, block)
      else console.warn(`nxs: no LFO block ${element.dataset.nxsLfo} in plugin.json`)
    }
    // Modulated values: each knob shows where the DSP has its param right now.
    let modulated = new Set()
    onBuffer("modulation", (data) => {
      const now = new Set()
      for (let i = 0; i + 1 < data.length; i += 2) {
        const param = data[i] >= 0 ? params.get(Math.round(data[i])) : null
        if (!param) continue
        now.add(param)
        param.modulate(data[i + 1])
      }
      for (const param of modulated) if (!now.has(param)) param.modulate(null)
      modulated = now
    })
    for (const canvas of root.querySelectorAll("canvas[data-nxs-scope]")) {
      const autoScale = canvas.dataset.nxsScale === "auto"
      scopes.set(canvas.dataset.nxsScope, scope(canvas, canvas.dataset.nxsScope, { autoScale }))
    }
  }

  // Studio sizes the frame for us; 800x600 is the default, so no resize message.

  window.NXS = {
    plugin,
    param: (id) => params.get(id),
    scope: (name) => scopes.get(name),
    sequence: (key) => sequences.get(key),
    onBuffer,
    frame,
    state,
    mount,
    toPlain,
    toNormalized,
    format,
    field,
  }
})()
