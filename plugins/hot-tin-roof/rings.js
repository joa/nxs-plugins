// Hot Tin Roof's display: the four lanes as rings, inside out Kick, Snare, Metal,
// Blip. Each ring holds its lane's steps as dots, starting at the top and running
// clockwise, so loops of different lengths turn at their own speed:
//
//   rest  · dim dot        hit  ● lit        accent  ⬤ bigger        ghost  ○ hollow
//   roll  a hit with a spark outside it      playhead: a halo on the step playing
//   a roll firing: an arc that fills hit by hit, leading into its step
//
// Fed by the DSP buffer "lanes" ([playing, bar], then per lane [playhead, steps,
// light, roll progress, 32 step codes]; see src/lib.rs). Drawn in frames: a buffer
// only stores what changed and queues one draw (the kit already drops a buffer equal
// to the last one, so in silence nothing runs).
;(() => {
  "use strict"

  const HEADER = 2
  const LANE = 36
  const COLORS = ["--htr-kick", "--htr-snare", "--htr-metal", "--htr-blip"]
  const RADII = [0.34, 0.5, 0.66, 0.82] // of the canvas half-size

  function start(canvas) {
    const g = canvas.getContext("2d")
    const size = canvas.width
    const centre = size / 2
    const css = getComputedStyle(document.body)
    const colors = COLORS.map((name) => css.getPropertyValue(name).trim() || "#fff")
    let data = null

    NXS.onBuffer("lanes", (next) => {
      data = next
      NXS.frame(draw)
    })
    NXS.frame(draw)

    function draw() {
      g.clearRect(0, 0, size, size)
      for (let lane = 0; lane < 4; lane++) drawLane(lane)
      drawCentre()
    }

    function drawLane(lane) {
      const at = HEADER + lane * LANE
      const playing = data ? data[0] > 0 : false
      const playhead = data ? data[at] : -1
      const steps = data ? Math.max(1, Math.round(data[at + 1])) : 16
      const light = data ? data[at + 2] : 0
      const roll = data ? data[at + 3] : 0
      const r = RADII[lane] * centre
      const color = colors[lane]

      // The ring itself: a faint track, brighter while the lane hits.
      g.lineWidth = 2
      g.strokeStyle = color
      g.globalAlpha = 0.12 + 0.35 * light
      g.beginPath()
      g.arc(centre, centre, r, 0, Math.PI * 2)
      g.stroke()
      g.globalAlpha = 1

      const angle = (i) => -Math.PI / 2 + (i / steps) * Math.PI * 2
      const dot = Math.min(9, (Math.PI * r) / steps - 1.5)
      for (let i = 0; i < steps; i++) {
        const code = data ? data[at + 4 + i] : 0
        const kind = code % 4
        const rolls = code >= 4
        const a = angle(i)
        const x = centre + r * Math.cos(a)
        const y = centre + r * Math.sin(a)
        const now = playing && i === playhead
        if (now) {
          g.fillStyle = color
          g.globalAlpha = 0.25 + 0.5 * light
          g.beginPath()
          g.arc(x, y, dot * 1.9, 0, Math.PI * 2)
          g.fill()
          g.globalAlpha = 1
        }
        g.beginPath()
        if (kind === 0) {
          g.fillStyle = "rgba(255,255,255,0.18)"
          g.arc(x, y, Math.max(1.5, dot * 0.3), 0, Math.PI * 2)
          g.fill()
          continue
        }
        if (kind === 3) {
          g.strokeStyle = color
          g.lineWidth = 2
          g.arc(x, y, dot * 0.6, 0, Math.PI * 2)
          g.stroke()
        } else {
          g.fillStyle = color
          g.arc(x, y, kind === 2 ? dot : dot * 0.72, 0, Math.PI * 2)
          g.fill()
        }
        if (rolls) {
          // A spark outside the ring: three short strokes.
          g.strokeStyle = color
          g.lineWidth = 2
          g.beginPath()
          for (const d of [-0.18, 0, 0.18]) {
            const b = a + d / Math.max(1, steps / 8)
            g.moveTo(centre + (r + dot + 2) * Math.cos(b), centre + (r + dot + 2) * Math.sin(b))
            g.lineTo(centre + (r + dot + 8) * Math.cos(b), centre + (r + dot + 8) * Math.sin(b))
          }
          g.stroke()
        }
      }

      // A roll firing: an arc that grows towards the step it leads into.
      if (playing && roll > 0 && playhead >= 0) {
        const end = angle(playhead + 1)
        const span = (Math.PI * 2) / steps
        g.strokeStyle = "#fff"
        g.shadowColor = color
        g.shadowBlur = 12
        g.lineWidth = 4
        g.beginPath()
        g.arc(centre, centre, r, end - span * roll, end)
        g.stroke()
        g.shadowBlur = 0
      }
    }

    function drawCentre() {
      const bar = data && data[0] > 0 ? data[1] : -1
      g.fillStyle = "rgba(255,255,255,0.55)"
      g.font = `600 ${Math.round(size * 0.07)}px Bahnschrift, "Segoe UI", sans-serif`
      g.textAlign = "center"
      g.textBaseline = "middle"
      g.fillText(bar >= 0 ? String(bar + 1) : "–", centre, centre)
    }
  }

  window.HotTinRings = { start }
})()
