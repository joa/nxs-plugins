#!/usr/bin/env node
// Packs plugins into .fmx files.
//
//   node scripts/pack.mjs              packs every folder in plugins/
//   node scripts/pack.mjs sine         packs plugins/sine
//
// Expects the wasm to be built already (`make build` does both). For each plugin it:
//   1. reads plugins/<name>/plugin.json (name, type, theme, params),
//   2. checks the wasm only uses Wasm 2.0 features (upload rejects anything newer),
//   3. builds one self-contained HTML document: the plugin's ui.html with the shared UI
//      kit, the theme and the plugin manifest inlined at `<!-- @nxs-kit -->`,
//   4. gzips + base64-encodes html and wasm and writes dist/<name>.fmx.
//
// No dependencies beyond Node 18+.

import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"
import { gzipSync } from "node:zlib"

import { DIVISIONS, envelopeBlocks, envelopeParams } from "./envelope.mjs"
import { lfoParams } from "./lfo.mjs"

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..")
const wasmDir = join(root, "target", "wasm32-unknown-unknown", "release")
const distDir = join(root, "dist")

// Wasm 2.0 features LLVM may list in the `target_features` section. Anything else
// (tail calls, exceptions, atomics, relaxed SIMD, extended-const, ...) fails upload.
const ALLOWED_FEATURES = new Set([
  "mutable-globals",
  "sign-ext",
  "nontrapping-fptoint",
  "bulk-memory",
  "bulk-memory-opt", // memory.copy / memory.fill only: a subset of bulk-memory
  "reference-types",
  "call-indirect-overlong", // the reference-types encoding of call_indirect
  "multivalue",
  "simd128",
])

// Param fields we fill in when plugin.json leaves them out, so the file is explicit.
const PARAM_DEFAULTS = { automatable: true, stepped: false, choices: [], unit: "none", label: "" }

const names = process.argv.slice(2)
const plugins =
  names.length > 0
    ? names
    : readdirSync(join(root, "plugins"), { withFileTypes: true })
        .filter((entry) => entry.isDirectory())
        .map((entry) => entry.name)
for (const name of plugins) pack(name)

function pack(name) {
  const dir = join(root, "plugins", name)
  const manifest = JSON.parse(readFileSync(join(dir, "plugin.json"), "utf8"))
  const crate = cargoPackageName(dir)
  const wasmPath = join(wasmDir, `${crate.replaceAll("-", "_")}.wasm`)
  if (!existsSync(wasmPath)) fail(`${wasmPath} is missing. Run \`make build\` first.`)

  const wasm = readFileSync(wasmPath)
  checkFeatures(name, wasm)

  const params = expandParams(name, manifest)
  const html = buildHtml(dir, manifest, params)

  const fmx = {
    name: manifest.name,
    type: manifest.type,
    version: cargoVersion(),
    html: encode(Buffer.from(html, "utf8")),
    wasm: encode(wasm),
    metadata: JSON.stringify({ params }),
  }
  mkdirSync(distDir, { recursive: true })
  const out = join(distDir, `${name}.fmx`)
  writeFileSync(out, JSON.stringify(fmx))
  const kib = (n) => `${(n / 1024).toFixed(1)} KiB`
  console.log(`packed ${out}  (html ${kib(html.length)}, wasm ${kib(wasm.length)})`)
}

// The params as the host sees them: plugin.json's own, plus the expanded envelope blocks.
function expandParams(name, manifest) {
  const own = manifest.params ?? []
  const envelopes = envelopeBlocks(manifest).flatMap((block) => envelopeParams(block))
  const lfos = (manifest.lfos ?? []).flatMap((block) => lfoParams(block))
  const params = [...own.map((p) => noteLengths(name, p)), ...envelopes, ...lfos].map((p) => ({ ...PARAM_DEFAULTS, ...p }))
  const ids = new Set()
  const names = new Set()
  for (const p of params) {
    if (ids.has(p.id)) fail(`${name}: param id ${p.id} is used twice (check the envelope bases)`)
    if (names.has(p.name)) fail(`${name}: param name "${p.name}" is used twice (give each envelope a prefix)`)
    ids.add(p.id)
    names.add(p.name)
  }
  return params.sort((a, b) => a.id - b.id)
}

// `"choices": "divisions"` is a note length from the shared DIVISIONS (the envelope's
// list), so a plugin never copies the list. The default is a label ("1/1").
function noteLengths(name, p) {
  if (p.choices !== "divisions") return p
  const index = DIVISIONS.indexOf(p.default)
  if (index < 0) fail(`${name}: "${p.name}" default "${p.default}" is not a note length (${DIVISIONS.join(", ")})`)
  return { ...p, min: 0, max: DIVISIONS.length - 1, default: index, step: 1, curve: "linear", stepped: true, choices: DIVISIONS }
}

// gzip (RFC 1952) then single-line standard base64, as the .fmx format requires.
function encode(bytes) {
  return gzipSync(bytes, { level: 9 }).toString("base64")
}

// The plugin's icon (icon.svg, also rendered as icon.png) is its header logo too, so
// the two never drift apart: `<!-- @nxs-icon -->` in ui.html becomes the icon, marked
// as the logo (AGENTS.md).
function inlineIcon(dir, page) {
  const ICON_MARKER = "<!-- @nxs-icon -->"
  if (!page.includes(ICON_MARKER)) return page
  const file = join(dir, "icon.svg")
  if (!existsSync(file)) fail(`${dir}/ui.html uses ${ICON_MARKER}, but ${file} is missing.`)
  const svg = readFileSync(file, "utf8").replace(/<svg(?=[\s>])/, '<svg class="nxs-logo" aria-hidden="true"')
  return page.replace(ICON_MARKER, () => svg)
}

// A plugin's own scripts: `<script src="name.js"></script>` in ui.html, with name.js
// beside it, is inlined, so the UI stays one document and node tests can load the
// same file. Nothing else may be fetched (the UI has no network).
function inlineScripts(dir, page) {
  return page.replace(/<script src="([\w.-]+\.js)"><\/script>/g, (_, name) => {
    const file = join(dir, name)
    if (!existsSync(file)) fail(`${dir}/ui.html loads ${name}, but ${file} is missing.`)
    const source = readFileSync(file, "utf8")
    if (/<\/script/i.test(source)) fail(`${file} contains "</script", which would end the inlined script early.`)
    return `<script>\n${source}\n</script>`
  })
}

function buildHtml(dir, manifest, params) {
  const page = inlineScripts(dir, inlineIcon(dir, readFileSync(join(dir, "ui.html"), "utf8")))
  if (/<script[^>]*\ssrc=/i.test(page)) fail(`${dir}/ui.html: only plugin-local scripts (<script src="name.js">) can be inlined.`)
  const marker = "<!-- @nxs-kit -->"
  if (!page.includes(marker)) fail(`${dir}/ui.html needs a ${marker} line in <head>.`)
  // Every header is the same: the plugin's logo and its name, nothing else (AGENTS.md).
  if (!/class="nxs-logo[ "]/.test(page)) fail(`${dir}/ui.html: the header needs a logo (an inline <svg class="nxs-logo">).`)
  if (manifest.tagline !== undefined || page.includes("tagline")) fail(`${dir}: plugins have no tagline; remove it from plugin.json and ui.html.`)

  const ui = (file) => readFileSync(join(root, "ui", file), "utf8")
  const themeFile = `themes/${manifest.theme}.css`
  if (!existsSync(join(root, "ui", themeFile))) fail(`theme "${manifest.theme}" not found at ui/${themeFile}`)

  // What the UI needs to know about the plugin; the host sends no param metadata.
  const plugin = {
    name: manifest.name,
    theme: manifest.theme,
    envelopes: envelopeBlocks(manifest).map((block) => ({ base: block.base, title: block.title ?? "Envelope", loop: !!block.loop })),
    lfos: (manifest.lfos ?? []).map((block) => ({ base: block.base, title: block.title ?? "LFO" })),
    // Factory presets are param sets the UI applies (the .fmx format has no preset
    // field). Each is { name, about, values: { "<param name>": plain value } }.
    presets: manifest.presets ?? [],
    params,
  }
  // `<` is escaped so a string can never close the script tag early.
  const json = JSON.stringify(plugin).replaceAll("<", "\\u003c")

  const kit = [
    `<style>\n${ui("nxs-ui.css")}\n${ui(themeFile)}\n</style>`,
    `<script>window.NXS_PLUGIN = ${json}</script>`,
    `<script>\n${ui("nxs-ui.js")}\n</script>`,
  ].join("\n")
  return page.replace(marker, () => kit)
}

// Reads the `target_features` custom section LLVM writes into the module.
function checkFeatures(name, wasm) {
  let offset = 8 // magic + version
  const leb = () => {
    let result = 0, shift = 0, byte
    do {
      byte = wasm[offset++]
      result |= (byte & 0x7f) << shift
      shift += 7
    } while (byte & 0x80)
    return result >>> 0
  }
  const string = () => {
    const len = leb()
    const s = wasm.subarray(offset, offset + len).toString("utf8")
    offset += len
    return s
  }
  while (offset < wasm.length) {
    const id = wasm[offset++]
    const size = leb()
    const end = offset + size
    if (id === 0 && string() === "target_features") {
      const count = leb()
      for (let i = 0; i < count; i++) {
        const prefix = String.fromCharCode(wasm[offset++])
        const feature = string()
        if (prefix !== "-" && !ALLOWED_FEATURES.has(feature)) {
          fail(`${name}: wasm uses "${feature}", which is not Wasm 2.0 and fails upload.`)
        }
      }
    }
    offset = end
  }
}

function cargoPackageName(dir) {
  const toml = readFileSync(join(dir, "Cargo.toml"), "utf8")
  const match = toml.match(/^name\s*=\s*"([^"]+)"/m)
  if (!match) fail(`${dir}/Cargo.toml has no package name`)
  return match[1]
}

function cargoVersion() {
  const toml = readFileSync(join(root, "Cargo.toml"), "utf8")
  return toml.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? "0.0.0"
}

function fail(message) {
  console.error(`pack: ${message}`)
  process.exit(1)
}
