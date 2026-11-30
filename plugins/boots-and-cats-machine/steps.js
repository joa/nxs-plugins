// The step grid: three lanes of 16 steps. Each step is a param (0 off, 1 on,
// 2 accent), so the grid automates and saves with the project. A click moves a step
// on (off → on → accent → off): one edit, one undo step. The playhead comes from the
// DSP's "club" buffer (value 3: the step playing, −1 when stopped); steps past the
// pattern length (param 4) are dimmed. Only classes and data attributes change, so
// nothing moves or resizes.
;(() => {
  "use strict"
  const LANES = [
    { name: "BOOTS", icon: "boot", lane: "lane-boots", base: 28 },
    { name: "AND", icon: "harness", lane: "lane-and", base: 44 },
    { name: "CATS", icon: "cat", lane: "lane-cats", base: 60 },
  ]
  const STEPS = 16
  const LENGTH = 4
  const STATES = ["off", "on", "accent"]

  function build(container) {
    const columns = Array.from({ length: STEPS }, () => [])
    for (const { name, icon, lane, base } of LANES) {
      const row = Object.assign(document.createElement("div"), { className: `lane ${lane}` })
      row.setAttribute("role", "group")
      row.setAttribute("aria-label", name)
      const label = Object.assign(document.createElement("div"), { className: "name" })
      label.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${window.BootsIcons.PATHS[icon]}</svg>`
      label.append(name)
      row.append(label)
      for (let i = 0; i < STEPS; i++) {
        const param = NXS.param(base + i)
        const step = Object.assign(document.createElement("button"), { type: "button", className: "step" })
        step.addEventListener("click", () => {
          const next = (Math.round(param.plain) + 1) % 3
          param.set(NXS.toNormalized(param.spec, next))
        })
        param.onChange((p) => {
          const state = Math.round(p.plain)
          step.dataset.state = String(state)
          step.setAttribute("aria-label", `${name} step ${i + 1}: ${STATES[state]}`)
        })
        columns[i].push(step)
        row.append(step)
      }
      container.append(row)
    }

    NXS.param(LENGTH).onChange((p) => {
      const length = Math.round(p.plain)
      columns.forEach((steps, i) => steps.forEach((s) => s.classList.toggle("is-out", i >= length)))
    })

    let now = -1
    NXS.onBuffer("club", (club) => {
      const playing = Math.round(club[3])
      if (playing === now) return
      if (now >= 0) for (const s of columns[now]) s.classList.remove("is-now")
      now = playing
      if (now >= 0 && now < STEPS) for (const s of columns[now]) s.classList.add("is-now")
    })
  }

  window.BootsSteps = { build }
})()
