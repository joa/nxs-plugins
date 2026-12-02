#!/usr/bin/env node
// Packs the probe into target/schroedinger-probe.fmx (never dist/: it isn't a plugin,
// and dist/ is what `make check` tests and validates).
//
//   cargo build --release --target wasm32-unknown-unknown -p schroedinger-probe
//   node tools/schroedinger/probe/pack.mjs

import { readFileSync, writeFileSync } from "node:fs"
import { gzipSync } from "node:zlib"

const here = (p) => new URL(p, import.meta.url)
const root = (p) => new URL(`../../../${p}`, import.meta.url)
const manifest = JSON.parse(readFileSync(here("plugin.json"), "utf8"))
const params = manifest.params.map((p) => ({ automatable: true, unit: "none", label: "", ...p }))
const encode = (bytes) => gzipSync(bytes, { level: 9 }).toString("base64")
const fmx = {
  name: manifest.name,
  type: manifest.type,
  html: encode(readFileSync(here("ui.html"))),
  wasm: encode(readFileSync(root("target/wasm32-unknown-unknown/release/schroedinger_probe.wasm"))),
  metadata: JSON.stringify({ params }),
}
const out = root("target/schroedinger-probe.fmx")
writeFileSync(out, JSON.stringify(fmx))
console.log(`packed ${out.pathname}`)
