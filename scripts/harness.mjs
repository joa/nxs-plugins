// A minimal NXS host in Node, for automated plugin tests.
//
// It loads a packed .fmx, runs its wasm the way the host does (params written before
// every block, block sizes from 1 to 4096, audio buffers in a page added after init),
// and checks the runtime rules upload can't see:
//   - every output sample is finite,
//   - the plugin never writes to host-owned memory,
//   - memory doesn't grow while processing (it must allocate in init),
//   - custom state is only read inside onStateChanged.
//
// It can't tell you whether a plugin sounds good. Use the test host for that
// (`make host`).
//
//   import { loadPlugin } from "../../scripts/harness.mjs"
//   const plugin = await loadPlugin("dist/sine.fmx", { sampleRate: 48000 })
//   plugin.noteOn(69, 100)
//   const [left, right] = plugin.render(48000)
//
// The transport is stopped unless a test starts it. `play(position)` runs it from a
// song position in quarter notes; `setLoop(start, end)` wraps it the way a host loop
// does (the block that crosses the end is cut there, so the jump lands on a block
// boundary); `setTempo` and `seek` change it between blocks; `stop()` stops it and
// calls reset(), as the host does.
//
// The sidechain is unconnected unless a render passes one (`render(frames, input,
// inputRight, { left, right })`): then the host's region and flag are written each
// block (contract §3). While it is unconnected the region holds NaN, so a plugin that
// reads it without checking the flag faults here.

import { appendFileSync, readFileSync } from "node:fs"
import { gunzipSync } from "node:zlib"

const PAGE = 65536
// Host ranges [start, end) from the NXS memory map.
const HOST_RANGES = [
  [65536, 65792], // params 0..63
  [66048, 66108], // transport + reserved
  [69632, 73472], // params 64..1023
]
// The sidechain region: left, right and the connected flag. Checked like the others,
// but copied only when the harness changes it, so tests pay little for it.
const SIDECHAIN_REGION = [98304, 131076]
const SIDECHAIN_LEFT = 98304
const SIDECHAIN_RIGHT = 114688
const SIDECHAIN_CONNECTED = 131072

export async function loadPlugin(path, { sampleRate = 48000, tempo = 120, values = {}, state = undefined, blockSize = null } = {}) {
  const fmx = JSON.parse(readFileSync(path, "utf8"))
  const { params } = typeof fmx.metadata === "string" ? JSON.parse(fmx.metadata) : fmx.metadata
  const exposed = new Map()
  let dsp
  // Custom state as the host keeps it: a parsed JSON object, or undefined for none.
  let customState = state
  let inStateCall = false
  const stateValue = (keyPtr, keyLen) => {
    if (!inStateCall) throw new Error("custom state read outside onStateChanged (§5)")
    const key = Buffer.from(dsp.memory.buffer, keyPtr, keyLen).toString("utf8")
    return customState && Object.hasOwn(customState, key) ? customState[key] : undefined
  }

  const env = {
    abort: () => {
      throw new Error("plugin called abort (a fault)")
    },
    hostExposeBuffer: (namePtr, nameLen, ptr, floatCount) => {
      const name = Buffer.from(dsp.memory.buffer, namePtr, nameLen).toString("utf8")
      exposed.set(name, { ptr, floatCount })
      return 1
    },
    getStateString: (keyPtr, keyLen, outPtr, outCap) => {
      const value = stateValue(keyPtr, keyLen)
      if (value === undefined) return -1
      const text = typeof value === "string" ? value : JSON.stringify(value)
      const bytes = Buffer.from(text, "utf8").subarray(0, Math.max(0, outCap))
      new Uint8Array(dsp.memory.buffer).set(bytes, outPtr)
      return bytes.length
    },
    getStateInt: (keyPtr, keyLen, fallback) => {
      const value = stateValue(keyPtr, keyLen)
      return typeof value === "number" ? Math.trunc(value) : fallback
    },
  }
  const callStateChanged = () => {
    if (!dsp.onStateChanged) return
    inStateCall = true
    try {
      dsp.onStateChanged()
    } finally {
      inStateCall = false
    }
  }
  const module = await WebAssembly.compile(gunzipSync(Buffer.from(fmx.wasm, "base64")))
  dsp = (await WebAssembly.instantiate(module, { env })).exports

  const plainValues = { ...values }
  const snapshot = new Map()
  // The song transport. Position is in quarter notes at the start of the next block.
  const transport = { playing: false, position: 0, loop: null }
  const samplesPerQuarter = () => (sampleRate * 60) / tempo

  // The sidechain for the next block: [left, right] slices, or null for unconnected.
  // Plugins whose memory doesn't cover the region never get one (contract §3).
  let sidechainBlock = null
  let sidechainPoisoned = false
  let sidechainSnapshot = null
  const coversSidechain = () => dsp.memory.buffer.byteLength >= SIDECHAIN_REGION[1]

  function writeSidechain() {
    if (!coversSidechain()) return
    const [start, end] = SIDECHAIN_REGION
    if (sidechainBlock) {
      const mem = new Float32Array(dsp.memory.buffer)
      mem.set(sidechainBlock[0], SIDECHAIN_LEFT / 4)
      mem.set(sidechainBlock[1], SIDECHAIN_RIGHT / 4)
      new DataView(dsp.memory.buffer).setInt32(SIDECHAIN_CONNECTED, 1, true)
      sidechainPoisoned = false
    } else if (!sidechainPoisoned) {
      new Float32Array(dsp.memory.buffer).fill(NaN, SIDECHAIN_LEFT / 4, SIDECHAIN_CONNECTED / 4)
      new DataView(dsp.memory.buffer).setInt32(SIDECHAIN_CONNECTED, 0, true)
      sidechainPoisoned = true
    } else if (sidechainSnapshot) {
      return // unchanged since the last block, which was checked
    }
    sidechainSnapshot = Buffer.from(Buffer.from(dsp.memory.buffer).subarray(start, end))
  }

  function writeHostMemory() {
    const view = new DataView(dsp.memory.buffer)
    writeSidechain()
    for (const p of params) {
      const address = p.id < 64 ? 65536 + 4 * p.id : 69632 + 4 * (p.id - 64)
      view.setFloat32(address, plainValues[p.id] ?? p.default, true)
    }
    view.setFloat64(66048, tempo, true)
    view.setFloat64(66056, transport.position, true)
    view.setFloat64(66072, samplesPerQuarter(), true)
    view.setInt32(66104, transport.playing ? 1 : 0, true)
    // Remember every host byte so we can tell whether the plugin wrote any.
    const bytes = Buffer.from(dsp.memory.buffer)
    for (const [start, end] of HOST_RANGES) {
      if (end <= bytes.length) snapshot.set(start, Buffer.from(bytes.subarray(start, end)))
    }
  }

  function checkHostMemory(when) {
    const bytes = Buffer.from(dsp.memory.buffer)
    for (const [start, end] of HOST_RANGES) {
      const before = snapshot.get(start)
      if (before) compareRange(bytes, start, end, before, when)
    }
    if (sidechainSnapshot) compareRange(bytes, ...SIDECHAIN_REGION, sidechainSnapshot, when)
  }

  function compareRange(bytes, start, end, before, when) {
    if (before.equals(bytes.subarray(start, end))) return
    for (let i = 0; i < end - start; i++) {
      if (bytes[start + i] !== before[i]) {
        throw new Error(`${when} wrote host memory at ${start + i} (NXS memory map)`)
      }
    }
  }

  writeHostMemory()
  dsp.init(sampleRate)
  checkHostMemory("init")
  if (dsp.memory.buffer.byteLength / PAGE > 1024) throw new Error("memory above 64 MiB after init")
  if (customState !== undefined) callStateChanged()
  const page = dsp.memory.grow(1) * PAGE // the host's audio page
  const pages = () => dsp.memory.buffer.byteLength / PAGE
  const pagesAfterInit = pages()
  const [inL, inR, outL, outR] = [0, 1, 2, 3].map((i) => page + i * 4 * 4096)

  // A deterministic pseudo-random block size generator, so failures reproduce.
  let seed = 1
  let fixedBlockSize = blockSize
  const nextBlockSize = () => {
    if (fixedBlockSize) return fixedBlockSize
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    return 1 + (seed % 4096)
  }

  return {
    params,
    exposed,
    /** True when the plugin takes notes (it exports noteOn). */
    instrument: typeof dsp.noteOn === "function",
    /** True for an effect (it takes audio; it may take notes too, like Whiskers). */
    effect: fmx.type === "vst_effect",

    /** Sets a param to a plain value, as the host would before the next block. */
    set(id, plain) {
      plainValues[id] = plain
    },

    noteOn(key, velocity = 100) {
      dsp.noteOn(key, velocity)
    },

    noteOff(key) {
      dsp.noteOff(key, 64)
    },

    reset() {
      dsp.reset?.()
    },

    /** Starts the transport at `position` (quarter notes). */
    play(position = transport.position) {
      transport.playing = true
      transport.position = position
    },

    /** Stops the transport and calls reset(), as the host does. */
    stop() {
      transport.playing = false
      dsp.reset?.()
    },

    /** Jumps to `position` (quarter notes) before the next block. */
    seek(position) {
      transport.position = position
    },

    /** Changes the tempo before the next block. */
    setTempo(bpm) {
      tempo = bpm
    },

    /** Loops the transport between `start` and `end` (quarter notes); null for no loop. */
    setLoop(start, end) {
      transport.loop = start === null ? null : { start, end }
    },

    /** Renders in blocks of exactly `frames` from now on; null for random sizes. */
    setBlockSize(frames) {
      fixedBlockSize = frames
    },

    /** The song position (quarter notes) where the next block starts. */
    get position() {
      return transport.position
    },

    /** Replaces the custom state, as a UI save would, and calls onStateChanged. */
    setState(value) {
      customState = value
      callStateChanged()
      if (pages() !== pagesAfterInit) throw new Error("onStateChanged grew memory (allocate in init)")
    },

    /**
     * Renders `frames` samples in random block sizes: silence in, or `input` in both
     * channels, or `input` left and `inputRight` right. `sidechain` connects the
     * sidechain for these frames: `{ left, right }` (right defaults to left), each at
     * least `frames` long and aligned with the input.
     */
    render(frames, input = null, inputRight = input, sidechain = null) {
      const scLeft = sidechain?.left ?? null
      const scRight = sidechain?.right ?? scLeft
      const left = new Float32Array(frames)
      const right = new Float32Array(frames)
      for (let pos = 0; pos < frames; ) {
        let n = Math.min(nextBlockSize(), frames - pos)
        const loop = transport.playing ? transport.loop : null
        if (loop && transport.position < loop.end) {
          // A host loop ends a block where the loop ends; the next starts at its start.
          n = Math.max(1, Math.min(n, Math.ceil((loop.end - transport.position) * samplesPerQuarter())))
        }
        sidechainBlock = scLeft ? [scLeft.subarray(pos, pos + n), scRight.subarray(pos, pos + n)] : null
        writeHostMemory()
        const mem = new Float32Array(dsp.memory.buffer) // views go stale when memory grows
        if (input) {
          mem.set(input.subarray(pos, pos + n), inL / 4)
          mem.set(inputRight.subarray(pos, pos + n), inR / 4)
        } else {
          mem.fill(0, inL / 4, inL / 4 + n)
          mem.fill(0, inR / 4, inR / 4 + n)
        }
        // Poison the outputs so a plugin that forgets to write them is caught.
        mem.fill(NaN, outL / 4, outL / 4 + n)
        mem.fill(NaN, outR / 4, outR / 4 + n)
        dsp.process(inL, inR, outL, outR, n)
        checkHostMemory("process")
        if (pages() !== pagesAfterInit) throw new Error("process grew memory (allocate in init)")
        const out = new Float32Array(dsp.memory.buffer)
        left.set(out.subarray(outL / 4, outL / 4 + n), pos)
        right.set(out.subarray(outR / 4, outR / 4 + n), pos)
        pos += n
        if (transport.playing) {
          transport.position += n / samplesPerQuarter()
          if (loop && transport.position >= loop.end) transport.position = loop.start + (transport.position - loop.end)
        }
      }
      for (let i = 0; i < frames; i++) {
        if (!Number.isFinite(left[i]) || !Number.isFinite(right[i])) {
          throw new Error(`non-finite output at sample ${i} (a fault)`)
        }
      }
      return [left, right]
    },

    /** The current contents of a buffer the DSP exposed to the UI. */
    buffer(name) {
      const { ptr, floatCount } = exposed.get(name)
      return new Float32Array(dsp.memory.buffer, ptr, floatCount).slice()
    },
  }
}

// ---------- CPU budgets ----------
//
// CPU tests time the wasm against the clock, so they measure the machine as much as the
// plugin. A plugin's budgets are set on a development machine and hold there, in
// `make check`. A CI runner is a shared VM that runs 2-3× slower and varies from run to
// run, so on CI (GitHub sets CI=true) a budget only fails far past its limit, which
// still catches a real accident (allocating in process, a runaway loop). The numbers are
// always reported, in the job summary on CI.

/** True on a CI runner. */
export const ON_CI = process.env.CI === "true"
/** How far past its local budget a measurement may go on CI. */
export const CI_CPU_FACTOR = 5

/** The CPU limit that applies here: the budget itself, or CI_CPU_FACTOR × it on CI. */
export const cpuLimit = (budget) => (ON_CI ? budget * CI_CPU_FACTOR : budget)

/** Prints CPU measurements and, on CI, adds them to the job summary. */
export function reportCpu(title, lines) {
  const text = [`${title}${ON_CI ? ` (CI: limits are ${CI_CPU_FACTOR}× the budgets)` : ""}`, ...lines].join("\n")
  console.log(text)
  const summary = process.env.GITHUB_STEP_SUMMARY
  if (summary) appendFileSync(summary, `\n\`\`\`text\n${text}\n\`\`\`\n`)
}

// ---------- Measurements ----------

export const peak = (samples) => samples.reduce((max, s) => Math.max(max, Math.abs(s)), 0)

export const rms = (samples) => Math.sqrt(samples.reduce((sum, s) => sum + s * s, 0) / samples.length)

/** Frequency from rising zero crossings, interpolated between samples. */
export function frequency(samples, sampleRate) {
  const crossings = []
  for (let i = 1; i < samples.length; i++) {
    if (samples[i - 1] <= 0 && samples[i] > 0) {
      crossings.push(i - 1 + -samples[i - 1] / (samples[i] - samples[i - 1]))
    }
  }
  if (crossings.length < 2) return 0
  return ((crossings.length - 1) * sampleRate) / (crossings.at(-1) - crossings[0])
}
