# Cathulhu: report

This closes every pending item of [design.md](design.md), with the number behind each
claim. **Missed** marks a gate that failed. §11 of the design lists everything that
changed after registration, and the next section says where held-out data influenced
the design.

## How held-out data was used (read this before the numbers)

The thresholds and defaults were fitted on the dev half alone: θ_note, the
off-harmonic margin, and the E3 defaults. Two design steps, however, were prompted by
looking at held-out sounds:

1. **The tier rules.** The redesign in design §11 (two harmonic shares, the bell rule,
   pitch plateaus, the 30 Hz floor) came from a 60-note sample drawn across both halves.
   Only the thresholds were then fitted on dev.
2. **The onset pass.** The temporal refinement and the onset breakpoints were designed
   after the first held-out run, by inspecting held-out notes (an electronic and a
   synthetic bass). The gates were then run again.

The held-out numbers below are therefore not fully blind. For comparison, the first
held-out run, before the onset pass (acoustic and electronic notes):

| | First run | After the onset pass |
| --- | --- | --- |
| Root MR-STFT | 1.85 | 1.81 |
| Root LSD | 6.75 dB | 7.09 dB |
| Root attack error | 13.4 ms | 14.1 ms |
| Root smear error | 14.8 ms | 11.5 ms |
| ±12 against the sampler, MR-STFT | better in 12/16 and 14/18 | 13/16 and 14/18 |
| Velocity LSD | 7.34 dB | 7.47 dB |
| Mallets: root attack | 9.4 ms | 1.4 ms |
| Mallets: root smear | 8.6 ms | 1.3 ms |

The onset pass sharpened the mallets' attacks and the notes' smear (14.8 → 11.5 ms),
but not the notes' attack time, and it cost 0.3 dB of root LSD. It changed no gate's
outcome.

How to reproduce:

- `make check` runs the gates that need no data: Phase A, the metrics, parity, CPU,
  aliasing and state.
- The NSynth and FMA gates need `~/data/cathulhu`:
  - `tools/cathulhu/gates.sh` runs the held-out gates;
  - `tools/cathulhu/eval.mjs fit` the E3 fits;
  - `tools/cathulhu/reference-export.mjs` followed by `reference.py` is E4;
  - `tools/cathulhu/neural.mjs` with `neural.py` is E5;
  - `tools/cathulhu/tiers.mjs` is E1.

NSynth is **16 kHz**, so none of the NSynth numbers say anything about content above
8 kHz. The test split is divided by instrument (`tools/cathulhu/split.json`): 32 dev
instruments fit every default and threshold, and 21 held-out instruments run the gates.
The unequal halves come from alternating within each family.

## Summary: what passed and what missed

| Phase | Passed | Missed |
| --- | --- | --- |
| A, analyser (synthetic) | all 7 gates | none |
| E4, references | f0 vs pyin (2.8 c); harmonics vs sms-tools | none |
| E1, tiers on NSynth | 79 % on held-out notes | no gate was registered; the misses are listed |
| B, H notes | f0 at the root and at ±12/+24; beats the sampler on MR-STFT at ±12 (13/16, 14/18) | root vs anchor, root LSD, attack, smear; LSD vs the sampler at ±12; ±24; f0 at −24 |
| B, velocity | | LSD vs the gain-only recording (1/73) |
| B, C chords | | root, +12, and LSD at −12 |
| B, I mallets | attack and smear at the root | everything else |
| B, N hits | all three | none |
| B, G loops | LSD (both sets); onsets on NSynth sequences; MR-STFT on FMA mixes | MR-STFT on the sequences; onsets on mixes |
| C, plugin | parity, aliasing, state, faults, CPU, layout | none |
| D, listening | the kit is built | **no results yet**: it needs producers |

The short version:

- **Notes.** As an instrument, a learned note plays in tune (median f0 error 3.9 cents
  at the root, 5–10 cents an octave away). Away from the root its time structure is
  closer to the real recording than a sampler's.
- **The codec.** It is coarse. At the root it is further from the original than a
  3.5 kHz low-pass, and its fine spectrum (LSD) is worse than a resampled recording's.
- **Velocity and chords** don't beat the sampler.
- **Loops** come back recognisable but loose, as the description says.

## Phase A: the analyser (synthetic signals, `make check`)

| Gate | Tolerance | Measured | |
| --- | --- | --- | --- |
| A1 f0, 55/110/440/1760 Hz | ≤ 1 cent | ≤ 0.001 cent | pass |
| A1 harmonics above −40 dB | ≤ 0.5 dB | ≤ 0.00 dB (worst) | pass |
| A2 B ∈ {0, 1e-4, 1e-3} | 10 % (2e-5 at 0) | 0, 9.90e-5, 1.000e-3 | pass |
| A3 vibrato ±50 c at 5 Hz | ≤ 5 c RMS | 0.16 c RMS | pass |
| A4 bell, 8 partials | all found, ≤ 2 c, decay ±10 % | all found, ≤ 0.03 c, decay exact to 0.01 dB/s | pass |
| A5 noise bands (steady, exponential, gated) | ≤ 1.5 dB; envelope ≤ 1.5 dB RMS | worst band 0.67 / 0.91 / 1.11 dB; envelope 0.60 / 0.61 / 0.62 dB RMS | pass (a first run on 1.2 s signals missed by 0.09 dB, design §11) |
| A6 chords, 30 mixed from known notes | every note ≤ 20 c in ≥ 90 % | 29/30 (97 %); the miss is an octave stack, [0, 4, 7, 12] on 57: the octave went unfound | pass |
| A7 tier, 20 per class | ≥ 90 % per class | H 20, I 19, C 20, N 20, G 20 | pass |

These signals are clean, so A1–A4 measure the estimator, not robustness. Robustness is
measured on NSynth in E1, E4 and Phase B.

**The metrics, checked on signals with known answers before use:**

- MR-STFT is 0 for identical signals, |1 − g| + |ln g| within 2 % for gains of 0.5 and 2,
  and rises monotonically with added noise.
- LSD reads 6.02 dB for a 6 dB gain.
- Attack time is 0.8 T within 1.5 ms for linear ramps of 10, 50 and 200 ms.
- Smear on noise bursts with a Gaussian edge matches the noiseless edge within
  max(1 ms, 10 %), and 1.687 σ within 5 % for σ ≥ 10 ms.

## E1: which tier the analyser picks for real sounds

Every NSynth example is one note, so the expected tier is H, or I for mallets.

- **Dev, fitting.** 145 of 206 with the registered rules. θ_note = 0.4 and the
  off-harmonic margin of 0.15 were then fitted on dev alone: 174 of 206 (84.5 %).
- **Held-out, with the rules frozen.** 213 of 271 (78.6 %):

| Family | Tiers chosen (held-out) |
| --- | --- |
| bass | H 45, N 8, G 6, I 2 |
| brass | H 9, G 7, C 3 |
| guitar | H 45, I 5, N 4 |
| keyboard | H 41, I 3, G 1 |
| mallet | I 4, H 3 |
| organ | H 33, G 5, C 4 |
| reed | H 16, C 1 |
| string | H 17, N 4, C 3, G 2 |

The misses are mostly:

- synthetic or electronic basses with moving filters or noise, whose harmonic share is
  under 0.4;
- very low notes (below about 35 Hz);
- a few notes taken for chords, where multi-f0 found unrelated sources (detuned
  oscillators, strings with strong body resonances).

A wrong tier never refuses a sound: it still plays, just less well. The UI shows the
tier and lets the producer learn the sound again as another one.

## E3: what moves under transposition and velocity (dev half, 106 note pairs)

| | Measured | Shipped |
| --- | --- | --- |
| E3a attack time vs pitch | log₂(attack ratio) = −0.28 × octaves (n = 87). A sampler would be −1, fixed time 0. | Fixed time (0): 0.28 off, where a sampler is 0.72 off. Scaling it by ratio^−0.28 is not built. |
| E3b formant follow α (LSD-optimal, 0…1) | median 0.9. By family: bass 1, flute 1, organ 1, mallet 1, guitar 0.9, keyboard 0.9, brass 0.7, string 0.5, vocal 0.5, reed 0.1 | Formant Follow default 0.9 |
| E3c noise colour β | 0 in 61 of 92 pairs (0.25: 12; 1: 15) | noise stays put (β = 0) |
| E3d B against pitch | **not run** | B is kept as learned |
| E3e velocity | Gain: λ = −0.02 (n = 556), because NSynth is level-normalised per note, so gain can't be measured. Tilt: +0.47 dB/oct per 6 dB of velocity (median, n = 556, IQR 0 to 1.8). | gain ∝ velocity (a convention, not a fit); tilt 0.47 |

Reading E3b: for most NSynth instruments, the timbre tied to the harmonic number
predicts a transposed note better than a fixed formant envelope does. Many NSynth
instruments are multisampled or synthetic. Only reeds, voices and strings show fixed
resonances. So most of what Cathulhu gains over a sampler cannot come from formants. It
comes from time: the model keeps the note's own length, attack and noise colour,
instead of speeding them up or slowing them down.

## E4: independent references (112 held-out notes, H tier)

| | Gate | Measured | |
| --- | --- | --- | --- |
| f0 against librosa pyin, median per note | ≤ 10 cents | 2.8 cents (109 notes with voiced frames; 82.6 % of notes ≤ 10 cents) | pass |
| First 10 harmonics against sms-tools harmonicModel, median per harmonic | ≤ 2 dB | 0.008 – 0.075 dB | pass |

Both harmonic estimators are interpolated peak pickers on a windowed STFT. Their
agreement therefore shows that the implementation is right, not that the method is.
pyin is a different method (probabilistic YIN), so the f0 agreement is the stronger
check.

## E5: neural decoder or parametric model (12 held-out notes, equal bytes)

The setup:

- The neural side is an MLP from time (Fourier features) to the analyser's full-rate
  frame table, with 8-bit weights. Its hidden width is chosen so it fits the parametric
  model's byte count, 1.8–45.6 KB per note.
- Both sides are rendered by the same synth, at Follow 0.5.

| Median MR-STFT | Parametric | Neural | Neural better in |
| --- | --- | --- | --- |
| root | **1.28** | 2.42 | 0 / 12 |
| −12 | 2.60 | **2.41** | 5 / 12 |
| +12 | **2.63** | 3.61 | 1 / 12 |

The rule was that the neural decoder ships only if it is ≥ 5 % better at the root and at
±12. **The parametric model ships.** It is 47 % better at the root and 27 % better at
+12; the neural decoder is 7 % better on the median at −12. One reading of the −12
result: a decoder that smooths the table generalises a little better downwards. It is
not built.

## Phase B: model and synth on held-out data (packed wasm)

All Phase B numbers come from the packed wasm at 16 kHz, Formant Follow 0.9, Hold off.
Each candidate is aligned to its onset and level-matched to the reference over their
common span. The sampler is windowed-sinc resampling of the learned recording. Its span
is T/r, so a sampler running out early is never counted against it.

### H, notes (21 held-out instruments, 3 roots each)

Acoustic and electronic instruments: 50 roots, of which 37 were learned as H (also
c 6, I 4, G 3).

| | Gate | Measured | |
| --- | --- | --- | --- |
| Root MR-STFT | below the 3.5 kHz anchor | median 1.81 against the anchor's 1.40; below it in 16 of 50 | **missed** |
| Root LSD | ≤ 6 dB | 7.09 dB | **missed** |
| Root f0 | ≤ 10 cents | 3.9 cents | pass |
| Root attack error | ≤ 10 ms | 14.1 ms | **missed** |
| Root smear error | ≤ 10 ms | 11.5 ms | **missed** |
| ±12 against the sampler | median MR-STFT **and** LSD lower; ≥ 60 % of pairs | −12 (n 16): MR-STFT 2.54 vs 2.97, better in 13 of 16; LSD 6.85 vs 4.99, better in 5 of 16. +12 (n 18): MR-STFT 2.38 vs 2.85, better in 14 of 18; LSD 10.47 vs 9.28, better in 10 of 18. | **missed** (passes on MR-STFT, fails on LSD) |
| ±24 against the sampler | as ±12 | −24 (n 4): MR-STFT 3.16 vs 4.13, better in 3 of 4; LSD 9.45 vs 9.66, better in 1 of 4. +24 (n 18): MR-STFT 3.29 vs 2.84, better in 9 of 18; LSD 7.85 vs 8.33, better in 4 of 18. | **missed** |
| f0 away from the root | ≤ 10 cents | 5.3 (−12), 7.8 (+12), 9.3 (+24), 12.6 (−24) cents | pass at ±12 and +24; **missed** at −24 |

Synthetic instruments, 9 roots (5 learned as H):

- Root: MR-STFT 2.24 against the anchor's 0.92, LSD 3.98 dB, f0 1.4 cents.
- Cathulhu loses to the sampler at every distance on LSD, and at ±12 on MR-STFT.
- f0 errors of 154 and 1985 cents at +12 and +24 are octave confusions: YIN on 2–3
  harmonics at 16 kHz.

**By the tier each root was learned as** (acoustic and electronic; the pooled rows above
mix them):

| Learned as | Roots | Root MR-STFT (anchor) | Root LSD | −12 vs sampler, MR-STFT / LSD | +12 vs sampler, MR-STFT / LSD |
| --- | --- | --- | --- | --- | --- |
| H | 37 | 1.78 (1.46) | 6.35 dB | 2.54 vs 2.95, 12/15 / 6.85 vs 4.99, 5/15 | 2.37 vs 3.16, 9/11 / 10.47 vs 9.28, 6/11 |
| c (taken for a chord) | 6 | 2.04 (1.40) | 8.20 dB | ±12 pooled (n 5): MR-STFT 2.48 vs 2.79, 4/5; LSD 9.96 vs 8.92 | |
| I | 4 | 3.30 (1.32) | 11.13 dB | ±12 (n 1): MR-STFT 3.55 vs 1.45 | |
| G | 3 | 1.67 (4.13) | 10.81 dB | ±12 pooled (n 2): MR-STFT 1.66 vs 1.92, 2/2; LSD 10.79 vs 13.38 | |

The H tier alone misses the same gates as the pooled notes: it wins on MR-STFT and loses
on LSD. A note that was taken for a bell (I) is the worst case.

**What this says.** Away from the root, Cathulhu is closer to the real note than the
sampler on the multi-resolution STFT distance: in 13 of 16 pairs at −12 and 14 of 18
at +12. That distance weighs time structure: attack, length, how the note decays. On
the log-spectral distance, which weighs the fine spectrum frame by frame, it is
further away, because the resynthesis is less exact than a resampled recording. The
root numbers say the same: as a codec, the model is coarser than a 3.5 kHz low-pass.
The pre-registered gate asked for both distances, and it is **missed**.

### H, velocity (held-out acoustic and electronic, 73 pairs)

| | Gate | Measured | |
| --- | --- | --- | --- |
| LSD at the other velocity | below the gain-only recording | 7.47 vs 2.78 dB, better in 1 of 73 | **missed** |
| The measured tilt, on vs off | (diagnostic) | 7.48 vs 7.48 dB median; on is better in 44 of 73 | |

The gate compares a resynthesis with the recording itself, so the model's own error at
the root (about 7 dB LSD) decides it before velocity does. The velocity tilt helps
slightly more often than not, but it doesn't move the median.

### C, chords (40 chords mixed from held-out notes)

E2:

- **Multi-f0** found every note within 50 cents in 20 of 40 chords (gate 80 %).
- **MR-STFT**, taken apart against as one:

| Distance | Taken apart | As one | Sampler |
| --- | --- | --- | --- |
| root | 1.89 | 1.86 | |
| −12 | 2.55 | 2.45 | 2.91 |
| +12 | 2.63 | 2.69 | 1.97 |

Neither coding is ≥ 5 % better, so **chords are coded as one sound**.

The C gate, as one sound:

| | Measured | |
| --- | --- | --- |
| Root | MR-STFT 1.86 against the anchor's 1.39; LSD 7.55 dB | **missed** |
| −12 (n 21) | MR-STFT 2.45 vs 2.91, better in 13 of 21; LSD 8.63 vs 5.48 | **missed** (LSD) |
| +12 (n 20) | MR-STFT 2.69 vs 1.97, better in 4 of 20 | **missed** |

What the user gains or loses with "as one":

- Gains: nothing can go wrong with note detection, and the chord keeps its own beating.
- Loses: each note's timbre moves with the others. Measured against the real notes at
  the new pitch, the chord is worse than a sampler going up and slightly better going
  down on MR-STFT.

"Note by note" is a button under the picture, for chords that multi-f0 gets right.

The tier picked when nothing is forced: C 28, G 6, N 4, I 2 (of 40).

### I, mallets (6 held-out mallet roots, forced to I)

| | Measured | |
| --- | --- | --- |
| Root | MR-STFT 2.94 against the anchor's 1.39; LSD 5.46 dB; attack 1.4 ms; smear 1.3 ms | **missed** (MR-STFT) |
| −12 (n 3) | MR-STFT 3.40 vs 2.09; LSD 8.87 vs 8.48 | **missed** |
| +12 (n 3) | MR-STFT 3.06 vs 2.27; LSD 5.44 vs 3.66 | **missed** |

The sample is small (n = 3 per distance), and NSynth's mallets are mostly marimba-like
bars, which are near-harmonic.

### N, hits (20 synthetic noise bursts, some with body modes)

| | Gate | Measured | |
| --- | --- | --- | --- |
| MR-STFT | below the anchor | 1.66 vs 3.27, below in 20 of 20 | pass |
| Attack error | ≤ 5 ms | 3.3 ms | pass |
| Smear error | ≤ 5 ms | 3.3 ms | pass |

18 were learned as N and 2 as I.

### G, loops and mixes (at the root only)

| | Gate | NSynth sequences (n 10) | FMA mixes, 44.1 kHz (n 20) |
| --- | --- | --- | --- |
| MR-STFT | < 1.5 × the anchor's | 2.35 vs 2.20 (4 of 10 below): **missed** | 1.96 vs 6.60 (20 of 20 below): pass |
| LSD | ≤ 10 dB | 7.84 dB (7 of 10): pass | 9.00 dB (14 of 20): pass |
| Onsets | within 10 ms | median 8.0 ms; 76 of 181 within 10 ms: pass on the median | median 55 ms; 254 of 945 within 10 ms: **missed** |
| Model | | ε 4 dB, 44 KB | ε 8 dB, 46 KB |

Tiers chosen: sequences G 8, H 2; FMA G 17, H 2, c 1.

On mixes, the 3.5 kHz anchor is a weak reference: full-band mixes lose a lot to it,
which is why every FMA clip passes the MR-STFT gate. The onset error on mixes is what a
producer would hear. Drums smear, because a 48 KB model of a 10 s mix ends up with
breakpoints about 25 ms apart (ε 8 dB). The description says loops come back washed and
loose. The first G run read the FMA clips from 30 s into 30 s files (empty) and is
discarded; the numbers above are from the corrected excerpts (10–20 s).

## Phase C: the plugin

| Gate | Measured | |
| --- | --- | --- |
| Parity, wasm against learn.js (note, bell, breath; 0, +7, −12 st; params varied) | −88 to −105 dB (gate −60 dB) | pass |
| Aliasing, 128 harmonics, keys 24–108, 44.1 and 48 kHz | worst folded partial −97.8 dB (gate −90 dB) | pass |
| Polynomial sine | 6e-6 max error (−104.5 dB) | |
| State size, 10 s white noise / a dense 10 s mix | 62 168 / 55 308 bytes of JSON (limit 65 536); the UI checks the size before saving | pass |
| Corrupt, truncated or garbage state (200 rounds wasm, 2 000 rounds native) | keeps its model, no fault, no NaN | pass |
| Empty state | plays the built-in pluck | pass |
| Model swap while notes sound | old voices fade within 20 ms, then the new model plays | pass |
| No allocation in `process` or `onStateChanged` | the harness checks memory growth on every call | pass |
| CPU, 8 voices, heaviest models, Blur and Hold on (block 4096 / 1; ceilings 12 % / 18 %) | H, 128 harmonics: 10.9 / 15.2 %. G, 96 moving lanes: 11.1 / 15.8 % (wasm in Node, this machine, idle) | pass, with under 1 % of margin for G: under load from other work on the machine it read 12.1 % once (other plugins' CPU tests failed in the same run). Getting there took linear frequency interpolation, a lookup table, a cheaper exp and envelope lookup, and skipping silent groups, and a fast log₂ on the amplitude path, down from 24 / 29 % (design §11). If it flakes, the design allows lowering the lane cap (96) |
| UI layout check (`scripts/ui-layout-check.js`, every param at min/mid/max, Sync on/off) | ok, no console errors (headless Chromium) | pass |
| Learning in the page (packed UI in headless Chrome; a 3 s WAV dropped on the display) | decoded by the browser; learned as "a note"; a 5.7 KB state saved through `vstSetCustomState`; header and facts updated; no errors | pass |
| How long learning blocks the page (Node, the same V8; 10 s at 44.1 kHz, a note and a dense mix) | longest freeze 1.3 s and 1.1 s; 19.1 s and 20.7 s in all. The first build froze for 14 s (design §11). | "in chunks" holds; 1.3 s is noticeable |
| Hold (the default) | a held note sustains past the sound's end, and its playhead wanders inside the hold region; with Hold off it runs to the end | tested to work. **How it sounds is not measured.** |
| Note-off, reset, the `env-18` / `voices` / `modulation` buffers, the format's parametric bound (≤ 2 values per oscillator + 24) | as specified | pass |
| `make check` | green: every crate's tests, 85+ node tests, every `.fmx` VALID | pass |
| `make host` | the test host loads the file as VALID, with no faults reported | **partly verified**: no note was played in the host page and the UI wasn't opened in its sandboxed iframe. The native file picker, drag and drop from the OS, and Studio itself are untested. |

## Phase D: listening

`tools/cathulhu/listening/build.mjs` builds a 24-trial blind test into
`~/data/cathulhu/listening/index.html` (10 MB, seed 20261130):

- **MUSHRA:** a hidden reference, the 3.5 kHz anchor, Cathulhu and the sampler. Notes at
  the root and at ±12/±24 for 4 held-out instruments, chords at ±12, NSynth sequences at
  the root.
- **ABX:** Cathulhu against the sampler at ±12, with a preference question.

**No listening results exist yet.** Producers need to take the test. Nothing in this
report claims how Cathulhu sounds to people.

## What did not meet its threshold, per tier

- **H (notes):**
  - root MR-STFT not below the anchor (16 of 50);
  - root LSD 7.09 dB, against ≤ 6;
  - attack error 14.1 ms and smear 11.5 ms, against ≤ 10;
  - LSD worse than the sampler at ±12 and ±24, so the ±12 gate fails even though
    MR-STFT wins;
  - f0 at −24: 12.6 cents;
  - synthetic instruments miss every gate but root f0;
  - velocity: 7.47 against 2.78 dB.
- **C (chords):**
  - multi-f0 found every note in 50 % of chords, against 80 % (so "taken apart" doesn't
    ship);
  - root against the anchor;
  - +12 against the sampler (4 of 20);
  - LSD at −12.
- **I (mallets):** root against the anchor, and ±12 against the sampler, on both
  distances.
- **N (hits):** nothing missed.
- **G (loops):**
  - NSynth sequences: MR-STFT (4 of 10 under 1.5 × anchor);
  - FMA mixes: onsets (median 55 ms; 27 % within 10 ms).
- **Across tiers:**
  - E3d (inharmonicity against pitch) was not run;
  - E3a's measured attack scaling (−0.28) is not built;
  - no listening results.
