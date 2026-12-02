#!/usr/bin/env node
// Writes the labelling sheet into the data folder, beside the decoded audio:
//
//   node tools/schroedinger/sheet.mjs        (after select.py and grid.py)
//
// The template (sheet.html) holds no data; the tracks, grids and names go only into
// the data folder's copy. Open <data>/sheet.html in Chrome.

import { readFileSync, writeFileSync } from "node:fs"
import { homedir } from "node:os"
import { join } from "node:path"

const data = process.env.SCHROEDINGER_DATA ?? join(homedir(), "data", "schroedinger")
const corpus = JSON.parse(readFileSync(join(data, "corpus.json"), "utf8"))
const grid = JSON.parse(readFileSync(join(data, "grid.json"), "utf8"))
// The slots, then the spares that fit a constant grid: if a slot's track doesn't
// belong in its class, the first usable spare of that class (in id order) takes its
// slot and its split. The role (tune or held out) stays out of the sheet: labels are
// made blind to the split.
const entry = ({ id, class: cls, genre, artist, title }, spare) => ({ id, class: cls, genre, artist, title, spare, grid: grid[id] })
const tracks = [
  ...corpus.tracks.filter((t) => t.role === "tune" || t.role === "held-out").map((t) => entry(t, false)),
  ...corpus.tracks.filter((t) => t.role === "spare" && !grid[t.id].drifts).map((t) => entry(t, true)),
]
const template = readFileSync(new URL("sheet.html", import.meta.url), "utf8")
const page = template.replace("/*@DATA*/ { tracks: [] }", JSON.stringify({ tracks }))
writeFileSync(join(data, "sheet.html"), page)
console.log(`wrote ${join(data, "sheet.html")} (${tracks.length} tracks)`)
