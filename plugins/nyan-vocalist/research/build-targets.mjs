#!/usr/bin/env node
// Builds the target table (crates/dsp/data/vocal/targets.csv) from published measurements of many
// speakers and singers.
//
//   node plugins/nyan-vocalist/research/build-targets.mjs
//
// Every number below is copied from a source in research/sources/literature.md, or
// derived from such numbers by a rule written out here. Nothing is tuned by ear.
//
// Choices:
//   - C3 rows use adult men, C4 and C5 rows adult women: the singers who sing there.
//   - Vowels: Peterson & Barney (1952), Table II (as reproduced in the SFU handbook,
//     literature.md 1a), F1-F3 for men and women: AA=/ɑ/, EH=/ɛ/, EE=/i/, OO=/u/. OH has
//     no P&B vowel and uses Hillenbrand et al. (1995) /o/ "hoed" (authors' data,
//     vowdata.ds). F4 is Hillenbrand's for every vowel (P&B measured only three).
//     Why P&B and not Hillenbrand for F1-F3: Hillenbrand's talkers show American
//     English's regional shifts, most of all a fronted /u/ (F2 992 Hz for men, above
//     its /o/ at 910). A blind listening test of the first build (30 clips, 73 %) heard
//     that OO as OH 4 times in 6, and EE (Hillenbrand F1 343 Hz) as EH twice at C3.
//     P&B's vowels are the classic, better-separated reference for pure vowels.
//   - Diphthongs, nasals and voiced fricatives: Klatt (1980) Tables II and III, which
//     are men's values; women's values scale them by the women/men ratio of the nearest
//     Hillenbrand vowel (named per row below).
//   - F4 where Klatt gives none: Klatt's Table I default (3300 Hz, men), scaled likewise.
//   - C5: women's values with F1 tuning. Joliveau, Smith & Wolfe (2004): when f0 exceeds
//     the low-pitch R1, "R1 increased with f0 so that R1 was approximately equal to f0",
//     "consistently slightly higher". We set F1 = max(F1, 1.07·f0).
//   - Bandwidths: Hawks & Miller (1995) regression (via VoiceSauce/OpenSauce), with its
//     f0 scale S evaluated at the row's pitch, but f0 capped at 262 Hz because the
//     regression was fitted on speech (f0 up to about 220 Hz) and extrapolating S to C5
//     doubles every bandwidth.
//   - Nasals: Klatt (1980) Table III, FNP 270 / FNZ 450 (checked against the page
//     images, see literature.md 3c); BNP = BNZ = 100 (Table I defaults).
//   - Voiced fricatives: Klatt (1980) Table III and p. 986: AV 47, AF 50 against a
//     vowel's AV 60, so voicing −13 dB and frication −10 dB. /z/ uses the parallel F6
//     (4900 Hz, B6 1000 Hz, Table I) at A6 52 dB (−8 dB); /v/ uses the bypass path at
//     AB 57 dB (−3 dB), which we model as one very broad band (4000 Hz, 8000 Hz wide).

import { writeFileSync } from "node:fs"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"

const here = dirname(fileURLToPath(import.meta.url))
const out = join(here, "..", "..", "..", "crates", "dsp", "data", "vocal", "targets.csv")

const C3 = 130.81, C4 = 261.63, C5 = 523.25

// Hillenbrand et al. 1995, vowdata.ds means: [F1, F2, F3, F4].
const H95 = {
  men: {
    i: [343, 2323, 3001, 3658], E: [588, 1803, 2604, 3699], A: [756, 1309, 2535, 3684],
    o: [498, 910, 2459, 3384], u: [380, 992, 2355, 3378], O: [656, 1023, 2521, 3520],
    I: [429, 2034, 2687, 3628], V: [621, 1181, 2548, 3564],
  },
  women: {
    i: [437, 2761, 3373, 4353], E: [727, 2063, 2953, 4312], A: [921, 1526, 2832, 4291],
    o: [555, 1036, 2828, 3928], u: [460, 1106, 2735, 4116], O: [804, 1188, 2824, 3946],
    I: [484, 2369, 3057, 4333], V: [760, 1416, 2901, 4133],
  },
}

// Klatt 1980: [F1, F2, F3]; F4 = Table I default.
const KLATT_F4 = 3300

// Peterson & Barney 1952, Table II (SFU reproduction): [F1, F2, F3].
const PB = {
  men: { i: [270, 2290, 3010], E: [530, 1840, 2480], A: [730, 1090, 2440], u: [300, 870, 2240] },
  women: { i: [310, 2790, 3310], E: [610, 2330, 2990], A: [850, 1220, 2810], u: [370, 950, 2670] },
}
const KLATT = {
  "AY.start": [660, 1200, 2550], "AY.end": [400, 1880, 2500],
  "OY.start": [550, 960, 2400], "OY.end": [360, 1820, 2450],
  MM: [480, 1270, 2130], NN: [480, 1340, 2470],
  ZZ: [240, 1390, 2530], VV: [220, 1100, 2080],
}
// The Hillenbrand vowel whose women/men ratio scales each Klatt row.
const NEAREST = { "AY.start": "A", "AY.end": "I", "OY.start": "O", "OY.end": "I", MM: "V", NN: "V", ZZ: "I", VV: "u" }

const ORAL = {} // nasal/frication columns empty
const EXTRA = {
  MM: { FNP: 270, BNP: 100, FNZ: 450, BNZ: 100 },
  NN: { FNP: 270, BNP: 100, FNZ: 450, BNZ: 100 },
  ZZ: { AV: -13, AF: -10, FA: 4900, BA: 1000, GA: -8 },
  VV: { AV: -13, AF: -10, FA: 4000, BA: 8000, GA: -3 },
}

// Hawks & Miller 1995 (coefficients from OpenSauce harmonics.py).
const HM_LOW = [165.327516, -6.73636734e-1, 1.80874446e-3, -4.52201682e-6, 7.49514e-9, -4.70219241e-12]
const HM_HIGH = [15.8146139, 8.10159009e-2, -9.79728215e-5, 5.28725064e-8, -1.07099364e-11, 7.91528509e-16]
function bandwidth(F, f0) {
  const S = 1 + (0.25 * (Math.min(f0, 262) - 132)) / 88
  const c = F < 500 ? HM_LOW : HM_HIGH
  return S * c.reduce((sum, ck, k) => sum + ck * F ** k, 0)
}

function formantsFor(row, group) {
  if (row in KLATT) {
    const men = [...KLATT[row], KLATT_F4]
    if (group === "men") return men
    const v = NEAREST[row]
    return men.map((f, k) => f * (H95.women[v][k] / H95.men[v][k]))
  }
  const vowel = { AA: "A", EH: "E", EE: "i", OH: "o", OO: "u" }[row]
  const f4 = H95[group][vowel][3]
  return vowel in PB[group] ? [...PB[group][vowel], f4] : H95[group][vowel]
}

const rows = ["AA", "EH", "EE", "OH", "OO", "AY.start", "AY.end", "OY.start", "OY.end", "MM", "NN", "ZZ", "VV"]
const pitches = [["C3", C3, "men"], ["C4", C4, "women"], ["C5", C5, "women"]]

const lines = [
  "# Nyan Vocalist target table, built from published values by",
  "# research/build-targets.mjs (sources and rules are listed there and in",
  "# research/sources/literature.md).",
  "#",
  "# F = formant centre, B = -3 dB bandwidth (Hz). FNP/BNP, FNZ/BNZ = nasal pole/zero.",
  "# AV/AF = voicing/frication level in dB re a vowel. FA/BA/GA, FB/BB/GB = frication bands (Hz, Hz, dB).",
  "row,pitch,F1,F2,F3,F4,B1,B2,B3,B4,FNP,BNP,FNZ,BNZ,AV,AF,FA,BA,GA,FB,BB,GB,source",
]
for (const row of rows) {
  for (const [name, f0, group] of pitches) {
    const f = formantsFor(row, group).map((x) => x)
    let source = row in KLATT ? `Klatt80 x H95 ${group}/${NEAREST[row]}` : row === "OH" ? `H95 ${group}` : `PB52 ${group}, F4 H95`
    if (name === "C5" && f[0] < 1.07 * f0) {
      f[0] = 1.07 * f0
      source += "; F1 tuned (Joliveau04)"
    }
    const b = f.map((F) => bandwidth(F, f0))
    const e = { ...ORAL, ...EXTRA[row] }
    const cell = (x) => (x === undefined ? "" : String(Math.round(x)))
    lines.push(
      [row, name, ...f.map(cell), ...b.map(cell), cell(e.FNP), cell(e.BNP), cell(e.FNZ), cell(e.BNZ), cell(e.AV), cell(e.AF), cell(e.FA), cell(e.BA), cell(e.GA), "", "", "", source].join(","),
    )
  }
}
writeFileSync(out, lines.join("\n") + "\n")
console.log(`wrote ${out} (${rows.length * 3} rows)`)
