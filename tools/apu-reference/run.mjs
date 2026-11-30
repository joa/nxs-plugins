#!/usr/bin/env node
// Renders Caticom's register logs through a reference APU, for the differential test
// (plugins/caticom/tests/reference.rs). Run it through `make apu-reference`, which also
// writes the logs first and turns the renders into tests/reference.json.
//
// The reference is blargg's Nes_Apu (Nes_Snd_Emu 0.1.8) from Game_Music_Emu 0.6.4,
// LGPL 2.1. Its source is downloaded at a pinned version and hash into
// target/apu-reference/ and compiled there with clang++ together with main.cpp (ours).
// Nothing of it is committed; only the numbers measured from its output are.
//
//   node tools/apu-reference/run.mjs

import { createHash } from "node:crypto"
import { execFileSync } from "node:child_process"
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..")
const work = join(root, "target", "apu-reference")
const SOURCE = {
  url: "https://github.com/libgme/game-music-emu/archive/refs/tags/0.6.4.tar.gz",
  sha256: "f2360feb5a32ace226c583df4faf6eff74145c81264aaea11e17a1af2f6f101a",
  dir: "game-music-emu-0.6.4/gme",
}
const SECONDS = 2.0

mkdirSync(work, { recursive: true })
const archive = join(work, "gme-0.6.4.tar.gz")
if (!existsSync(archive)) {
  console.log(`downloading ${SOURCE.url}`)
  const response = await fetch(SOURCE.url)
  if (!response.ok) throw new Error(`download failed: ${response.status}`)
  writeFileSync(archive, Buffer.from(await response.arrayBuffer()))
}
const hash = createHash("sha256").update(readFileSync(archive)).digest("hex")
if (hash !== SOURCE.sha256) throw new Error(`${archive}: sha256 ${hash}, expected ${SOURCE.sha256}`)

const src = join(work, "src")
const gme = join(src, SOURCE.dir)
if (!existsSync(gme)) {
  mkdirSync(src, { recursive: true })
  execFileSync("tar", ["-xzf", archive, "-C", src])
}

const exe = join(work, process.platform === "win32" ? "apu-reference.exe" : "apu-reference")
const clang = process.env.CXX ?? "clang++"
console.log(`compiling with ${clang}`)
execFileSync(clang, [
  "-O2", "-std=c++17", "-w", "-I", gme,
  join(root, "tools", "apu-reference", "main.cpp"),
  join(gme, "Nes_Apu.cpp"), join(gme, "Nes_Oscs.cpp"), join(gme, "Blip_Buffer.cpp"),
  "-o", exe,
], { stdio: "inherit" })

const logs = join(work, "logs")
const out = join(work, "out")
mkdirSync(out, { recursive: true })
const names = readdirSync(logs).filter((f) => f.endsWith(".txt"))
if (!names.length) throw new Error(`no logs in ${logs}: run the write_logs test first`)
for (const name of names) {
  const target = join(out, name.replace(/\.txt$/, ".f32"))
  execFileSync(exe, [join(logs, name), String(SECONDS), target], { stdio: "inherit" })
  console.log(`rendered ${name}`)
}
