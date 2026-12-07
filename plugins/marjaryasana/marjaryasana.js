// Marjaryasana's UI logic: reading what was typed, and the words and numbers it shows.
//
// Pure functions first (node tests load this file too), then the page, which only
// runs where the kit is.
//
// The DSP is the authority on samples: it rounds a time to samples at its own rate
// and reports the result (buffer "delay": rate, delay, each Match's latency), so the
// page never rounds anything the DSP plays.

;(() => {
  "use strict"

  const PARAMS = { BYPASS: 0, UNIT: 1, TIME: 2, SAMPLES: 3, MATCH: 4 }
  const MAX_MS = 2000
  const MAX_SAMPLES = 384000

  /**
   * Reads a typed delay: "54ms", "54 ms", "2s", "2.5 s", "2400", "2400smp",
   * "2400 samples", with a comma for a decimal point too. A bare number is in the
   * current unit ("time": ms, "samples": samples).
   * Returns { unit: "time", ms } or { unit: "samples", samples }, or { error }.
   */
  function parseDelay(typed, currentUnit) {
    const m = /^\s*(\d+(?:[.,]\d*)?|[.,]\d+)\s*([a-zA-Z]*)\s*$/.exec(typed)
    if (!m) return { error: "Type a time (54 ms, 2 s) or samples (2400 smp)" }
    const number = Number(m[1].replace(",", "."))
    const suffix = m[2].toLowerCase()
    let unit = currentUnit
    let ms = number
    if (suffix === "ms") unit = "time"
    else if (suffix === "s" || suffix === "sec") [unit, ms] = ["time", number * 1000]
    else if (["smp", "smps", "sample", "samples", "spl", "spls"].includes(suffix)) unit = "samples"
    else if (suffix !== "") return { error: `Unknown unit "${m[2]}": use ms, s or smp` }

    if (unit === "samples") {
      if (!Number.isInteger(number)) return { error: "Samples are whole numbers" }
      if (number > MAX_SAMPLES) return { error: `At most ${MAX_SAMPLES} samples (2 s at 192 kHz)` }
      return { unit, samples: number }
    }
    // Times are kept to the microsecond (the Time param's step).
    ms = Math.round(ms * 1000) / 1000
    if (ms > MAX_MS) return { error: `At most ${MAX_MS} ms` }
    return { unit, ms }
  }

  /** "54 ms", "53.333 ms": up to three decimals, no trailing zeros. */
  function formatMs(ms) {
    return `${Number(ms.toFixed(3))} ms`
  }

  /** "2400 smp" in the field; "2400 samples" in prose. */
  function formatSamples(samples, long = false) {
    return `${Math.round(samples)} ${long ? (Math.round(samples) === 1 ? "sample" : "samples") : "smp"}`
  }

  /** "48 kHz", "44.1 kHz". */
  function formatRate(rate) {
    return `${Number((rate / 1000).toFixed(3))} kHz`
  }

  /** The ruler's length for a delay: the next 1-2-5 step at or above it (≥ 1). */
  function rulerSpan(value) {
    let decade = 1
    while (decade * 10 <= value) decade *= 10
    for (const k of [1, 2, 5, 10]) if (k * decade >= value) return Math.max(1, k * decade)
    return 10 * decade
  }

  const api = { parseDelay, formatMs, formatSamples, formatRate, rulerSpan, PARAMS, MAX_MS, MAX_SAMPLES }
  if (typeof module !== "undefined") module.exports = api
  if (typeof window === "undefined" || !window.NXS) return
  window.Marjaryasana = api

  // ---------- The page ----------

  const NXS = window.NXS
  const unitParam = NXS.param(PARAMS.UNIT)
  const timeParam = NXS.param(PARAMS.TIME)
  const samplesParam = NXS.param(PARAMS.SAMPLES)
  const matchParam = NXS.param(PARAMS.MATCH)
  const MATCHES = matchParam.spec.choices.slice(1) // after Off

  const setPlain = (param, plain) => param.set(NXS.toNormalized(param.spec, plain))
  const unit = () => (unitParam.plain >= 0.5 ? "samples" : "time")
  const match = () => Math.round(matchParam.plain) // 0: Off

  // What the DSP last reported: its rate, the delay it plays, each Match's latency.
  let rate = null
  let delay = null
  let matches = [null, null, null]
  NXS.onBuffer("delay", (data) => {
    rate = data[0]
    delay = data[1]
    matches = [data[2], data[3], data[4]]
    NXS.frame(draw)
  })

  /**
   * The delay in samples as it plays, once the DSP has said. A time is rounded to
   * the sample by the DSP only, so the UI never disagrees with what is heard.
   */
  function samplesNow() {
    if (match() > 0) return matches[match() - 1]
    if (unit() === "samples") return samplesParam.plain
    return delay
  }

  // The field: what the user meant, in their unit; a Match shows its latency.
  const field = NXS.field(document.getElementById("delay-field"), {
    label: "Delay",
    text() {
      if (match() > 0) {
        const n = matches[match() - 1]
        if (n === null) return ""
        return unit() === "samples" ? formatSamples(n) : formatMs((n * 1000) / rate)
      }
      return unit() === "samples" ? formatSamples(samplesParam.plain) : formatMs(timeParam.plain)
    },
    commit(typed) {
      const parsed = parseDelay(typed, unit())
      if (parsed.error) return parsed.error
      // The value first, then the unit, then Match Off: only the last edit changes
      // what the DSP plays, so it never fades to a half-made setting.
      if (parsed.unit === "samples") setPlain(samplesParam, parsed.samples)
      else setPlain(timeParam, parsed.ms)
      setPlain(unitParam, parsed.unit === "samples" ? 1 : 0)
      if (match() > 0) setPlain(matchParam, 0)
      return true
    },
    step(direction, big) {
      // One sample, or a tenth of a millisecond; ten times that with Shift.
      const from = samplesNow()
      if (unit() === "samples") {
        if (from === null) return
        setPlain(samplesParam, Math.min(MAX_SAMPLES, Math.max(0, from + direction * (big ? 10 : 1))))
      } else {
        const ms = match() > 0 ? (from === null ? null : (from * 1000) / rate) : timeParam.plain
        if (ms === null) return
        const next = Math.round((ms + direction * (big ? 1 : 0.1)) * 1000) / 1000
        setPlain(timeParam, Math.min(MAX_MS, Math.max(0, next)))
      }
      if (match() > 0) setPlain(matchParam, 0)
    },
  })

  // Unit: switching keeps the delay where it is, and only changes how it is said.
  const unitButtons = [...document.querySelectorAll("#unit button")]
  unitButtons.forEach((button, i) =>
    button.addEventListener("click", () => {
      const wanted = i === 1 ? "samples" : "time"
      if (wanted === unit()) return
      const n = samplesNow()
      if (match() === 0 && n !== null) {
        if (wanted === "samples") setPlain(samplesParam, n)
        else setPlain(timeParam, Math.round(((n * 1000) / rate) * 1000) / 1000)
      }
      setPlain(unitParam, i)
    }),
  )

  // Match cards.
  const cards = [...document.querySelectorAll(".match-card")]
  cards.forEach((card, i) => card.addEventListener("click", () => setPlain(matchParam, i)))

  // The display.
  const other = document.getElementById("other")
  const otherUnit = document.getElementById("other-unit")
  const rateText = document.getElementById("rate")
  const source = document.getElementById("source")
  const arch = document.getElementById("arch")
  const archGlow = document.getElementById("arch-glow")
  const outTick = document.getElementById("out-tick")
  const outLabel = document.getElementById("out-label")
  const spanLabel = document.getElementById("span-label")
  const RULER = { left: 40, right: 400, base: 156, height: 104 }

  const setText = (element, text) => {
    if (element.textContent !== text) element.textContent = text
  }

  function draw() {
    field.refresh()
    unitButtons.forEach((b, i) => b.setAttribute("aria-checked", String(i === (unit() === "samples" ? 1 : 0))))
    cards.forEach((card, i) => {
      card.setAttribute("aria-pressed", String(i === match()))
      if (i > 0) {
        const n = matches[i - 1]
        setText(card.querySelector(".latency"), n === null ? "" : `${formatSamples(n)}
${formatMs((n * 1000) / rate)}`)
      }
    })

    if (rate === null || delay === null) return
    // The other unit, from what the DSP plays.
    if (unit() === "samples") {
      setText(other, Number(((delay * 1000) / rate).toFixed(3)).toString())
      setText(otherUnit, "ms")
    } else {
      setText(other, String(delay))
      setText(otherUnit, delay === 1 ? "sample" : "samples")
    }
    setText(rateText, `at ${formatRate(rate)}`)
    setText(source, match() > 0 ? `matching ${MATCHES[match() - 1]}` : unit() === "samples" ? "as typed" : "time, rounded to the sample")

    // The arch: in at the left, out where the delay lands on the ruler.
    const inUnit = unit() === "samples" ? delay : (delay * 1000) / rate
    const span = rulerSpan(inUnit)
    const x = RULER.left + ((RULER.right - RULER.left) * inUnit) / span
    // Its height grows with its span, so a short delay is a low arch, not a spike.
    const rise = RULER.height * Math.min(1, 0.3 + (0.7 * (x - RULER.left)) / (RULER.right - RULER.left))
    const d = `M ${RULER.left} ${RULER.base} C ${RULER.left} ${RULER.base - rise * 1.33}, ${x} ${RULER.base - rise * 1.33}, ${x} ${RULER.base}`
    arch.setAttribute("d", d)
    archGlow.setAttribute("d", d)
    outTick.setAttribute("transform", `translate(${x} 0)`)
    // "out" sits under its dot, unless that would cover "in" or the span's label.
    outLabel.style.visibility = x > RULER.left + 40 && x < RULER.right - 90 ? "visible" : "hidden"
    setText(spanLabel, unit() === "samples" ? formatSamples(span) : formatMs(span))
  }

  for (const p of [unitParam, timeParam, samplesParam, matchParam]) p.onChange(() => NXS.frame(draw))
})()
