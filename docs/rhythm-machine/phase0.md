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
probe ready (`tools/schroedinger/probe`, steps A–F). Its first Studio run (2026-12-08,
44.1 kHz) measured these facts:

- blocks of 64 and 128 samples, mostly 128;
- `process` runs while stopped, even with the UI closed;
- one `reset()` per stop;
- a locate to bar 17 reaches the DSP as position 64;
- a loop cuts the block at its end (72.0000 q, or the sample next to it after a tempo change), then jumps.

Where a render starts stays assumed (song start): probe F needs a published plugin (`docs/schroedinger.md` §2).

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

## 4. Rhythm, measured

Corpus: 8 tracks (6 artists) chosen from a 62-track pool by the screening rule in
`tools/rhythm-machine/README.md` (two duplicate recordings skipped). Tempos after the
octave rule: 124–234 BPM; the 234 BPM track is probably 117 BPM doubled by the fixed
rule, which changes its note values but not its milliseconds.

| Quantity | All onsets | Strong onsets only (≥ track median) |
| --- | --- | --- |
| Rolls found | 3375 | 1164 |
| Hits per roll | p5 3, median 4, p95 11, max 47 | p5 3, median 4, p95 10, max 34 |
| Gap, first and last | p5 6.3, median 12.9, p95 37.6 ms | p5 6.0, median 14.1, p95 44.7 ms |
| Gap as a note | 1/263 … 1/41, median 1/110 | 1/278 … 1/33, median 1/105 |
| Last gap / first gap | p5 0.59, p25–p75 1.00, p95 2.01 | p5 0.57, p25–p75 1.00, p95 2.04 |
| Curve, rolls of 5+ hits | constant 348, geometric 388, linear 413 | constant 104, geometric 148, linear 129 |
| Speeding up / slowing down | 287 / 514 | 67 / 210 |
| Last roll hit within ±0.1 / ±0.25 of a 16th | 19 % / 46 % | 20 % / 53 % |

The strong-only rerun checks that the rolls are hits and not grains or textures read
as hits: the shape holds.

### Against chance (`rhythm_corpus nulls`)

Each figure above was then set against what onsets unrelated to the grid, or bars
unrelated to each other, would give under the same definitions:

| Track | Residuals over ±½ 16th: peak / flat floor | Excess over the floor: share, SD | Roll ends within ±0.1 / ±0.25 of the fitted grid (chance 20 / 50 %) | Bar distance: previous bar vs a bar half the track away |
| --- | --- | --- | --- | --- |
| c31 | 5.1 | 48 %, 14.4 ms | 38 / 62 % | 0.40 vs 0.50 |
| c60 | 7.7 | 58 %, 9.3 ms | 10 / 47 % | 0.74 vs 0.77 |
| c08 | 4.5 | 33 %, 8.8 ms | 24 / 58 % | 0.50 vs 0.67 |
| c22 | **1.0 (no grid)** | 2 % | 20 / 50 % | 0.87 vs 0.97 |
| c02 | 6.0 | 49 %, 5.5 ms | 10 / 26 % | 0.44 vs 0.59 |
| c19 | 1.7 (weak) | 13 %, 13.0 ms | 22 / 53 % | 0.83 vs 0.92 |
| c46 | 2.3 | 16 %, 6.0 ms | 24 / 54 % | 0.80 vs 0.85 |
| c26 | 2.8 | 38 %, 14.2 ms | 21 / 45 % | 0.65 vs 0.76 |
| All | | | 20 / 48 % | |

What survives, and what doesn't:

- **Timing (Push/Drag):** the first table's ±17 ms (p5..p95) was mostly the ±¼
  sixteenth window filled by off-grid onsets: one track has no grid at all and one
  barely. On the six tracks with a grid peak, the on-grid hits spread with an SD of
  **5.5–14.4 ms** (median 9 ms) after the flat floor is taken out (5 % of a sixteenth
  per bin, so about ±2.5 ms resolution). Push/Drag ±25 ms covers about 2.5 × that.
- **Roll endings:** at chance overall; two tracks end *off* the grid more than chance
  (10 %), one on it (38 %). So the music says nothing consistent; the brief's "the
  last hit lands on the grid" is a design choice, and Push/Drag moves the target.
- **Bar change (Mutate):** consecutive bars are only somewhat more alike than bars
  half a track apart (ratio 0.75–0.96). The distance also holds detection noise (no
  same-loop floor was measured), so the music supports "most bars change" and the
  Mutate default stays an estimate (**E**).
- **Roll gaps:** they do **not** sit on note values of the track's tempo (22 % within
  ±5 % of 1/32 … 1/256, against 29 % on the midpoints between them), so rolls here
  run at their own rate, not in synced divisions. 25 % of the gaps are under 10 ms,
  below the detector's validated range; the gap figures above 10 ms stand.
- **Swing:** 49.7–53.3 %; the default (50 %) doesn't depend on the null.

## 5. Metal, measured

`rhythm_corpus metal` takes hits with 150 ms clear after them, most energy above
1 kHz, at least 4 partials decaying as exponentials (r² ≥ 0.8, T60 30 ms–5 s) and no
harmonic series. In the 8-track corpus only 38 onsets were clear and 2 were metal (a
**miss**: this music rarely leaves room after a hit), so the same rule was run on the
whole 62-track pool: 603 clear bright onsets, **36 metallic hits** from 15 tracks.

| Quantity | Value |
| --- | --- |
| Partials per hit | p10 4, median 5, p90 8 |
| Lowest partial | p10 1390, median 4311, p90 8188 Hz |
| Ratios to the lowest | p10 1.19, median 2.15, p90 4.88 |
| Partial T60 | p10 0.09, median 0.17, p90 0.43 s |
| T60 against frequency (log-log slope per hit) | p10 −0.71, median 0.02, p90 0.58: no common law |
| Spread of ln T60 within a hit | median 0.30 (decays differ by about ×1.35 per partial) |
| Centroid, first 50 ms | p10 1.2, median 3.1, p90 6.8 kHz |
| Even spacing (28 hits with 5+ partials) | ≥ 0.9 (FM-like): 4 %; ≤ 0.6 (modal): 75 %; median 0.57 |
| Even spacing without the decay and inharmonicity gates (239 clear bright onsets with 5+ peaks) | ≥ 0.9: 6 %; ≤ 0.6: 74 %; median 0.50 |
| Why the other 567 clear bright onsets were not metal | fewer than 4 peaks 305, peaks not decaying as exponentials 180, harmonic 82 |
| Repeats of one sound (3+ in a track) | 1 group: 0.3 cents, T60 3 %, centroid 2 %, level 0.5 dB |

**Voice model: modal.** Three hits in four have partials off any even spacing (bars,
plates, bells), each partial decays on its own exponential with its own rate, and
there are few of them (≤ 8 at p90). That is what `nxs_dsp::modal` (Whiskers' phasor
bank) does, retunable without clicks and cheap: 8 modes are two `F4` lanes. FM or
ring modulation would put the partials on even spacings, which only 4 % of hits show,
and only 6 % of all clear bright hits with 5 or more peaks, gates removed.

**Per-hit variation: bounds from the literature, not the music.** The single repeated
sound in the pool repeats almost exactly (a sample played again), so the music gives
no variation to copy. The bounds come from how real metal varies:

| What varies per hit | Bound at Vary 100 % | Source |
| --- | --- | --- |
| Each mode's frequency | ±0.6 % (±10 cents), independent per mode | ST: strike side moves modes ≤ 0.6 % |
| Whole-hit pitch (a harder blow) | ±1 semitone | RF: up to 3 semitones on large gongs; bounded at 1 (**E**: beyond it reads as a melody) |
| Each mode's T60 | ±30 % | EB: the suspension alone moves α by ~30 % |
| Mode levels (strike position) | ±6 dB | **E** (ST: side B loses f1 entirely, so large changes are physical) |

The per-hit spectral distance test: at Vary 0 every hit is bit-identical; at Vary
100 % the fingerprint distance (`rhythm::distance_db`) between hits of one setting is
at least 0.5 dB (they do vary) and at most 6 dB (`SAME_SOUND_DB`: still the same
sound), for the median and the 95th percentile over 200 hits.

## 6. Design proposed for approval

### Reuse (nothing third)

| Piece | From | How |
| --- | --- | --- |
| Kick and Snare voices (machine ends: swept sine with click; tuned body with wires) | Boots & Cats Machine `boots.rs`, `cats.rs` | moved into `nxs-dsp` with a bit-exact test against B&C, as Nine Lives did; a `reseed(hash)` per hit added (B&C keeps its free-running noise) |
| Metal voice | Whiskers' `nxs_dsp::modal` bank and `nxs_dsp::materials` | a new material set from the cited tables (CA bell, ST triangle, BR splash, PB tube) |
| Blip | `nxs_dsp` oscillators (PolyBLEP/MinBLEP) | a short pitched pulse |
| Sample-exact clock | B&C `clock.rs` | moved into `nxs-dsp`, extended to rolls and per-lane steps |
| Counter-based hash | Schrödinger's private splitmix64 | moved into `nxs-dsp` (`hash`), bit-exact test against Schrödinger |
| Output ceiling | B&C's memoryless cubic soft clip | moved; zero latency, so steps stay sample-exact |

A plugin crate can't be a wasm dependency (export symbols collide), hence the moves.
Every random choice re-seeds noise and oscillator phases from the hash at the hit, so
nothing depends on how many samples ran before: that is what makes block-size and
jump identity possible.

### Parameters (ranges from §4 and §5; **E** where nothing was measured)

Per lane (Kick, Snare, Metal, Blip), 13 sequence params:

| Param | Range | Default | Why |
| --- | --- | --- | --- |
| Steps | 1–32 | 16 (Kick 16, Snare 12, Metal 7, Blip 11: lopsided by default) | brief |
| Hits | 0–Steps (Euclidean) | 4 / 3 / 3 / 4 | brief |
| Rotate | 0–31 | 0 | brief |
| Rate | 1/8, 1/16, 1/32 and triplets | 1/16 | lanes of different lengths need a step length; **E** |
| Chance | 0–100 % | 100 % | brief |
| Swing | 50–75 % | 50 % | measured 49.7–53.3 %; 75 % kept as B&C's ceiling |
| Push/Drag | ±25 ms | 0 | about 2.5 × the measured on-grid spread (SD 5.5–14.4 ms, median 9 ms) |
| Level | −inf…+6 dB | 0 dB | |
| Roll Chance | 0–100 % | Kick 0, Snare 20, Metal 10, Blip 0 % (**E**) | brief |
| Repeats | 2–16 | 4 | measured median 4, p95 10–11, rare to 34 |
| Roll Rate + Roll Sync | Sync on: 1/32, 1/48, 1/64, 1/96, 1/128; Sync off: 6–45 ms | Sync off, 14 ms | measured gaps p5..p95 6.0–44.7 ms, median 14.1 ms, *not* on note values; synced kept for 1/64 ratchets (the brief) |
| Curve | −1…+1: last/first gap 0.5…2× (geometric) | 0 (steady) | measured ratio p5 0.57, p95 2.04, median 1.00; geometric and linear fit about equally (148 / 129), geometric chosen for a closed form symmetric in speed-up and slow-down |
| Roll Pitch | ±12 semitones over the roll | 0 | **E**: not measured |
| Roll Decay | 5–100 % of the hit's length inside a roll | 50 % | **E** |

Per voice (sound): Kick Tune, Decay, Punch; Snare Tune, Decay, Snap; Metal Material
(Bell, Triangle, Splash, Tube), Tune, Decay (0.05–1 s, default 0.17 s: measured
median T60), Vary (0–100 %: the §5 bounds); Blip Tune, Decay, Shape.

Global: Seed (0–9999), Mutate (0–100 %, default 40 %, **E**: consecutive bars measure
0.75–0.96 of the distance between unrelated bars, with no same-loop floor), Lock
(Off/On) and Lock Bar (a stepped param the UI writes with the current bar, so a
render or a fresh instance sees the frozen bar; Lock switched on by automation with
Lock Bar never written freezes bar 0, the song start's mutation), Bar (beats, 1–16, default 4: the DSP
has no time signature), Level. The shared envelope block (8 params). About 80 params.

### Envelope: one shared block

One block, called Shape, multiplies every hit (as in B&C), with its gate open from a
hit to that lane's next hit. One per lane would add 24 params and three more envelope
panels to a page that already holds four lanes; the drums' timbre is in each voice's
own Decay, and the envelope's job here is gating (tight drill'n'bass gates are a short
decay and low sustain on all lanes at once). An `EnvelopeView` (`env-<base>`) shows
all 8 voice slots (2 per lane). Knobs moved live show modulation: each lane's Tune
(Roll Pitch ramp) and the Metal Decay (Roll Decay).

### Notes

The machine plays from the transport by itself; notes are performance switches. Held
while playing: C1, D1, F#1, A#1 (36/38/42/46, B&C's keys) force rolls on that lane's
next hits (a fill; velocity sets the roll's level), and C2, D2, F#2, A#2 mute the lane.
Both take effect from the next step, since a note arrives only at block start.
Stopped: a key plays the lane's sound once (audition). Start/stop by note is rejected:
it duplicates the transport and breaks "same position, same output". Bit-identity is
proven without notes; with notes, the effect is quantised to steps, so it can move by
one step only when the host's block boundary straddles one.

### Transport, realignment, rolls

- **Realign from position.** Lane step k sits at song time k × Rate from the song
  start; its pattern index is k mod Steps. Nothing counts along on its own, so a
  stop, loop or jump realigns at the next block (B&C's clock rule).
- **Hash.** Every choice is splitmix64(Seed, bar, lane, k, purpose), with bar =
  floor(position / Bar). Lock replaces bar with Lock Bar and k with k mod (steps per
  bar), so the frozen bar repeats.
- **Rolls in closed form.** A roll leads *into* its step: n hits over (n−1) × Roll
  Rate ending exactly on the step's time T (in quarters). With gap ratio r per hit
  (r = ratio^(1/(n−2))), t_j = T − g₁·(r^j − r^(n−1))/(1 − r) (r = 1: equal gaps), so
  j = n−1 gives T exactly. Computed in song time every block, the last hit stays on
  the grid across tempo changes and bar lines (a roll belongs to its target's bar).
  (In the music, roll endings fall on the grid only at chance level; here they land
  on the lane's step by the brief's choice, and Push/Drag moves that step.)
- **Choke and voices.** Each roll hit hands the lane's voice to a fresh slot and fades
  the old one (Whiskers' handover, a few ms, no click). Lane hits that fall inside a
  roll's span are absorbed; the target hit is the roll's last. 2 slots per lane, 8 in
  all.
- **Jumps.** After a jump the plugin renders every hit and roll hit at or after the
  new position exactly; hits that began before it are not reconstructed. The test
  compares a jump with straight-through rendering from the jump point onwards, after
  each lane's first new hit (every older voice is choked by then).

### Worst case, budget, ceiling

Four lanes rolling 16× at 1/64 at 180 BPM (the brief), and the real extreme of the
range, 16× at 6 ms free: at most 2 sounding slots per lane whatever the rate (each
hit chokes the last), so 8 voices (Metal: 8 modes per slot, 4 `F4` lanes); faster
rolls only add hit starts. The budget is measured at the 6 ms extreme. Budget,
in `make check` with `cpuLimit`/`reportCpu`: ≤ 4 % of real time at block 4096 and
≤ 15 % at block 1 (B&C measured 2 % / 10 % with more voices). The sum runs through the
bounded cubic soft clip: the output never exceeds −0.5 dBFS (**E**, tested).

### Cat, names, icon

A tin-plated tabby on a hot tin roof: it can't keep its paws still, so it drums
rolls. Gunmetal and chrome, white-hot eyes, molten orange to cyan neon. Names:
**Hot Tin Roof** (preferred), **Clawbreak**, **Kneadle**. Icon sketch:
`docs/rhythm-machine/icon-sketch.svg` (checked by eye at 260 and 44 px).

### Display

A `.nxs-display` with four concentric rings, one per lane (its Steps as dots, hits
lit, a playhead), roll bursts lighting as an arc that fills hit by hit. Buffer
`lanes`: per lane the step, the pattern (32 floats) and the roll in progress; under
200 floats. Hand-drawn steps through `data-nxs-sequence` are offered per lane as
"Drawn" next to "Euclid" (stored in custom state, which offline renders receive).
