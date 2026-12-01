// The club: a pixel-art scene on the display. The techno cat (pixel shades, hoop
// earrings, spiked choker, harness, platform boots) stands between two speaker
// stacks. On a kick it stomps and the floor and the speaker cones shake; on a hat the
// lasers flash amber; on a snare the strobes go fuchsia and the cat throws its arms up.
//
// It is drawn from the DSP's "club" buffer: [stomp, hat, snare, ...], each 1 on a hit,
// fading to exactly 0. Each is cut into three levels and the scene is redrawn only
// when one of them changes, so in silence nothing is drawn at all.
;(() => {
  "use strict"
  const W = 84
  const H = 32
  const FLOOR = 27 // first floor row
  const C = {
    wall: "#0b0a10",
    wallLow: "#111018",
    floor: "#15131c",
    grid: "#1d3a44",
    truss: "#3a3a44",
    lamp: "#55525f",
    cab: "#1b1a21",
    cabEdge: "#33323c",
    cone: "#0c0c10",
    coneRing: "#4a4956",
    outline: "#7a7590",
    fur: "#34313d",
    furDark: "#25232c",
    shades: "#000000",
    cyan: "#3fe6ff",
    pink: "#ff3fb8",
    amber: "#ffb02e",
    steel: "#d8dbe2",
    sole: "#8a8f9c",
    boot: "#08080a",
  }

  let ctx = null
  let last = ""

  const px = (x, y, color) => {
    ctx.fillStyle = color
    ctx.fillRect(x, y, 1, 1)
  }
  const rect = (x, y, w, h, color) => {
    ctx.fillStyle = color
    ctx.fillRect(x, y, w, h)
  }
  /** A pixel line (Bresenham), for lasers. */
  function line(x0, y0, x1, y1, color) {
    const dx = Math.abs(x1 - x0)
    const dy = -Math.abs(y1 - y0)
    const sx = x0 < x1 ? 1 : -1
    const sy = y0 < y1 ? 1 : -1
    let err = dx + dy
    for (;;) {
      px(x0, y0, color)
      if (x0 === x1 && y0 === y1) break
      const e2 = 2 * err
      if (e2 >= dy) {
        err += dy
        x0 += sx
      }
      if (e2 <= dx) {
        err += dx
        y0 += sy
      }
    }
  }

  const level = (x) => (x > 0.55 ? 2 : x > 0.12 ? 1 : 0)

  function room(stomp, hat, snare) {
    // Back wall, a little lighter towards the floor; fuchsia wash on a snare.
    rect(0, 0, W, FLOOR, C.wall)
    rect(0, 14, W, FLOOR - 14, C.wallLow)
    if (snare) {
      ctx.globalAlpha = snare === 2 ? 0.28 : 0.12
      rect(0, 0, W, FLOOR, C.pink)
      ctx.globalAlpha = 1
    }
    // Floor with a perspective grid.
    rect(0, FLOOR, W, H - FLOOR, C.floor)
    for (let x = -40; x <= W + 40; x += 12) line(42 + Math.round((x - 42) * 0.35), FLOOR, x, H - 1, C.grid)
    for (const y of [FLOOR + 2, H - 1]) rect(0, y, W, 1, C.grid)
    // The truss with its lamps; lit lamps match what is playing.
    rect(0, 1, W, 1, C.truss)
    for (const x of [12, 28, 56, 72]) rect(x - 1, 2, 3, 2, snare ? C.pink : C.lamp)
    for (const x of [36, 48]) rect(x - 1, 2, 3, 2, hat ? C.amber : C.lamp)
    // Lasers on a hat: amber fans from the two middle lamps.
    if (hat) {
      ctx.globalAlpha = hat === 2 ? 0.9 : 0.45
      for (const [x0, x1] of [[36, 4], [36, 22], [48, 62], [48, 80]]) line(x0, 4, x1, FLOOR - 1, C.amber)
      ctx.globalAlpha = 1
    }
    speakers(2, stomp)
    speakers(W - 16, stomp)
  }

  function speakers(x, stomp) {
    for (const [y, h] of [[9, 9], [18, 9]]) {
      rect(x, y, 14, h, C.cabEdge)
      rect(x + 1, y + 1, 12, h - 2, C.cab)
      // A cone: a ring that grows on a kick.
      const r = 3 + (stomp === 2 ? 1 : 0)
      const cx = x + 7
      const cy = y + Math.floor(h / 2)
      rect(cx - r, cy - r + 1, 2 * r + 1, 2 * r - 1, C.coneRing)
      rect(cx - r + 1, cy - r, 2 * r - 1, 2 * r + 1, C.coneRing)
      rect(cx - r + 1, cy - r + 2, 2 * r - 1, 2 * r - 3, C.cone)
      rect(cx - r + 2, cy - r + 1, 2 * r - 3, 2 * r - 1, C.cone)
      px(cx, cy, stomp ? C.cyan : C.coneRing)
    }
  }

  /** The cat, standing with its soles on `base` (the row below them), centred on cx. */
  function cat(cx, base, stomp, snare) {
    const drop = stomp === 2 ? 1 : 0 // a stomp squashes it down a pixel
    const top = base - 27 + drop
    // Ears: three rows of pointed triangles with pink insides.
    for (const s of [-1, 1]) {
      px(cx + s * 6, top, C.outline)
      rect(cx + (s < 0 ? -6 : 5), top + 1, 2, 1, C.outline)
      px(cx + s * 6, top + 1, C.pink)
      rect(cx + (s < 0 ? -6 : 4), top + 2, 3, 1, C.outline)
      rect(cx + (s < 0 ? -6 : 5), top + 2, 2, 1, C.pink)
    }
    const y = (row) => top + 1 + row

    rect(cx - 7, y(2), 15, 9, C.outline)
    rect(cx - 6, y(2), 13, 8, C.fur)
    // Pixel shades with a cyan glint.
    rect(cx - 7, y(4), 15, 1, C.shades)
    rect(cx - 6, y(5), 5, 2, C.shades)
    rect(cx + 2, y(5), 5, 2, C.shades)
    rect(cx - 5, y(7), 3, 1, C.shades)
    rect(cx + 3, y(7), 3, 1, C.shades)
    px(cx - 5, y(5), C.cyan)
    px(cx + 3, y(5), C.cyan)
    // Hoop earrings.
    for (const s of [-1, 1]) {
      px(cx + s * 8, y(6), C.amber)
      px(cx + s * 9, y(7), C.amber)
      px(cx + s * 8, y(8), C.amber)
    }
    // Nose.
    px(cx, y(8), C.pink)
    // Spiked choker.
    rect(cx - 5, y(10), 11, 1, C.pink)
    for (const dx of [-4, -2, 0, 2, 4]) px(cx + dx, y(11), C.steel)

    // Body with the harness: two straps crossing, a ring where they meet.
    rect(cx - 5, y(11), 1, 8, C.outline)
    rect(cx + 5, y(11), 1, 8, C.outline)
    rect(cx - 4, y(12), 9, 7, C.fur)
    for (let i = 0; i < 7; i++) {
      px(cx - 4 + Math.round((i * 8) / 6), y(12 + i), C.cyan)
      px(cx + 4 - Math.round((i * 8) / 6), y(12 + i), C.cyan)
    }
    px(cx, y(15), C.amber)

    // Arms: down at its sides, or thrown up on a snare.
    if (snare) {
      for (const s of [-1, 1]) {
        px(cx + s * 6, y(11), C.fur)
        px(cx + s * 7, y(10), C.fur)
        px(cx + s * 8, y(9), C.fur)
        px(cx + s * 8, y(8 - (snare === 2 ? 1 : 0)), C.outline)
      }
    } else {
      for (const s of [-1, 1]) rect(cx + s * 6, y(12), 1, 5, C.furDark)
    }

    // Legs, then platform boots: black uppers, tall steel soles with an amber stripe.
    rect(cx - 3, y(19), 2, 2 - drop, C.furDark)
    rect(cx + 2, y(19), 2, 2 - drop, C.furDark)
    for (const x0 of [cx - 5, cx + 1]) {
      rect(x0, y(21) - drop, 5, 2 + drop, C.boot)
      rect(x0, base - 3, 5, 3, C.sole)
      rect(x0, base - 2, 5, 1, C.amber)
    }
    // The stomp's shock: light along the floor either side of the boots.
    if (stomp) {
      const color = stomp === 2 ? C.cyan : C.grid
      rect(cx - 10, base, 4, 1, color)
      rect(cx + 7, base, 4, 1, color)
      if (stomp === 2) {
        px(cx - 8, base - 1, C.cyan)
        px(cx + 8, base - 1, C.cyan)
        rect(cx - 14, base + 1, 3, 1, C.grid)
        rect(cx + 12, base + 1, 3, 1, C.grid)
      }
    }
  }

  function draw(stomp, hat, snare) {
    room(stomp, hat, snare)
    cat(42, FLOOR + 1, stomp, snare)
  }

  function start(canvas) {
    ctx = canvas.getContext("2d")
    draw(0, 0, 0)
    last = "000"
    let levels = [0, 0, 0]
    const paint = () => draw(...levels)
    NXS.onBuffer("club", (club) => {
      const s = level(club[0])
      const h = level(club[1])
      const n = level(club[2])
      const key = `${s}${h}${n}`
      if (key === last) return
      last = key
      levels = [s, h, n]
      NXS.frame(paint)
    })
  }

  window.BootsClub = { start, draw }
})()
