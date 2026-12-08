# Rhythm machine: Phase 0, evidence before design

A self-playing rhythm machine for hard, metallic, ever-changing electronic beats:
drill'n'bass rolls, lopsided loops of different lengths, hits that never sound quite
the same twice. It has its own sequencer because the host delivers notes at block
start with no sample offsets (contract §4), so timing offsets, 1/64 ratchets and
roll-rate ramps must be generated inside the plugin, timed to the sample.

This note holds what was measured before any plugin code was written, and the
design that follows from it. Nothing that names a track, an artist or a file of the
local source is in the repo; tools are in `tools/rhythm-machine`, data in
`~/data/rhythm-machine`.

**Markers.** *measured* (here, with the tool named), *contract* (`contract.md`),
**E** (an estimate; the reason is stated).

## 1. Detectors, validated before use

### Onsets (`nxs_analysis::onsets`)

A SuperFlux-style spectral flux on a 0.67 ms hop, with three band groups whose window
grows towards the bass (2048 / 512 / 128 samples at 48 kHz), each band compressed
against its own median, peaks over 2 × the moving median plus a floor. Settings were
set on synthetic hits only, never on music.

Validation scene, per kind of hit: 50 hits with known start samples over a
noise-and-chord background (pink-ish noise at −36 dBFS, a held three-note chord at
about −26 dBFS): 22 single hits 40–400 ms apart at −6 to −18 dBFS, an accelerating
roll (12 hits, gaps 60 → 10 ms, geometric) and a steady roll (16 hits, 12 ms apart),
rolls choked by their next hit as a sampler does.

| Hit | Found / 50 | Extra | Bias (onset read late by) | Median \|deviation\| from bias | Worst |
| --- | --- | --- | --- | --- | --- |
| Click (1 sample) | 50 | 0 | −0.12 ms | 0.02 ms | 0.07 ms |
| Noise burst, 2 ms attack | 50 | 0 | +1.14 ms | 0.27 ms | 0.45 ms |
| Kick, 200 → 50 Hz sweep with a 3 ms tick | 50 | 2 | +0.26 ms | 0.10 ms | 0.36 ms |
| Metal (bell partials with a 2 ms strike) | 49 | 0 | +0.28 ms | 0.09 ms | 0.39 ms |
| Same, through MP3 at 128 kb/s | 50 / 50 / 50 / 48 | 0 / 0 / 3 / 0 | within 0.05 ms of the WAV | within 0.02 ms | ≤ 0.52 ms |
| Same, through MP3 at 320 kb/s | 50 / 50 / 50 / 49 | 0 / 0 / 2 / 0 | within 0.01 ms | within 0.01 ms | ≤ 0.45 ms |

Thresholds (`onsets::tests`): per kind, at most 1 missed and 2 extra, bias under
1.5 ms, every hit within 0.5 ms of its kind's bias. MP3 decoding added no lag
(cross-correlation 0 samples). `examples/onsets_validate.rs` runs the MP3 rows.

**What it can't do.** A hit is resolved when its attack has some broadband energy
(a click, a strike, a tick). A purely tonal retrigger (a sine restarted every 12 ms
with no transient) is not; the first validation run missed most of those rolls, and
the reference kick and metal hits got their transients only after that (as real
drum sounds have them). Different kinds of hit are read up to 1.3 ms apart (the
bias column), so timing *between* instruments has a floor of about ±0.7 ms; timing
of one sound against itself (roll gaps) has a floor of about 0.3 ms.

### Rhythm statistics (`nxs_analysis::rhythm`)

Definitions fixed before any music was measured; checked on planted answers:

- **Same sound:** the 12-band shape of the first 20 ms after an onset, mean level
  removed; same sound at ≤ 6 dB RMS. The same noise hit 12 dB quieter reads 4.1 dB;
  noise, kick and metal read 17.6–19.7 dB apart.
- **Roll:** ≥ 3 hits of the same sound, each gap under ¾ of a sixteenth and over
  5 ms, no gap more than 2× or less than ½× the one before; other sounds in between
  don't break it. Planted: a geometric roll (8 hits, 40 → 15 ms) and a linear one
  (6 hits, 20 → 45 ms) under a 16th-note metal pattern at 170 BPM. Found: both, with
  the right count, curve and first/last gap within 0.3 ms.
- **Curve:** constant when the fitted last gap is within 10 % of the first;
  otherwise geometric or linear, whichever has the smaller RMS error.
- **Grid:** a sixteenth grid fitted by least squares to the even sixteenths of every
  4 bars, starting from the tracker's downbeats. Planted jitter σ = 1.91 ms reads
  1.85 ms; a planted 60 % swing reads 60.05 % (downbeats off by 4 ms).
- **Bar change:** Jaccard distance between the (32nd slot, sound class) sets of two
  bars; one hit moved by a 32nd in a bar of 16 reads 2/17.

### Partials (`nxs_analysis::partials`)

Peaks of a zero-padded 2048-point spectrum 3 ms after the strike, followed frame by
frame (5 ms hop); T60 from a line through each partial's level in dB.

- A carillon bell's five partial groups (Whiskers' Metal table on 1 kHz, T60s
  shortened to fit 150 ms) over the background: frequencies within 0.02 %, T60s
  within 3 %, every decay r² ≥ 0.999.
- **Even spacing** (share of partials on one series `offset + k·Δ`, within 3 % of Δ):
  an FM tone (1200 Hz carrier, 430 Hz modulator) reads 1.00; a free bar's modes
  (1, 2.756, 5.404, 8.933, 13.34) read 0.60; the tuned bell reads 0.80, so the test
  separates FM from bars and plates, not from tuned bells.

## 2. Transport (*measured*, test host)

`tools/rhythm-machine/transport-probe.mjs` runs the skill's test-host worklet in Node
with the messages its page sends and records what every `process` call sees:

| Situation | What a block sees |
| --- | --- |
| After load, stopped | playing 0, position 0, tempo 120, spq 24000 (48 kHz); blocks of 128 |
| Play | playing 1, position starts at **0.000000** and advances by exactly frames/spq per block (gap between blocks 0 samples) |
| Tempo changed while playing (120 → 174) | the next block has the new tempo and spq; the position is continuous |
| Stop | playing 0; the position **holds** its last value (5.226667 q); `reset()` is called once, before the first stopped block |
| Play again | position restarts at **0** (the test host has no locate: every play starts at the song start) |
| Block size | always 128 (the AudioWorklet render quantum) |

The test host has **no loop and no seek**. Loops and jumps are therefore *contract*
plus harness-modelled (as Boots & Cats Machine's tests do), not measured. The Studio
facts (block sizes, loop jumps on block boundaries, where a render starts) have a
probe ready (`tools/schroedinger/probe`, steps A–F) that has not been run in Studio.

## 3. Metal: the literature

Measured modal data for metal percussion, read at source (table and page). Measured
*per-mode damping* is rare in open sources; no source reports a spectral centroid.

| Key | Source | What it gives |
| --- | --- | --- |
| CA | Carvalho, Debut & Antunes, "Physical modelling techniques for the dynamical characterization and sound synthesis of historical bells", Heritage Science 9 (2021) 157, Table 1 (already in `nxs_dsp::materials`, Whiskers' Metal) | a bronze bell: 5 doublets, frequency and damping (%) per mode |
| ST | Stanciu et al., "Dynamic Analysis of the Musical Triangles—Experimental and Numerical Approaches", Applied Sciences 12 (2022) 6275, Table 3 p. 10, Table 4 p. 17. https://www.mdpi.com/2076-3417/12/12/6275 | 3 triangles struck on 3 sides: steel T1 modes 159.4, 997.3, 1531.3, peak 1657.1 Hz; across sides the modes move ≤ 0.6 %; ξ ≈ 0.0103 (steel), one value per signal |
| BR | Brezas et al., "Vibrational Analysis of a Splash Cymbal by Experimental Measurements and Parametric CAD-FEM Simulations", Vibration 7 (2024) 146–160, Table 3 p. 154. https://www.mdpi.com/2571-631X/7/1/8 | an 8″ splash: (2,0) 210, (3,0) 555, (4,0) 1040, (5,0) 1520, (3,1) 1630, (4,1) 1740, (2,1) 1760, (1,1) 1825, (6,0) 1885, (5,1) 2030 Hz; damping only as a plot |
| PB | Pan & Bergmann, "An experimental study of acoustical properties of tubular tower bells", ICA 2010, paper p1020, Table A2 p. 7. https://www.acoustics.asn.au/conference_proceedings/ICA2010/cdrom-ICA2010/papers/p1020.pdf | 13 brass tubes, modes (1,1)–(1,10); e.g. B1: 66, 177, 338, 543, 787, 1058, 1355, 1673, 2007, 2356 Hz; strike pitch ≈ f(1,4)/2 |
| RF | Rossing & Fletcher, "Nonlinear vibrations in plates and gongs", JASA 73(1) (1983) 345–351, Table I p. 347. https://www.phys.unsw.edu.au/music/people/publications/Rossingetal1983.pdf | 6 opera gongs: the fundamental moves 0.83–1.20× between soft and hard blows ("as much as three semitones") |
| EB | Ege, Boutillon & David, "High-resolution modal analysis", arXiv:0909.0885 (2009), Tables 2 and 5 | aluminium plates: α 2.6–4.7 s⁻¹ (T60 1.5–2.7 s) near 180 Hz and 1.7 kHz; the suspension alone moves α by ~30 % |
| W-CY | Werner, Abel & Smith, "The TR-808 cymbal", ICMC/SMC 2014, p. 1454–1455 (already cited by Boots & Cats Machine) | the 808's six square oscillators (205.3, 304.4, 369.6, 522.7, 540, 800 Hz, duty 47.98 %); the cowbell is the 540/800 Hz pair; component tolerance gives each unit its own tuning |

Looked at and not used: the 808 cowbell paper ("More Cowbell", AES 137, 2014;
paywalled), cymbal, hi-hat, cowbell, agogo, brake-drum and anvil modal tables (none
measured and open), Chaigne/Touzé reviews (damping assumed, not measured).

## 4. Rhythm, measured (first pass, not yet reviewed)

Corpus: 8 tracks (6 artists) chosen from a 62-track pool by the screening rule in
`tools/rhythm-machine/README.md`. Tempos after the octave rule: 124–234 BPM (one
track doubled to 234 BPM is probably a 117 BPM track; ms figures don't depend on it).

| Quantity | Value |
| --- | --- |
| Rolls found | 3375 |
| Hits per roll | p5 3, median 4, p95 11, max 47 (16+ hits: 55 rolls) |
| Gap (first and last) | p5 6.3 ms, median 12.9 ms, p95 37.6 ms (as a note: 1/41 … 1/263, median 1/110) |
| Last gap / first gap | p5 0.59, p25–p75 1.00, p95 2.01 |
| Curve, rolls of 5+ hits (1149) | constant 348, geometric 388, linear 413; speeding up 287, slowing down 514 |
| Last roll hit within ±0.1 / ±0.25 of a 16th | 19 % / 46 % |
| Even-16th residual around the fitted grid (14 349 hits) | median \|r\| 4.95 ms, p5..p95 −16.5..+18.6 ms |
| Swing (per-track median) | 0.497–0.533 (nearly straight) |
| Bar differs from the previous (Jaccard > 0.25) | 70–100 % per track; new vs 1, 2 and 4 bars back: 40–100 % |

**Open before these set any range:** the median 13 ms gap and the ±17 ms residual
spread are far above the detector's floor but may include flams, grain textures and
mixed sounds read as one; they need a review (examples listened to, a stricter
roll filter) before they become Curve, Push/Drag, Swing and Mutate ranges. The metal
measurement (`rhythm_corpus metal`) is written but not run.
