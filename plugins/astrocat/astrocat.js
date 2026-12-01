/*
 * Astrocat's sky: the galaxy, the particles, the planets and the emitter, seen
 * through the same camera the DSP listens with (design §5), so a particle is drawn
 * where it is heard.
 *
 *   space (2D canvas)   stars, nebula and the galaxy's white dots: drawn once per resize
 *   live (WebGL2)       particles with tails, planets, orbits, emitter: additive, with
 *                       bloom; redrawn only when a buffer or a param changes
 *   live (2D fallback)  the same scene without bloom, if the host gives no WebGL2
 *
 * Nothing animates on its own: every frame is asked for by a buffer (the DSP sends
 * them while voices sound or the transport plays) or a param change, through
 * NXS.frame. In silence the buffers stop changing and the sky stands still.
 *
 * Pure pieces (the camera, the planets' places) are on `Astrocat` for node tests.
 */
;(() => {
  "use strict"

  // ---------- The camera: must match crates' sky.rs `Listener` ----------

  const EYE = [0, 0.9, 2.6]
  const HALF_VIEW = (30 * Math.PI) / 180
  const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
  const norm = (a) => {
    const l = Math.hypot(a[0], a[1], a[2])
    return [a[0] / l, a[1] / l, a[2] / l]
  }
  const FORWARD = norm([-EYE[0], -EYE[1], -EYE[2]])
  // forward × up(0, 1, 0) = (−f_z, 0, f_x), as in the DSP.
  const RIGHT = norm([-FORWARD[2], 0, FORWARD[0]])
  // right × forward: the camera's own up.
  const UP = [
    RIGHT[1] * FORWARD[2] - RIGHT[2] * FORWARD[1],
    RIGHT[2] * FORWARD[0] - RIGHT[0] * FORWARD[2],
    RIGHT[0] * FORWARD[1] - RIGHT[1] * FORWARD[0],
  ]

  /** Camera coordinates of a world point: [right, up, depth]. */
  function view(p) {
    const rel = sub(p, EYE)
    return [dot(rel, RIGHT), dot(rel, UP), dot(rel, FORWARD)]
  }

  /** The pan the DSP gives a particle at `p` (sky.rs `Listener::hear`). */
  function pan(p) {
    const [cx, , cz] = view(p)
    return Math.max(-1, Math.min(1, cx / Math.sqrt(cx * cx + cz * cz + 1e-12) / Math.sin(HALF_VIEW)))
  }

  /** Screen position (CSS px) and the scale at that depth, or null behind the eye. */
  function project(p, width, height) {
    const [cx, cy, cz] = view(p)
    if (cz < 0.05) return null
    const focal = width / 2 / Math.tan(HALF_VIEW)
    const k = focal / cz
    return { x: width / 2 + cx * k, y: height / 2 - cy * k, k }
  }

  /** `project` for the hot loop (particles and tails): no allocation. Writes the
   *  screen position and scale into `out` and returns false behind the eye. */
  function projectInto(x, y, z, width, height, out) {
    const rx = x - EYE[0]
    const ry = y - EYE[1]
    const rz = z - EYE[2]
    const cz = rx * FORWARD[0] + ry * FORWARD[1] + rz * FORWARD[2]
    if (cz < 0.05) return false
    const cx = rx * RIGHT[0] + ry * RIGHT[1] + rz * RIGHT[2]
    const cy = rx * UP[0] + ry * UP[1] + rz * UP[2]
    const k = width / 2 / Math.tan(HALF_VIEW) / cz
    out.x = width / 2 + cx * k
    out.y = height / 2 - cy * k
    out.k = k
    return true
  }

  /** The world point under screen position (x, y) on the plane at `height`. */
  function unproject(x, y, width, height, planeHeight) {
    const focal = width / 2 / Math.tan(HALF_VIEW)
    const a = (x - width / 2) / focal
    const b = -(y - height / 2) / focal
    const d = [0, 1, 2].map((i) => FORWARD[i] + RIGHT[i] * a + UP[i] * b)
    if (Math.abs(d[1]) < 1e-6) return null
    const t = (planeHeight - EYE[1]) / d[1]
    if (t <= 0) return null
    return [EYE[0] + d[0] * t, planeHeight, EYE[2] + d[2] * t]
  }

  /** Where a planet with these params stands at song position 0 (sky.rs `place`). */
  function place(orbit, angleDegrees, height) {
    const a = (angleDegrees * Math.PI) / 180
    return [orbit * Math.cos(a), height, -orbit * Math.sin(a)]
  }

  // ---------- Colours ----------

  // One colour per voice, round the nebula: magenta, cyan, gold, violet, mint, coral,
  // sky, lilac.
  const VOICE_COLOURS = [
    [1.0, 0.44, 0.85], [0.44, 0.94, 1.0], [1.0, 0.84, 0.45], [0.66, 0.52, 1.0],
    [0.5, 1.0, 0.78], [1.0, 0.55, 0.45], [0.55, 0.72, 1.0], [0.92, 0.75, 1.0],
  ]
  // Planet types: Off, Level, Tune, Wave, Pulse, Detune, Grit, Black Hole, Cutoff
  // (green), Resonance (red).
  const TYPE_COLOURS = [
    [0.4, 0.4, 0.5], [1.0, 0.92, 0.7], [0.44, 0.94, 1.0], [1.0, 0.44, 0.85],
    [1.0, 0.62, 0.3], [0.7, 0.55, 1.0], [0.95, 0.8, 0.5], [0.75, 0.55, 1.0],
    [0.45, 1.0, 0.55], [1.0, 0.4, 0.45],
  ]
  const css = ([r, g, b]) => `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)})`

  // ---------- A seeded random, for the static sky ----------

  function random(seed) {
    let s = seed >>> 0
    return () => {
      s = (s + 0x6d2b79f5) >>> 0
      let t = Math.imul(s ^ (s >>> 15), 1 | s)
      t ^= t + Math.imul(t ^ (t >>> 7), 61 | t)
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296
    }
  }

  /** The galaxy's white dots: two spiral arms and a bulge in the orbital plane. */
  function galaxy() {
    const r = random(7)
    const dots = []
    for (let i = 0; i < 1500; i++) {
      const arm = i % 2
      const t = Math.pow(r(), 0.7)
      const radius = 0.08 + t * 1.75
      const angle = arm * Math.PI + Math.log(radius / 0.08) * 1.9 + (r() - 0.5) * (0.55 + 0.4 * t)
      const scatter = (r() - 0.5) * 0.12 * t
      dots.push({
        p: [radius * Math.cos(angle) + scatter, (r() - 0.5) * 0.035, -radius * Math.sin(angle) + scatter],
        b: (1 - t * 0.75) * (0.35 + 0.65 * r()),
      })
    }
    for (let i = 0; i < 260; i++) {
      const radius = Math.pow(r(), 2) * 0.28
      const angle = r() * Math.PI * 2
      dots.push({ p: [radius * Math.cos(angle), (r() - 0.5) * 0.08, radius * Math.sin(angle)], b: 0.6 + 0.4 * r() })
    }
    return dots
  }

  function drawSpace(canvas, width, height, scale) {
    const ctx = canvas.getContext("2d")
    canvas.width = Math.round(width * scale)
    canvas.height = Math.round(height * scale)
    ctx.setTransform(scale, 0, 0, scale, 0, 0)
    ctx.clearRect(0, 0, width, height)
    // Nebula clouds.
    for (const [x, y, rad, colour, alpha] of [
      [0.18, 0.2, 0.55, "255 111 216", 0.16],
      [0.86, 0.78, 0.5, "111 240 255", 0.12],
      [0.62, 0.15, 0.35, "150 110 255", 0.1],
    ]) {
      const g = ctx.createRadialGradient(x * width, y * height, 0, x * width, y * height, rad * width)
      g.addColorStop(0, `rgb(${colour} / ${alpha})`)
      g.addColorStop(1, `rgb(${colour} / 0)`)
      ctx.fillStyle = g
      ctx.fillRect(0, 0, width, height)
    }
    // Far stars, fixed to the screen.
    const r = random(11)
    for (let i = 0; i < 220; i++) {
      const x = r() * width
      const y = r() * height
      const b = Math.pow(r(), 3)
      ctx.fillStyle = `rgb(255 255 255 / ${0.15 + 0.6 * b})`
      ctx.fillRect(x, y, 0.6 + b * 1.2, 0.6 + b * 1.2)
    }
    // The galaxy, through the camera.
    ctx.globalCompositeOperation = "lighter"
    for (const { p, b } of galaxy()) {
      const s = project(p, width, height)
      if (!s) continue
      const size = Math.max(0.5, Math.min(2.2, 0.0045 * s.k))
      ctx.fillStyle = `rgb(235 232 255 / ${0.12 + 0.5 * b})`
      ctx.fillRect(s.x - size / 2, s.y - size / 2, size, size)
    }
    const core = project([0, 0, 0], width, height)
    const g = ctx.createRadialGradient(core.x, core.y, 0, core.x, core.y, 46)
    g.addColorStop(0, "rgb(255 230 250 / 0.28)")
    g.addColorStop(1, "rgb(255 230 250 / 0)")
    ctx.fillStyle = g
    ctx.fillRect(core.x - 50, core.y - 50, 100, 100)
    ctx.globalCompositeOperation = "source-over"
  }

  // ---------- The scene: sprites and lines in CSS px ----------
  //
  // sprite: x, y, size (diameter, px), r, g, b, a, kind (0 soft star, 1 ring, 2 disc)
  // line:   x0, y0, x1, y1, r, g, b, a

  const SPRITE_FLOATS = 8
  const LINE_FLOATS = 8
  // Particles, planets and the emitter, plus two dots per tail step (tails are dots,
  // not lines: a 1 px line nearly vanishes at Studio's half size).
  const MAX_SPRITES = 384 + 64 + 384 * 2 * 8
  const MAX_LINES = 5 * 64 + 64

  function makeScene() {
    return {
      sprites: new Float32Array(MAX_SPRITES * SPRITE_FLOATS),
      lines: new Float32Array(MAX_LINES * LINE_FLOATS),
      nSprites: 0,
      nLines: 0,
      sprite(x, y, size, colour, a, kind = 0) {
        if (this.nSprites >= MAX_SPRITES) return
        const o = this.nSprites++ * SPRITE_FLOATS
        const v = this.sprites
        v[o] = x
        v[o + 1] = y
        v[o + 2] = size
        v[o + 3] = colour[0]
        v[o + 4] = colour[1]
        v[o + 5] = colour[2]
        v[o + 6] = a
        v[o + 7] = kind
      },
      line(x0, y0, x1, y1, [r, g, b], a) {
        if (this.nLines >= MAX_LINES) return
        this.lines.set([x0, y0, x1, y1, r, g, b, a], this.nLines++ * LINE_FLOATS)
      },
      clear() {
        this.nSprites = 0
        this.nLines = 0
      },
    }
  }

  // ---------- WebGL2 renderer, with bloom ----------

  function webgl(canvas) {
    const gl = canvas.getContext("webgl2", { premultipliedAlpha: true, antialias: false, alpha: true })
    if (!gl) return null
    const compile = (vs, fs) => {
      const p = gl.createProgram()
      for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
        const s = gl.createShader(type)
        gl.shaderSource(s, "#version 300 es\nprecision highp float;\n" + src)
        gl.compileShader(s)
        if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s))
        gl.attachShader(p, s)
      }
      gl.linkProgram(p)
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p))
      return p
    }
    const sprites = compile(
      `layout(location=0) in vec2 pos; layout(location=1) in float size;
       layout(location=2) in vec4 colour; layout(location=3) in float kind;
       uniform vec2 screen; uniform float scale;
       out vec4 c; out float k;
       void main() {
         gl_Position = vec4(pos / screen * 2.0 - 1.0, 0.0, 1.0);
         gl_Position.y = -gl_Position.y;
         gl_PointSize = size * scale;
         c = colour; k = kind;
       }`,
      `in vec4 c; in float k; out vec4 o;
       void main() {
         float d = length(gl_PointCoord - 0.5) * 2.0;
         float a;
         if (k < 0.5) a = exp(-d * d * 7.0) + 0.6 * exp(-d * d * 60.0);
         else if (k < 1.5) a = exp(-pow((d - 0.78) * 9.0, 2.0));
         else a = smoothstep(1.0, 0.82, d) * (0.65 + 0.35 * (1.0 - d * d));
         a *= c.a;
         o = vec4(c.rgb * a, a);
       }`,
    )
    const lines = compile(
      `layout(location=0) in vec2 pos; layout(location=1) in vec4 colour;
       uniform vec2 screen; out vec4 c;
       void main() {
         gl_Position = vec4(pos / screen * 2.0 - 1.0, 0.0, 1.0);
         gl_Position.y = -gl_Position.y;
         c = colour;
       }`,
      `in vec4 c; out vec4 o; void main() { o = vec4(c.rgb * c.a, c.a); }`,
    )
    const quad = `layout(location=0) in vec2 pos; out vec2 uv;
      void main() { uv = pos * 0.5 + 0.5; gl_Position = vec4(pos, 0.0, 1.0); }`
    const blur = compile(
      quad,
      `in vec2 uv; uniform sampler2D tex; uniform vec2 step; out vec4 o;
       void main() {
         vec4 s = texture(tex, uv) * 0.227;
         s += (texture(tex, uv + step * 1.384) + texture(tex, uv - step * 1.384)) * 0.316;
         s += (texture(tex, uv + step * 3.231) + texture(tex, uv - step * 3.231)) * 0.070;
         o = s;
       }`,
    )
    const composite = compile(
      quad,
      `in vec2 uv; uniform sampler2D scene; uniform sampler2D glow; uniform float bloom; out vec4 o;
       void main() {
         vec4 s = texture(scene, uv) + texture(glow, uv) * bloom;
         float a = clamp(max(max(s.r, s.g), max(s.b, s.a)), 0.0, 1.0);
         o = vec4(min(s.rgb, vec3(a)), a);
       }`,
    )

    const spriteBuffer = gl.createBuffer()
    const spriteVao = gl.createVertexArray()
    gl.bindVertexArray(spriteVao)
    gl.bindBuffer(gl.ARRAY_BUFFER, spriteBuffer)
    gl.bufferData(gl.ARRAY_BUFFER, MAX_SPRITES * SPRITE_FLOATS * 4, gl.DYNAMIC_DRAW)
    const stride = SPRITE_FLOATS * 4
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, stride, 0)
    gl.enableVertexAttribArray(1)
    gl.vertexAttribPointer(1, 1, gl.FLOAT, false, stride, 8)
    gl.enableVertexAttribArray(2)
    gl.vertexAttribPointer(2, 4, gl.FLOAT, false, stride, 12)
    gl.enableVertexAttribArray(3)
    gl.vertexAttribPointer(3, 1, gl.FLOAT, false, stride, 28)

    // Lines: each scene line becomes two vertices (x, y, r, g, b, a).
    const lineData = new Float32Array(MAX_LINES * 12)
    const lineBuffer = gl.createBuffer()
    const lineVao = gl.createVertexArray()
    gl.bindVertexArray(lineVao)
    gl.bindBuffer(gl.ARRAY_BUFFER, lineBuffer)
    gl.bufferData(gl.ARRAY_BUFFER, lineData.byteLength, gl.DYNAMIC_DRAW)
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 24, 0)
    gl.enableVertexAttribArray(1)
    gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 24, 8)

    const quadBuffer = gl.createBuffer()
    const quadVao = gl.createVertexArray()
    gl.bindVertexArray(quadVao)
    gl.bindBuffer(gl.ARRAY_BUFFER, quadBuffer)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
    gl.bindVertexArray(null)

    const target = (w, h) => {
      const tex = gl.createTexture()
      gl.bindTexture(gl.TEXTURE_2D, tex)
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
      for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) {
        gl.texParameteri(gl.TEXTURE_2D, k, v)
      }
      const fbo = gl.createFramebuffer()
      gl.bindFramebuffer(gl.FRAMEBUFFER, fbo)
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0)
      return { tex, fbo, w, h }
    }
    let targets = null
    let size = { w: 0, h: 0, cssW: 1, cssH: 1, scale: 1 }

    function resize(cssW, cssH, scale) {
      const w = Math.max(1, Math.round(cssW * scale))
      const h = Math.max(1, Math.round(cssH * scale))
      canvas.width = w
      canvas.height = h
      if (targets) for (const t of Object.values(targets)) {
        gl.deleteTexture(t.tex)
        gl.deleteFramebuffer(t.fbo)
      }
      const bw = Math.max(1, Math.round(w / 4))
      const bh = Math.max(1, Math.round(h / 4))
      targets = { scene: target(w, h), a: target(bw, bh), b: target(bw, bh) }
      size = { w, h, cssW, cssH, scale }
    }

    function draw(scene) {
      const { w, h, cssW, cssH, scale } = size
      if (!targets) return
      gl.disable(gl.DEPTH_TEST)
      gl.enable(gl.BLEND)
      gl.blendFunc(gl.ONE, gl.ONE)

      // The scene, additively.
      gl.bindFramebuffer(gl.FRAMEBUFFER, targets.scene.fbo)
      gl.viewport(0, 0, w, h)
      gl.clearColor(0, 0, 0, 0)
      gl.clear(gl.COLOR_BUFFER_BIT)
      if (scene.nLines) {
        for (let i = 0; i < scene.nLines; i++) {
          const s = i * LINE_FLOATS
          const d = i * 12
          const l = scene.lines
          lineData[d] = l[s]
          lineData[d + 1] = l[s + 1]
          lineData[d + 6] = l[s + 2]
          lineData[d + 7] = l[s + 3]
          for (let k = 0; k < 4; k++) {
            lineData[d + 2 + k] = l[s + 4 + k]
            lineData[d + 8 + k] = l[s + 4 + k]
          }
        }
        gl.useProgram(lines)
        gl.uniform2f(gl.getUniformLocation(lines, "screen"), cssW, cssH)
        gl.bindVertexArray(lineVao)
        gl.bindBuffer(gl.ARRAY_BUFFER, lineBuffer)
        gl.bufferSubData(gl.ARRAY_BUFFER, 0, lineData, 0, scene.nLines * 12)
        gl.drawArrays(gl.LINES, 0, scene.nLines * 2)
      }
      if (scene.nSprites) {
        gl.useProgram(sprites)
        gl.uniform2f(gl.getUniformLocation(sprites, "screen"), cssW, cssH)
        gl.uniform1f(gl.getUniformLocation(sprites, "scale"), scale)
        gl.bindVertexArray(spriteVao)
        gl.bindBuffer(gl.ARRAY_BUFFER, spriteBuffer)
        gl.bufferSubData(gl.ARRAY_BUFFER, 0, scene.sprites, 0, scene.nSprites * SPRITE_FLOATS)
        gl.drawArrays(gl.POINTS, 0, scene.nSprites)
      }

      // Bloom: a quarter-size copy, blurred twice each way.
      gl.disable(gl.BLEND)
      gl.bindVertexArray(quadVao)
      gl.useProgram(blur)
      const pass = (from, to, dx, dy) => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, to.fbo)
        gl.viewport(0, 0, to.w, to.h)
        gl.activeTexture(gl.TEXTURE0)
        gl.bindTexture(gl.TEXTURE_2D, from.tex)
        gl.uniform1i(gl.getUniformLocation(blur, "tex"), 0)
        gl.uniform2f(gl.getUniformLocation(blur, "step"), dx / to.w, dy / to.h)
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
      }
      pass(targets.scene, targets.a, 0.5, 0)
      pass(targets.a, targets.b, 0, 1)
      pass(targets.b, targets.a, 1, 0)
      pass(targets.a, targets.b, 0, 2)

      gl.bindFramebuffer(gl.FRAMEBUFFER, null)
      gl.viewport(0, 0, w, h)
      gl.useProgram(composite)
      gl.activeTexture(gl.TEXTURE0)
      gl.bindTexture(gl.TEXTURE_2D, targets.scene.tex)
      gl.uniform1i(gl.getUniformLocation(composite, "scene"), 0)
      gl.activeTexture(gl.TEXTURE1)
      gl.bindTexture(gl.TEXTURE_2D, targets.b.tex)
      gl.uniform1i(gl.getUniformLocation(composite, "glow"), 1)
      gl.uniform1f(gl.getUniformLocation(composite, "bloom"), 1.6)
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
      gl.bindVertexArray(null)
    }

    return { kind: "webgl2", resize, draw }
  }

  // ---------- 2D fallback: the same scene, no bloom ----------

  function canvas2d(canvas) {
    const ctx = canvas.getContext("2d")
    // The soft star of the WebGL shader, as a small image per colour.
    const glows = new Map()
    function glowFor(r, g, b) {
      const key = `${r},${g},${b}`
      let image = glows.get(key)
      if (image) return image
      image = document.createElement("canvas")
      image.width = image.height = 32
      const c = image.getContext("2d")
      const data = c.createImageData(32, 32)
      for (let y = 0; y < 32; y++) {
        for (let x = 0; x < 32; x++) {
          const d = Math.hypot(x - 15.5, y - 15.5) / 16
          const a = Math.min(1, Math.exp(-d * d * 7) + 0.6 * Math.exp(-d * d * 60))
          const o = (y * 32 + x) * 4
          data.data[o] = r * 255
          data.data[o + 1] = g * 255
          data.data[o + 2] = b * 255
          data.data[o + 3] = a * 255
        }
      }
      c.putImageData(data, 0, 0)
      glows.set(key, image)
      return image
    }
    let size = { cssW: 1, cssH: 1, scale: 1 }
    function resize(cssW, cssH, scale) {
      canvas.width = Math.round(cssW * scale)
      canvas.height = Math.round(cssH * scale)
      size = { cssW, cssH, scale }
    }
    function draw(scene) {
      ctx.setTransform(size.scale, 0, 0, size.scale, 0, 0)
      ctx.clearRect(0, 0, size.cssW, size.cssH)
      ctx.globalCompositeOperation = "lighter"
      const l = scene.lines
      for (let i = 0; i < scene.nLines; i++) {
        const s = i * LINE_FLOATS
        ctx.strokeStyle = `rgb(${l[s + 4] * 255} ${l[s + 5] * 255} ${l[s + 6] * 255} / ${l[s + 7]})`
        ctx.beginPath()
        ctx.moveTo(l[s], l[s + 1])
        ctx.lineTo(l[s + 2], l[s + 3])
        ctx.stroke()
      }
      const p = scene.sprites
      for (let i = 0; i < scene.nSprites; i++) {
        const s = i * SPRITE_FLOATS
        const rad = p[s + 2] / 2
        const rgb = () => `${p[s + 3] * 255} ${p[s + 4] * 255} ${p[s + 5] * 255}`
        const a = Math.min(1, p[s + 6])
        const kind = p[s + 7]
        if (kind > 0.5 && kind < 1.5) {
          // A ring (the black hole, the selected planet).
          ctx.strokeStyle = `rgb(${rgb()} / ${a})`
          ctx.lineWidth = Math.max(1.5, rad * 0.18)
          ctx.beginPath()
          ctx.arc(p[s], p[s + 1], rad * 0.78, 0, Math.PI * 2)
          ctx.stroke()
        } else if (kind > 1.5) {
          // A planet's disc.
          ctx.fillStyle = `rgb(${rgb()} / ${a})`
          ctx.beginPath()
          ctx.arc(p[s], p[s + 1], rad, 0, Math.PI * 2)
          ctx.fill()
        } else {
          // A soft glow, stamped from a sprite drawn once per colour.
          ctx.globalAlpha = a
          ctx.drawImage(glowFor(p[s + 3], p[s + 4], p[s + 5]), p[s] - rad, p[s + 1] - rad, rad * 2, rad * 2)
          ctx.globalAlpha = 1
        }
      }
      ctx.globalCompositeOperation = "source-over"
    }
    return { kind: "2d", resize, draw }
  }

  // ---------- The page ----------

  const TAIL = 8
  const PLANET_BASE = 30
  const PLANET_PARAMS = 9

  function start() {
    const sky = document.getElementById("sky")
    const space = document.getElementById("space")
    const count = document.getElementById("count")
    let renderer = null
    let live = document.getElementById("live")
    try {
      renderer = webgl(live)
    } catch (error) {
      console.warn("astrocat: WebGL2 failed, drawing in 2D", error)
      // A canvas that gave out a WebGL context can't give a 2D one: use a fresh one.
      const fresh = live.cloneNode(false)
      live.replaceWith(fresh)
      live = fresh
    }
    if (!renderer) renderer = canvas2d(live)
    sky.dataset.renderer = renderer.kind

    const p = (id) => NXS.param(id)
    const planetParam = (i, k) => p(PLANET_BASE + PLANET_PARAMS * i + k)

    // What the DSP last sent.
    const particles = new Float32Array(384 * 4)
    const planets = new Float32Array(5 * 4)
    let planetsKnown = false
    // Tails: the last TAIL places of each slot, newest first, and how many are valid.
    const tails = new Float32Array(384 * TAIL * 3)
    const tailLength = new Uint8Array(384)
    const tailSign = new Int8Array(384)
    let frameNumber = 0

    let width = 1
    let height = 1
    new ResizeObserver(() => {
      width = sky.clientWidth
      height = sky.clientHeight
      const scale = Math.min(2, window.devicePixelRatio || 1)
      drawSpace(space, width, height, scale)
      renderer.resize(width, height, scale)
      NXS.frame(draw)
    }).observe(sky)

    NXS.onBuffer("particles", (data) => {
      for (let slot = 0; slot < 384; slot++) {
        const o = slot * 4
        const w = data[o + 3]
        const sign = w > 0 ? 1 : w < 0 ? -1 : 0
        const t = slot * TAIL * 3
        if (sign === 0) {
          tailLength[slot] = 0
        } else if (sign !== tailSign[slot] || tailLength[slot] === 0) {
          // A new particle in this slot: its tail starts here.
          tails[t] = data[o]
          tails[t + 1] = data[o + 1]
          tails[t + 2] = data[o + 2]
          tailLength[slot] = 1
        } else {
          tails.copyWithin(t + 3, t, t + (TAIL - 1) * 3)
          tails[t] = data[o]
          tails[t + 1] = data[o + 1]
          tails[t + 2] = data[o + 2]
          tailLength[slot] = Math.min(TAIL, tailLength[slot] + 1)
        }
        tailSign[slot] = sign
      }
      particles.set(data)
      NXS.frame(draw)
    })
    NXS.onBuffer("planets", (data) => {
      planets.set(data)
      planetsKnown = true
      NXS.frame(draw)
    })

    // Where planet i is drawn: the DSP's place (it orbits), or, while it is dragged
    // or before the DSP has spoken, its params' place.
    let dragging = null
    const planetPlace = (i) => {
      if (dragging?.planet === i || !planetsKnown) {
        const turned = dragging?.planet === i ? dragging.offset : 0
        return place(planetParam(i, 6).plain, planetParam(i, 7).plain + turned, planetParam(i, 8).plain)
      }
      return [planets[i * 4], planets[i * 4 + 1], planets[i * 4 + 2]]
    }
    const planetType = (i) => Math.round(planetParam(i, 0).plain)

    const scene = makeScene()
    const here = { x: 0, y: 0, k: 1 }
    const there = { x: 0, y: 0, k: 1 }
    let shownPlanets = []
    let shownCount = -1
    let selected = 0

    function draw() {
      frameNumber++
      scene.clear()
      const W = width
      const H = height

      // Planets: orbit, reach halo, body, glow.
      shownPlanets = []
      for (let i = 0; i < 5; i++) {
        const type = planetType(i)
        if (type === 0) continue
        const colour = TYPE_COLOURS[type]
        const orbit = planetParam(i, 6).plain
        const h = planetParam(i, 8).plain
        let last = null
        for (let k = 0; k <= 64; k++) {
          const a = (k / 64) * Math.PI * 2
          const s = project([orbit * Math.cos(a), h, orbit * Math.sin(a)], W, H)
          if (s && last) scene.line(last.x, last.y, s.x, s.y, colour, i === selected ? 0.16 : 0.07)
          last = s
        }
        const at = planetPlace(i)
        const s = project(at, W, H)
        if (!s) continue
        const glow = planetsKnown ? planets[i * 4 + 3] : 0
        const reach = planetParam(i, 2).plain * s.k * 2
        scene.sprite(s.x, s.y, reach, colour, 0.05 + 0.22 * glow)
        const body = (0.07 + 0.05 * Math.abs(planetParam(i, 1).plain)) * s.k
        if (type === 7) {
          scene.sprite(s.x, s.y, body * 2.4, colour, 0.9 + glow, 1)
        } else {
          scene.sprite(s.x, s.y, body * 2.6, colour, 0.35 + 0.6 * glow)
          scene.sprite(s.x, s.y, body, colour, 1, 2)
        }
        if (i === selected) scene.sprite(s.x, s.y, body * 3.4, [1, 1, 1], 0.5, 1)
        shownPlanets.push({ i, x: s.x, y: s.y, r: Math.max(10, body * 1.3) })
      }

      // The emitter, and the shell it launches from.
      const e = project([0, 0, 0], W, H)
      const radius = p(15).plain
      const tilt = (p(14).plain * Math.PI) / 180
      const aim = [0, Math.cos(tilt), Math.sin(tilt)]
      const across = norm([0, aim[2], -aim[1]])
      const across2 = [aim[1] * across[2] - aim[2] * across[1], aim[2] * across[0] - aim[0] * across[2], aim[0] * across[1] - aim[1] * across[0]]
      let last = null
      for (let k = 0; k <= 48 && radius > 0.02; k++) {
        const a = (k / 48) * Math.PI * 2
        const q = [0, 1, 2].map((j) => radius * (across[j] * Math.cos(a) + across2[j] * Math.sin(a)))
        const s = project(q, W, H)
        if (s && last) scene.line(last.x, last.y, s.x, s.y, [1, 0.7, 0.95], 0.12)
        last = s
      }
      scene.sprite(e.x, e.y, 30, [1, 0.6, 0.9], 0.55)
      scene.sprite(e.x, e.y, 9, [1, 0.95, 1], 1)

      // Particles and their tails. A particle twinkles a little each time the DSP
      // moves it: shimmer only while voices sound.
      // The 2D fallback stamps every dot itself: shorter tails, one dot per step.
      const tailSteps = renderer.kind === "2d" ? 5 : TAIL
      const firstDot = renderer.kind === "2d" ? 1 : 0.5
      let alive = 0
      const s = here
      const q = there
      for (let slot = 0; slot < 384; slot++) {
        const o = slot * 4
        const w = Math.abs(particles[o + 3])
        if (w === 0) continue
        alive++
        const colour = VOICE_COLOURS[(slot / 48) | 0]
        if (!projectInto(particles[o], particles[o + 1], particles[o + 2], W, H, s)) continue
        const level = Math.min(1, w)
        const twinkle = 0.82 + 0.18 * Math.sin(slot * 12.9898 + frameNumber * 2.4)
        const size = Math.max(3, Math.min(26, (0.035 + 0.05 * level) * s.k))
        scene.sprite(s.x, s.y, size, colour, (0.35 + 0.65 * level) * twinkle)
        // The tail: two shrinking, fading dots per step back along the path.
        const t = slot * TAIL * 3
        let px = s.x
        let py = s.y
        for (let k = 1; k < Math.min(tailLength[slot], tailSteps); k++) {
          if (!projectInto(tails[t + k * 3], tails[t + k * 3 + 1], tails[t + k * 3 + 2], W, H, q)) break
          for (let f = firstDot; f <= 1; f += 0.5) {
            const age = (k - 1 + f) / TAIL
            scene.sprite(px + (q.x - px) * f, py + (q.y - py) * f, size * (0.75 - 0.45 * age), colour, 0.5 * level * (1 - age))
          }
          px = q.x
          py = q.y
        }
      }
      renderer.draw(scene)

      if (alive !== shownCount) {
        shownCount = alive
        count.textContent = `${alive} / 384`
      }
    }

    // Redraw on the params the picture shows.
    const watched = [14, 15]
    for (let i = 0; i < 5; i++) for (let k = 0; k < PLANET_PARAMS; k++) watched.push(PLANET_BASE + PLANET_PARAMS * i + k)
    for (const id of watched) p(id).onChange(() => NXS.frame(draw))

    // ---------- Dragging planets ----------

    const planetTabs = () => [...document.querySelectorAll("#planets .nxs-tabs button")]
    function select(i) {
      selected = i
      planetTabs()[i]?.click()
      NXS.frame(draw)
    }
    planetTabs().forEach((button, i) => button.addEventListener("click", () => {
      selected = i
      NXS.frame(draw)
    }))

    live.addEventListener("pointerdown", (event) => {
      const box = live.getBoundingClientRect()
      const x = ((event.clientX - box.left) / box.width) * width
      const y = ((event.clientY - box.top) / box.height) * height
      const hit = shownPlanets.find((q) => Math.hypot(q.x - x, q.y - y) <= q.r + 6)
      if (!hit) return
      const i = hit.i
      select(i)
      // The planet may be part way round its orbit: keep that turn while dragging.
      const now = planetPlace(i)
      const turnedTo = (Math.atan2(-now[2], now[0]) * 180) / Math.PI
      const offset = planetsKnown ? turnedTo - planetParam(i, 7).plain : 0
      dragging = { planet: i, offset, startY: y, height: planetParam(i, 8).plain, lifting: event.shiftKey }
      for (const k of [6, 7, 8]) planetParam(i, k).begin()
      live.setPointerCapture(event.pointerId)
      live.classList.add("is-dragging")
      event.preventDefault()
    })
    live.addEventListener("pointermove", (event) => {
      if (!dragging) return
      const box = live.getBoundingClientRect()
      const x = ((event.clientX - box.left) / box.width) * width
      const y = ((event.clientY - box.top) / box.height) * height
      const i = dragging.planet
      const set = (k, plain) => {
        const param = planetParam(i, k)
        param.set(NXS.toNormalized(param.spec, Math.min(param.spec.max, Math.max(param.spec.min, plain))))
      }
      if (dragging.lifting || event.shiftKey) {
        set(8, dragging.height - (y - dragging.startY) * 0.006)
        return
      }
      const hitPoint = unproject(x, y, width, height, planetParam(i, 8).plain)
      if (!hitPoint) return
      const orbit = Math.hypot(hitPoint[0], hitPoint[2])
      let angle = (Math.atan2(-hitPoint[2], hitPoint[0]) * 180) / Math.PI - dragging.offset
      angle = ((((angle + 180) % 360) + 360) % 360) - 180
      set(6, orbit)
      set(7, angle)
    })
    const stop = () => {
      if (!dragging) return
      for (const k of [6, 7, 8]) planetParam(dragging.planet, k).end()
      dragging = null
      live.classList.remove("is-dragging")
      NXS.frame(draw)
    }
    live.addEventListener("pointerup", stop)
    live.addEventListener("pointercancel", stop)

    // ---------- Planet panes: the type's colour ----------

    document.querySelectorAll(".planet-pane").forEach((pane) => {
      const i = Number(pane.dataset.planet)
      const swatch = pane.querySelector(".swatch")
      const paint = () => (swatch.style.color = css(TYPE_COLOURS[planetType(i)]))
      planetParam(i, 0).onChange(() => NXS.frame(paint))
      paint()
    })

    // ---------- Count or Rate, by Mode (one cell, nothing jumps) ----------

    const [countKnob, rateKnob] = document.getElementById("amount").children
    const showAmount = () => {
      const stream = Math.round(p(4).plain) === 1
      countKnob.classList.toggle("is-away", stream)
      rateKnob.classList.toggle("is-away", !stream)
    }
    p(4).onChange(() => NXS.frame(showAmount))
    showAmount()

    // ---------- Presets ----------
    // A pick in the menu arms `picking` for two seconds; the Preset param's own change
    // then applies the preset, one set() per param. Changes from elsewhere (undo,
    // automation) only change the name shown.
    const presetParam = p(101)
    const presetMenu = document.querySelector('[data-nxs-menu="101"]')
    let picking = -Infinity
    let shown = Math.round(presetParam.plain)
    for (const type of ["pointerdown", "keydown"]) {
      presetMenu.addEventListener(type, () => (picking = performance.now()), true)
    }
    presetParam.onChange((param) => {
      const index = Math.round(param.plain)
      if (index === shown) return
      shown = index
      if (performance.now() - picking > 2000) return
      picking = -Infinity
      const preset = NXS.plugin.presets[index]
      if (!preset) return
      for (const spec of NXS.plugin.params) {
        if (spec.name === "Preset") continue
        const value = preset.values[spec.name] ?? spec.default
        NXS.param(spec.id).set(NXS.toNormalized(spec, value))
      }
    })

    NXS.frame(draw)
  }

  window.Astrocat = { start, view, pan, project, unproject, place, galaxy, EYE, HALF_VIEW }
})()
