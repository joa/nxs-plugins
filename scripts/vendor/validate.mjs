#!/usr/bin/env node
// Checks an .fmx file for common mistakes before upload. It covers the rules plugins break most
// often (manifest, params, imports, exports, memory and host ranges), not the whole contract, so a
// file it passes can still be rejected on upload. Upload reports every violation it finds.
//
//   node validate.mjs plugin.fmx [more.fmx ...]
//   node validate.mjs --json plugin.fmx
//
// It exits with status 1 if any file is invalid or can't be read. Needs Node 18 or later.

import { realpathSync } from "node:fs"
import { readFile } from "node:fs/promises"
import { pathToFileURL } from "node:url"
import { gunzipSync } from "node:zlib"

const VERSION = "js-1"
const MiB = 1024 * 1024
const CURVES = ["linear", "squared", "cubed", "sqrt", "cbrt", "exponential"]
const HOST_RANGES = [
  [65536, 65792],
  [66048, 66108],
  [69632, 73472],
  [98304, 131076],
]

const I32 = 0x7f
const F32 = 0x7d
const sig = (params, results = []) => ({ params, results })
const IMPORTS = {
  abort: sig([I32, I32, I32, I32]),
  hostExposeBuffer: sig([I32, I32, I32, I32], [I32]),
  getStateString: sig([I32, I32, I32, I32], [I32]),
  getStateInt: sig([I32, I32, I32], [I32]),
}
const EXPORTS = {
  init: [sig([F32])],
  process: [sig([I32, I32, I32, I32, I32])],
  getAbiVersion: [sig([], [I32])],
  getNumParams: [sig([], [I32])],
  reset: [sig([])],
  noteOn: [sig([I32, I32])],
  noteOff: [sig([I32]), sig([I32, I32])],
  __setArgumentsLength: [sig([I32])],
  onStateChanged: [sig([])],
}
const REQUIRED_EXPORTS = ["init", "process", "getAbiVersion", "getNumParams"]
const REJECTED_EXPORTS = ["pitchBend", "controlChange", "channelPressure"]

export async function loadValidator() {
  const validate = (bytes) => validateFmx(bytes)
  validate.version = VERSION
  return validate
}

export function validateFmx(bytes) {
  const violations = []
  const fail = (field, description) => violations.push({ field, description })
  const report = (extra = {}) => ({
    valid: violations.length === 0,
    violations,
    validatorVersion: VERSION,
    ...extra,
  })

  if (bytes.length > 5 * MiB) fail("", "file is larger than 5 MiB")
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) {
    fail("", "file starts with a byte-order mark")
  }

  let file
  try {
    file = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes))
  } catch (err) {
    fail("", `file is not UTF-8 JSON: ${err.message}`)
    return report()
  }
  if (!isObject(file)) {
    fail("", "file must be a JSON object")
    return report()
  }

  const { name, type } = file
  if (typeof name !== "string") fail("name", "must be a string")
  else if (name.trim() === "" || [...name].length > 255) {
    fail("name", "must be 1-255 characters and not only whitespace")
  }
  if (type !== "vst_effect" && type !== "vst_instrument") {
    fail("type", 'must be "vst_effect" or "vst_instrument"')
  }
  if ("version" in file && (typeof file.version !== "string" || file.version.length > 100)) {
    fail("version", "must be a string of at most 100 characters when present")
  }

  decodePayload(file, "html", fail)
  const wasm = decodePayload(file, "wasm", fail)
  const params = checkParams(file.metadata, fail)
  if (wasm) checkWasm(wasm, { type, params }, fail)

  return report({
    name: typeof name === "string" ? name : "",
    type: typeof type === "string" ? type : "",
    parameterCount: params?.length ?? 0,
  })
}

function decodePayload(file, key, fail) {
  const value = file[key]
  if (typeof value !== "string") {
    fail(key, "must be a string")
    return null
  }
  if (value.startsWith("data:")) {
    fail(key, "must not have a data: prefix")
    return null
  }
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(value) || value.length % 4 !== 0) {
    fail(key, "must be standard base64 on one line")
    return null
  }
  const packed = Buffer.from(value, "base64")
  if (packed[0] !== 0x1f || packed[1] !== 0x8b) {
    fail(key, "must be gzip compressed (starts with H4sI)")
    return null
  }
  try {
    return gunzipSync(packed, { maxOutputLength: 10 * MiB })
  } catch (err) {
    fail(key, err.code === "ERR_BUFFER_TOO_LARGE" ? "inflates to more than 10 MiB" : "is not valid gzip")
    return null
  }
}

function checkParams(metadata, fail) {
  if (typeof metadata === "string") {
    try {
      metadata = JSON.parse(metadata)
    } catch {
      fail("metadata", "is a string but not JSON")
      return null
    }
  }
  if (!isObject(metadata)) {
    fail("metadata", "must be an object or a JSON string of one")
    return null
  }
  const { params } = metadata
  if (!Array.isArray(params)) {
    fail("metadata.params", "must be an array")
    return null
  }
  if (params.length > 1024) fail("metadata.params", "has more than 1024 params")

  const ids = new Set()
  params.forEach((p, i) => {
    const field = `metadata.params[${i}]`
    const bad = (description) => fail(field, description)
    if (!isObject(p)) return bad("must be an object")

    if (!Number.isInteger(p.id) || p.id < 0 || p.id > 1023) bad("id must be an integer in 0-1023")
    else if (ids.has(p.id)) bad(`id ${p.id} is used twice`)
    else ids.add(p.id)

    if (typeof p.name !== "string" || p.name.trim() === "" || [...p.name].length > 64) {
      bad("name must be 1-64 characters and not only whitespace")
    }
    for (const key of ["min", "max", "default", "step"]) {
      if (typeof p[key] !== "number" || !Number.isFinite(p[key])) bad(`${key} must be a finite number`)
    }
    const numbers = [p.min, p.max, p.default, p.step].every(Number.isFinite)
    if (numbers && p.min > p.max) bad("min must not be greater than max")
    if (numbers && (p.default < p.min || p.default > p.max)) bad("default must lie in [min, max]")

    if (!CURVES.includes(p.curve)) bad(`curve must be one of ${CURVES.join(", ")}`)
    else if (p.curve === "exponential" && !(p.min > 0)) bad("an exponential curve needs min > 0")

    for (const key of ["stepped", "automatable"]) {
      if (key in p && typeof p[key] !== "boolean") bad(`${key} must be a boolean`)
    }
    const choices = p.choices ?? []
    if (!Array.isArray(choices) || choices.some((c) => typeof c !== "string")) {
      bad("choices must be an array of strings")
    } else if (choices.length > 0) {
      const count = (p.max - p.min) / p.step + 1
      if (choices.length > 1024) bad("has more than 1024 choices")
      if (!(p.step > 0)) bad("choices need step > 0")
      else if (Math.abs(count - choices.length) > 1e-9) {
        bad(`needs (max - min) / step + 1 = ${count} choices, has ${choices.length}`)
      }
    }
    if (p.stepped === true && !(p.step > 0)) bad("a stepped param needs step > 0")
  })
  return params
}

function checkWasm(bytes, { type, params }, fail) {
  const bad = (description) => fail("wasm", description)
  try {
    new WebAssembly.Module(bytes)
  } catch (err) {
    bad(`is not a valid module: ${err.message}`)
    return
  }

  let mod
  try {
    mod = parseModule(bytes)
  } catch (err) {
    bad(`could not be read: ${err.message}`)
    return
  }

  for (const imp of mod.imports) {
    const where = `import ${imp.module}.${imp.name}`
    if (imp.kind !== 0) bad(`${where}: only the env.* functions of the contract may be imported`)
    else if (imp.module !== "env" || !(imp.name in IMPORTS)) bad(`${where} is not allowed`)
    else if (!sameSig(mod.types[imp.type], IMPORTS[imp.name])) bad(`${where} has the wrong signature`)
  }

  const exports = new Map(mod.exports.map((e) => [e.name, e]))
  const funcSig = (e) => mod.types[mod.funcTypes[e.index]]
  for (const name of REQUIRED_EXPORTS) {
    if (!exports.has(name)) bad(`must export ${name}`)
  }
  for (const [name, sigs] of Object.entries(EXPORTS)) {
    const e = exports.get(name)
    if (!e) continue
    if (e.kind !== 0 || !sigs.some((s) => sameSig(funcSig(e), s))) bad(`export ${name} has the wrong signature`)
  }
  for (const name of REJECTED_EXPORTS) {
    if (exports.has(name)) bad(`export ${name} is not supported`)
  }
  if (exports.has("noteOn") !== exports.has("noteOff")) bad("export noteOn and noteOff together, or neither")
  if (type === "vst_instrument" && !exports.has("noteOn")) bad("a vst_instrument must export noteOn and noteOff")

  const memory = exports.get("memory")
  if (mod.memories.length !== 1) bad("must define exactly one memory")
  else if (!memory || memory.kind !== 2) bad("must export its memory as memory")
  else {
    const { initial, shared } = mod.memories[0]
    if (shared) bad("memory must not be shared")
    if (initial < 2 || initial > 1024) bad(`initial memory must be 2-1024 pages, is ${initial}`)
  }

  const body = (name) => {
    const e = exports.get(name)
    return e?.kind === 0 ? mod.bodies[e.index - mod.importedFuncs] : undefined
  }
  const abi = body("getAbiVersion")
  if (abi && !equalBytes(abi, [0x00, 0x41, 0x01, 0x0b])) {
    bad("getAbiVersion must be exactly i32.const 1 (build optimised)")
  }
  const numParams = body("getNumParams")
  if (numParams) {
    const n = constBody(numParams)
    const maxId = Math.max(-1, ...(params ?? []).map((p) => (Number.isInteger(p?.id) ? p.id : -1)))
    if (n === null) bad("getNumParams must be exactly i32.const N (build optimised)")
    else if (n > 1024 || n <= maxId) bad(`getNumParams returns ${n}, needs at most 1024 and more than ${maxId}`)
  }

  for (const seg of mod.data) {
    if (seg.offset === null) {
      bad("an active data segment needs a constant i32.const offset")
      continue
    }
    const end = seg.offset + seg.size
    if (mod.memories.length === 1 && end > mod.memories[0].initial * 65536) {
      bad(`a data segment at ${seg.offset}-${end - 1} lies outside the initial memory`)
    }
    const range = HOST_RANGES.find(([from, to]) => seg.offset < to && end > from)
    if (range) bad(`a data segment at ${seg.offset}-${end - 1} overlaps host memory ${range[0]}-${range[1] - 1}`)
  }

  const sp = exports.get("__stack_pointer")
  const spIndex = sp?.kind === 3 ? sp.index : mod.globalNames.get("__stack_pointer")
  if (spIndex !== undefined) {
    const value = mod.globals[spIndex - mod.importedGlobals]
    if (value === null || value === undefined || value > 65536) {
      bad("the stack pointer must start at or below 65536 (link with --stack-first and a 64 KiB stack)")
    }
  }
}

// A minimal reader for the sections the checks need.
function parseModule(bytes) {
  let pos = 8
  const u8 = () => bytes[pos++]
  const uleb = () => {
    let result = 0
    let shift = 0
    for (;;) {
      const b = u8()
      result += (b & 0x7f) * 2 ** shift
      shift += 7
      if (!(b & 0x80)) return result
    }
  }
  const sleb = () => {
    let result = 0
    let shift = 0
    let b
    do {
      b = u8()
      result += (b & 0x7f) * 2 ** shift
      shift += 7
    } while (b & 0x80)
    return b & 0x40 ? result - 2 ** shift : result
  }
  const name = () => {
    const len = uleb()
    const s = new TextDecoder().decode(bytes.subarray(pos, pos + len))
    pos += len
    return s
  }
  const vec = (read) => Array.from({ length: uleb() }, read)
  const limits = () => {
    const flags = u8()
    const initial = uleb()
    if (flags & 1) uleb()
    return { initial, shared: (flags & 2) !== 0 }
  }
  // Returns the i32.const value of a constant expression, or null for anything else.
  const constExpr = () => {
    const op = u8()
    let value = null
    if (op === 0x41) value = sleb()
    else if (op === 0x42) sleb()
    else if (op === 0x43) pos += 4
    else if (op === 0x44) pos += 8
    else if (op === 0x23 || op === 0xd2) uleb()
    else if (op === 0xd0) u8()
    while (bytes[pos] !== 0x0b) pos++
    pos++
    return op === 0x41 ? value : null
  }

  const mod = {
    types: [], imports: [], funcTypes: [], memories: [], globals: [], exports: [],
    bodies: [], data: [], globalNames: new Map(), importedFuncs: 0, importedGlobals: 0,
  }
  while (pos < bytes.length) {
    const id = u8()
    const size = uleb()
    const end = pos + size
    switch (id) {
      case 1:
        mod.types = vec(() => {
          u8()
          return { params: vec(u8), results: vec(u8) }
        })
        break
      case 2:
        mod.imports = vec(() => {
          const imp = { module: name(), name: name(), kind: u8() }
          if (imp.kind === 0) imp.type = uleb()
          else if (imp.kind === 1) (u8(), limits())
          else if (imp.kind === 2) limits()
          else if (imp.kind === 3) pos += 2
          return imp
        })
        for (const imp of mod.imports) {
          if (imp.kind === 0) mod.funcTypes.push(imp.type)
          if (imp.kind === 3) mod.globals.push(undefined)
        }
        mod.importedFuncs = mod.funcTypes.length
        mod.importedGlobals = mod.globals.length
        mod.globals = []
        break
      case 3:
        mod.funcTypes.push(...vec(uleb))
        break
      case 5:
        mod.memories = vec(limits)
        break
      case 6:
        mod.globals = vec(() => {
          pos += 2
          return constExpr()
        })
        break
      case 7:
        mod.exports = vec(() => ({ name: name(), kind: u8(), index: uleb() }))
        break
      case 10:
        mod.bodies = vec(() => {
          const len = uleb()
          const body = bytes.subarray(pos, pos + len)
          pos += len
          return body
        })
        break
      case 11:
        vec(() => {
          const flags = uleb()
          if (flags === 1) {
            pos += uleb()
            return
          }
          if (flags === 2) uleb()
          const offset = constExpr()
          const len = uleb()
          pos += len
          mod.data.push({ offset, size: len })
        })
        break
      case 0:
        if (name() === "name") {
          while (pos < end) {
            const sub = u8()
            const subEnd = uleb() + pos
            if (sub === 7) {
              vec(() => {
                const index = uleb()
                mod.globalNames.set(name(), index)
              })
            }
            pos = subEnd
          }
        }
        break
    }
    pos = end
  }
  return mod
}

function constBody(body) {
  if (body[0] !== 0x00 || body[1] !== 0x41 || body[body.length - 1] !== 0x0b) return null
  let value = 0
  let shift = 0
  let i = 2
  let b
  do {
    b = body[i++]
    value += (b & 0x7f) * 2 ** shift
    shift += 7
  } while (b & 0x80 && i < body.length)
  if (i !== body.length - 1) return null
  return b & 0x40 ? value - 2 ** shift : value
}

const isObject = (v) => typeof v === "object" && v !== null && !Array.isArray(v)
const equalBytes = (a, b) => a.length === b.length && b.every((x, i) => a[i] === x)
const sameSig = (a, b) =>
  a !== undefined && equalBytes(a.params, b.params) && equalBytes(a.results, b.results)

async function main(args) {
  const json = args.includes("--json")
  const paths = args.filter((a) => a !== "--json")

  if (paths.length === 0) {
    console.error("usage: node validate.mjs [--json] <file.fmx>...")
    return 2
  }

  const results = []
  let failed = 0

  for (const path of paths) {
    let report
    try {
      report = validateFmx(new Uint8Array(await readFile(path)))
    } catch (err) {
      report = { valid: false, error: err.message, violations: [] }
    }

    if (!report.valid) failed++
    results.push({ path, ...report })

    if (json) continue

    if (report.error) {
      console.log(`ERROR ${path}: ${report.error}`)
      continue
    }

    console.log(
      `${report.valid ? "VALID" : "INVALID"} ${path} (name=${JSON.stringify(report.name)} type=${JSON.stringify(report.type)} params=${report.parameterCount})`,
    )

    for (const v of report.violations) {
      console.log(`    ${v.field || "<file>"}: ${v.description}`)
    }
  }

  if (json) {
    console.log(JSON.stringify(paths.length === 1 ? results[0] : results, null, 2))
  } else {
    console.log(`\n${paths.length - failed} of ${paths.length} files pass the common checks`)
  }

  return failed > 0 ? 1 : 0
}

// host.mjs imports this file for loadValidator, so only run the CLI when started directly.
if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  process.exit(await main(process.argv.slice(2)))
}
