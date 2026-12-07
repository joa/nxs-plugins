// Marjaryasana's layout sweep, to paste into the console of its UI (the packed
// plugin in `make host PLUGIN=marjaryasana`, or its ui.html on its own) after
// scripts/ui-layout-check.js. The generic check can't see the readout: it stays
// empty until the DSP's "delay" buffer arrives. This feeds that buffer as the DSP
// would after every param change (latencies from docs/marjaryasana.md §1.2; the
// DSP's own values are pinned by plugins/marjaryasana/test.mjs), then walks 96
// states: 44.1, 48 and 192 kHz × Match × Unit × {0, max, 1234.567 ms / 98765 smp,
// 0.021 ms / 1 smp}. It reports anything that moves or resizes, text outside its
// box or panel, and a truncated field. Await `window.__states`; `__emptyHeights`
// are the readout lines' heights before the first buffer (they must equal the
// filled ones).
//
// In the test host the feed is replaced as soon as the real DSP reports; pause the
// transport first, or use the UI on its own.

// Feeds the "delay" buffer as the DSP would, after every param change, at a given rate.
window.__feedRate = window.__feedRate ?? 44100
const __spvfd = window.SPVFD
window.SPVFD = (id, n) => {
  __spvfd(id, n)
  const P = (i) => window.NXS.param(i).plain
  const r = window.__feedRate
  const fl = (r <= 50000 ? 2048 : r <= 100000 ? 4096 : 8192) * 1.25
  const fcp = 40 + Math.max(8, Math.round(0.0015 * r)) + 39
  const m = [fl, fcp, 46]
  const k = Math.round(P(4))
  const d = k > 0 ? m[k - 1] : P(1) >= 0.5 ? P(3) : Math.round((P(2) * r) / 1000)
  window.__vstOnProcessorBuffers({ delay: [r, Math.min(384000, d), ...m] })
}
const __empty = [...document.querySelectorAll('[data-layout-text]')].map(e => e.getBoundingClientRect().height)
window.__states = (async () => {
  const frames = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
  const SEL = ".nxs-header, .nxs-panel, .nxs-display, .nxs-toggle, .nxs-choice, .nxs-field, [data-layout-text], #out-tick, svg"
  const placed = new Map()
  const problems = []
  const N = (id, plain) => window.NXS.toNormalized(window.NXS.param(id).spec, plain)
  const states = []
  for (const rate of [44100, 48000, 192000])
    for (const match of [0, 1, 2, 3])
      for (const unit of [0, 1])
        for (const [ms, smp] of [[0, 0], [2000, 384000], [1234.567, 98765], [0.021, 1]])
          states.push({ rate, match, unit, ms, smp })
  for (const s of states) {
    window.__feedRate = s.rate
    window.SPVFD(2, N(2, s.ms)); window.SPVFD(3, N(3, s.smp)); window.SPVFD(1, s.unit); window.SPVFD(4, N(4, s.match))
    await frames()
    const label = JSON.stringify(s)
    for (const el of document.querySelectorAll(SEL)) {
      if (!el.getClientRects().length) continue
      const b = el.getBoundingClientRect()
      const key = el.id === "out-tick" ? null : [b.left, b.top, b.width, b.height].map((v) => v.toFixed(1)).join()
      if (key === null) continue
      if (!placed.has(el)) placed.set(el, key)
      else if (placed.get(el) !== key) problems.push(`${label}: ${el.id || el.className?.baseVal || el.className} moved/resized ${placed.get(el)} -> ${key}`)
    }
    for (const el of document.querySelectorAll("[data-layout-text]")) {
      const r = document.createRange(); r.selectNodeContents(el)
      const t = r.getBoundingClientRect(), b = el.getBoundingClientRect()
      if (t.right > b.right + 0.5 || t.left < b.left - 0.5 || t.top < b.top - 0.5 || t.bottom > b.bottom + 0.5) problems.push(`${label}: ${el.id || el.className} "${el.textContent}" overflows t=${[t.left,t.right,t.top,t.bottom].map(Math.round)} b=${[b.left,b.right,b.top,b.bottom].map(Math.round)}`)
      const p = el.closest(".nxs-panel").getBoundingClientRect()
      if (b.right > p.right || b.left < p.left) problems.push(`${label}: "${el.textContent}" outside panel`)
    }
    const input = document.querySelector(".nxs-field-input")
    if (input.scrollWidth > input.clientWidth) problems.push(`${label}: field "${input.value}" truncated`)
  }
  return { states: states.length, ok: problems.length === 0, problems: [...new Set(problems)].slice(0, 30) }
})()
window.__emptyHeights = __empty
