// A layout check to paste into the browser console (or run with DevTools' evaluate)
// on a plugin UI. It sets every param to its minimum, middle and maximum, with the
// envelopes free and synced, and reports anything that would look broken:
//   - a label or value wider than its knob,
//   - a control outside its panel, or a panel outside the 800x600 page,
//   - two knobs' texts closer than 6 px (they read as one),
//   - a choice segment, or any element marked `data-layout-text` (readouts the page
//     fills itself), whose text is wider or taller than its box, or that sits outside
//     its panel or the page,
//   - a control or panel that moves or changes size between any two of those states
//     (no UI element may jump: AGENTS.md).
// It prints { ok: true } when the layout holds at every extreme. The UI draws on the
// next frame after a change (NXS.frame), so each state is measured two frames later;
// the check returns a promise, which DevTools' evaluate awaits.
;(async () => {
  const frames = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
  const MIN_TEXT_GAP = 6
  const textBox = (el) => {
    const r = document.createRange()
    r.selectNodeContents(el)
    return r.getBoundingClientRect()
  }
  const inside = (a, b) => a.left >= b.left - 0.5 && a.right <= b.right + 0.5 && a.top >= b.top - 0.5 && a.bottom <= b.bottom + 0.5
  const ids = (window.NXS_PLUGIN?.params ?? []).map((p) => p.id)
  const envelopes = (window.NXS_PLUGIN?.envelopes ?? []).map((e) => e.base)
  const lfos = (window.NXS_PLUGIN?.lfos ?? []).map((l) => l.base)
  // Where each control and panel was in the first state, to compare the others with.
  const STEADY = ".nxs-header, .nxs-panel, .nxs-display, .nxs-knob, .nxs-toggle, .nxs-choice, .nxs-tabs, .nxs-field"
  const placed = new Map()
  const problems = []
  for (const [label, n] of [["min", 0], ["mid", 0.37], ["max", 1]]) {
    for (const sync of [0, 1]) {
      for (const id of ids) window.SPVFD(id, n)
      for (const base of envelopes) window.SPVFD(base + 4, sync)
      for (const base of lfos) window.SPVFD(base + 1, sync)
      await frames()
      for (const el of document.querySelectorAll(STEADY)) {
        if (!el.getClientRects().length) continue
        const { left, top, width, height } = el.getBoundingClientRect()
        const first = placed.get(el)
        if (!first) placed.set(el, { left, top, width, height, state: `${label}/sync ${sync}` })
        else if ([left - first.left, top - first.top, width - first.width, height - first.height].some((d) => Math.abs(d) > 0.5)) {
          const what = el.querySelector(".name")?.textContent ?? el.className
          problems.push(`${label}/sync ${sync}: ${what} moved or resized since ${first.state}`)
        }
      }
      const page = document.querySelector("main").getBoundingClientRect()
      // Shown knobs only: a free/synced pair shares one slot and hides one of the two.
      const knobs = [...document.querySelectorAll(".nxs-knob")].filter((k) => k.getClientRects().length && getComputedStyle(k).visibility !== "hidden")
      const texts = []
      for (const k of knobs) {
        const box = k.getBoundingClientRect()
        const name = k.querySelector(".name").textContent
        for (const part of k.querySelectorAll(".name, .readout")) {
          const t = textBox(part)
          if (t.left < box.left - 0.5 || t.right > box.right + 0.5) problems.push(`${label}/sync ${sync}: ${name} ${part.className} wider than its knob`)
          texts.push([`${name} ${part.textContent}`, t, k])
        }
        const panel = k.closest(".nxs-panel")
        if (panel && !inside(box, panel.getBoundingClientRect())) problems.push(`${label}/sync ${sync}: ${name} outside its panel`)
      }
      for (const p of document.querySelectorAll(".nxs-panel, .nxs-header")) {
        if (p.getClientRects().length && !inside(p.getBoundingClientRect(), page)) problems.push(`${label}: ${p.className} outside the page`)
      }
      const page800 = { left: 0, top: 0, right: 800, bottom: 600 }
      for (const el of document.querySelectorAll(".nxs-choice button, [data-layout-text]")) {
        // Empty (a readout before its first buffer): no text to overflow, and an
        // empty range measures as a zero box at the page's corner.
        if (!el.getClientRects().length || !el.textContent.trim()) continue
        const box = el.getBoundingClientRect()
        const t = textBox(el)
        const what = `${el.closest("[data-nxs-choice]") ? "choice " : ""}"${el.textContent}"`
        if (t.left < box.left - 0.5 || t.right > box.right + 0.5 || t.top < box.top - 0.5 || t.bottom > box.bottom + 0.5) problems.push(`${label}: ${what} wider or taller than its box`)
        if (el.scrollWidth > el.clientWidth + 0.5) problems.push(`${label}: ${what} truncated`)
        const panel = el.closest(".nxs-panel, .nxs-header")
        if (panel && !inside(box, panel.getBoundingClientRect())) problems.push(`${label}: ${what} outside its panel`)
        if (!inside(box, page800)) problems.push(`${label}: ${what} outside the 800x600 page`)
      }
      for (let i = 0; i < texts.length; i++) {
        for (let j = i + 1; j < texts.length; j++) {
          const [na, a, ka] = texts[i]
          const [nb, b, kb] = texts[j]
          // A knob's own name and value are stacked; only neighbours side by side count.
          if (ka !== kb && a.top < b.bottom && b.top < a.bottom) {
            const gap = Math.max(b.left - a.right, a.left - b.right)
            if (gap < MIN_TEXT_GAP) problems.push(`${label}/sync ${sync}: "${na}" and "${nb}" ${gap.toFixed(1)} px apart`)
          }
        }
      }
    }
  }
  const result = { ok: problems.length === 0, problems: [...new Set(problems)] }
  console.log(result)
  return result
})()
