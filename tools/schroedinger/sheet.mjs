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
const tracks = corpus.tracks
  .filter((t) => t.role === "tune" || t.role === "held-out")
  // The role (tune or held out) stays out of the sheet: labels are made blind to the split.
  .map(({ id, class: cls, genre, artist, title }) => ({ id, class: cls, genre, artist, title, grid: grid[id] }))
  .sort((a, b) => a.id.localeCompare(b.id))
const template = readFileSync(new URL("sheet.html", import.meta.url), "utf8")
const page = template.replace("/*@DATA*/ { tracks: [] }", JSON.stringify({ tracks }))
writeFileSync(join(data, "sheet.html"), page)
console.log(`wrote ${join(data, "sheet.html")} (${tracks.length} tracks)`)
