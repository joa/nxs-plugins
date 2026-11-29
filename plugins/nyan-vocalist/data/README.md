# The target table

`targets.csv` holds every acoustic number Nyan Vocalist sings with: formants, nasal
pole–zero pairs, voicing and frication levels, frication bands. It has one row per
phoneme part (13) per pitch (C3, C4, C5). The DSP reads it at `init`
(`src/phonemes.rs`); the Phase 3 tests read it too, so changing the table changes both.

## Where the numbers come from

The table is built from published measurements by `../research/build-targets.mjs`, so
each cell can be traced to its source and rebuilt:

| Rows | Source | Notes |
|---|---|---|
| AA EH EE OO, F1–F3 | Peterson & Barney 1952, Table II | C3 = men, C4 and C5 = women |
| AA EH EE OO, F4; OH | Hillenbrand et al. 1995, steady-state means (authors' data, `vowdata.ds`); P&B has no F4 and no /o/ | the same |
| AY OY start/end | Klatt 1980, Table II | men; women by the women/men ratio of the nearest Hillenbrand vowel |
| MM NN | Klatt 1980, Table III: FNP 270, FNZ 450 Hz; BNP = BNZ = 100 Hz (Table I) | scaled like the diphthongs |
| ZZ VV | Klatt 1980, Table III and p. 986: AV 47, AF 50 (re a vowel's 60), /z/ A6 52 dB at F6 4900 Hz, /v/ bypass AB 57 dB | the same |
| F1 at C5 | Joliveau, Smith & Wolfe 2004: above the low-pitch R1, "R1 was approximately equal to f0" | F1 = max(F1, 1.07·f0) |
| bandwidths | Hawks & Miller 1995 regression (coefficients via VoiceSauce) | f0 scale capped at 262 Hz |

Every value and its exact source (table, page, how it was read) is in
`../research/sources/literature.md`. Cross-checks against Peterson & Barney 1952 are
there too. The vowels came from Hillenbrand until the first blind listening test
(22/30 right): OO was heard as OH and EE as EH. Hillenbrand's /u/ is fronted (F2 992
against P&B's 870 for men) and its /i/ F1 is high (343 against 270), both known
dialect shifts in that corpus, so the vowels moved to P&B's more canonical values.

Rules applied on top of the table, in code:
- F5 = 1.15·F4, B5 = 1.2·B4.
- F1 tuning: (F1²⁴ + f0²⁴)^(1/24).
- Tract length scales every frequency by 1/ratio.
- Interpolation between pitches in log-frequency against log-pitch.

## Changing it

Edit `../research/build-targets.mjs` (or the CSV directly, for a one-off experiment),
run `node plugins/nyan-vocalist/research/build-targets.mjs`, then `make check`: the
Phase 3 tests prove the plugin against whatever table is checked in.

## Format

```
row,pitch,F1,F2,F3,F4,B1,B2,B3,B4,FNP,BNP,FNZ,BNZ,AV,AF,FA,BA,GA,FB,BB,GB,source
```

| Column(s) | Meaning |
|---|---|
| `row` | `AA` `EH` `EE` `OH` `OO` `AY.start` `AY.end` `OY.start` `OY.end` `MM` `NN` `ZZ` `VV` |
| `pitch` | `C3`, `C4` or `C5` |
| `F1`–`F4`, `B1`–`B4` | formant centres and −3 dB bandwidths, Hz |
| `FNP` `BNP` `FNZ` `BNZ` | nasal pole and zero, Hz. Empty means oral (zero = pole) |
| `AV`, `AF` | voicing and frication, dB re a vowel's voicing. Empty means 0 dB and none |
| `FA BA GA`, `FB BB GB` | two frication bands: centre (Hz), bandwidth (Hz), gain (dB) |
| `source` | free text; never read by the code |

Lines starting with `#` are comments. The parser checks that every row and pitch
exists exactly once, that F1 < F2 < F3 < F4, and that every bandwidth is positive. A
unit test runs it on the checked-in file.
