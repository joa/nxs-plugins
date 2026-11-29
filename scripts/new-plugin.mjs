#!/usr/bin/env node
// Scaffolds a new plugin from templates/effect:
//
//   node scripts/new-plugin.mjs my-plugin      (or: make new NAME=my-plugin)
//
// Creates plugins/<name>/ with a working pass-through effect with one Gain knob, and
// ui/themes/<name>.css if that theme doesn't exist yet. Run `make build` next.

import { cpSync, existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..")
const name = process.argv[2]

if (!name || !/^[a-z][a-z0-9-]*$/.test(name)) {
  console.error("usage: make new NAME=<name>   (lowercase letters, digits and dashes)")
  process.exit(1)
}
const target = join(root, "plugins", name)
if (existsSync(target)) {
  console.error(`plugins/${name} already exists`)
  process.exit(1)
}

// "noodle-cat" -> "Noodle Cat" (display name) and "NoodleCat" (Rust type).
const words = name.split("-")
const title = words.map((w) => w[0].toUpperCase() + w.slice(1)).join(" ")
const typeName = words.map((w) => w[0].toUpperCase() + w.slice(1)).join("")
const fill = (text) =>
  text.replaceAll("{{name}}", name).replaceAll("{{Title}}", title).replaceAll("{{Type}}", typeName)

cpSync(join(root, "templates", "effect"), target, { recursive: true })
for (const file of walk(target)) writeFileSync(file, fill(readFileSync(file, "utf8")))

const theme = join(root, "ui", "themes", `${name}.css`)
if (!existsSync(theme)) {
  writeFileSync(theme, fill(readFileSync(join(root, "templates", "theme.css"), "utf8")))
}

console.log(`created plugins/${name} and ui/themes/${name}.css\nnext: make build && make host PLUGIN=${name}`)

function* walk(dir) {
  for (const entry of readdirSync(dir)) {
    const path = join(dir, entry)
    if (statSync(path).isDirectory()) yield* walk(path)
    else yield path
  }
}
