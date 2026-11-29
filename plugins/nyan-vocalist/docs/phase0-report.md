# Phase 0: Nyan Vocalist v32 teardown, and the bar it sets

Nyan Vocalist v32 (`Nyan_Vocalist_v32.fmx`, version 1.1.0, 18 params) was unpacked
in an isolated scratch directory and treated as untrusted. The file is not in this
repository; the bench takes its path as an argument.

Every number below comes from the same test script, rendered by the same tool and
measured by the same analyser, for both v32 and the new plugin:

```sh
node plugins/nyan-vocalist/bench/render.mjs <plugin.fmx> plugins/nyan-vocalist/bench/profile-<v32|nyan>.mjs <out>
cargo run --release -p nxs-analysis --example report -- <out>
```

The bench runs the packed wasm in Node, the way the host does. Notes arrive before
`process`, params are written as plain values each block, and blocks are 128 samples
long for the measured clips and 1 to 4096 for the robustness sweep. It flags writes to
host memory, non-finite samples and state reads outside `onStateChanged`.

**The test script:**
- sustained AA, EE and OO at C3, C4, C5 and C6 (1.5 s);
- a legato phrase: C4 E4 G4 E4 C4 sung AA EE OO EE AA, notes overlapping by 30 ms;
- a fast phoneme switch: C4 held, AA → EE → OO every 60 ms, 20 times;
- the plugin at its defaults;
- CPU: 1 and 4 held voices, and 4 voices with the phoneme changing every 50 ms and
  Tenseness sweeping;
- custom-state stress: 20,000 phrase edits;
- a random sweep: all phonemes, random params and notes, and block sizes 1, 4096 and
  random.

**Measurement settings:** Level/Volume 0 dB, no vibrato, jitter or breath, reverb off,
25 ms attack. Without randomness the notes are exactly periodic, so anything between
their harmonics is an artefact. Each plugin keeps its own output stage in the path:
v32's limiter, and the new plugin's soft clip at its default Drive.

## Summary

| Axis | v32 | New | Verdict |
|---|---|---|---|
| Formants, C3, same audio method on both: worst F1–F3 error vs the Peterson & Barney men's vowels (the new plugin's target table) | 69 % (EE F1), and OO has no F2 near 870 Hz; also 63 % off its *own* nominal EE F1 (280 Hz set, 455 Hz measured) | 1.9 % | beaten |
| Formants above C3 | fixed men's values at every pitch: its nominal AA F1 (750 Hz) is 12 % below the women's 850 Hz at C4; EE's F1 at C5 (280 Hz) sits below f0 (523 Hz) | filters exact (0.00 %); audio within 2.7 % at C4 (4.3 % OH, see text); rendered harmonics match the filters' exact response within 0.2 dB at C3, C4 and C5 for every phoneme | beaten |
| Formant bandwidths | B = F/5.5 at every formant: 2.4–4.9× the literature values | the table's values (Hawks & Miller) | beaten |
| Diphthongs, nasals | AY/OY static; MM/NN without a nasal zero | AY/OY trajectories; MM/NN with a pole–zero pair | beaten |
| Aliasing, folded partials at C6 (top note) | −27 to −31 dB | −108 dB | beaten |
| Aliasing, folded partials, all test notes | −24 to −51 dB | −97 to −109 dB | beaten |
| Clicks, fast switch (high band over steady) | +5.9 dB | −2.3 dB | beaten |
| Clicks, legato phrase (high band over steady) | +0.2 dB | −0.1 dB | tie (both clean) |
| Clicks, transient measure (floor 1.0–1.1 dB on steady notes) | 1.2 / 1.7 dB | 1.7 / 1.5 dB | tie (both at the floor) |
| CPU, 1 held voice (% of real time, V8) | 0.69 % | 0.29 % | beaten |
| CPU, 4 held voices | 1.69 % | 0.70 % | beaten |
| CPU, 4 voices, everything moving | 1.69 % | 1.06 % | beaten |
| Memory growth from custom state (20,000 edits) | 17 → 544 pages (+33 MiB) | 96 → 96 | beaten |
| Contract and repo-rule issues | 6 (list below) | 0 (same audit: Wasm 2.0 valid, name section kept, `__stack_pointer` at 65536, `reset` exported, imports only `getStateString` and `hostExposeBuffer`) | beaten |
| UI rule breaks | 6 (list below) | 0: 58 KB, on the kit, no idle animation (redraws only on buffer changes, stars move only while notes sound), text at 18 px or more, no storage; no console errors in the test host | beaten |
| Init time | 0.2 ms | 30.5 ms | **worse**, within budget (3 % of the 1 s limit) |
| Memory after init | 16 pages (1 MiB) | 83 pages (5.2 MiB) | **worse**, within budget (8 % of the 64 MiB cap) |

The last two rows are the cost of building band-limited wavetables in `init`. They're
listed because they were measured, not because they're quality axes.

## Formants

### How v32 decides its formants

The disassembly (`wasm-tools print`, function 25, around line 4430) shows v32's whole
vowel model: one F1/F2/F3 triple per phoneme, compiled in as constants. For example,
AA is 750/1200/2500 Hz, EE 280/2300/3000 and OO 320/800/2250, all close to Peterson &
Barney's men. The model has these gaps:

- **Nothing depends on pitch.** The same men's formants are used at C5. EE's F1 of
  280 Hz then sits below the 523 Hz fundamental, which no singer does. Above about
  C5 sopranos tune F1 to just above f0 (Joliveau, Smith & Wolfe 2004).
- **One Q for every formant.** Function 22 is a state-variable filter whose cutoff is
  clamped to 80–4500 Hz, with Q fixed at 5.5. Bandwidths are therefore F/5.5: AA's
  B1–B3 are 136, 218 and 455 Hz, against 40–57, 44–65 and 93–158 Hz in the table. The
  formants are smeared.
- **Diphthongs don't move.** AY (700/1800/2700) and OY (520/1600/2600) are single
  static midpoints, not trajectories.
- **Nasals have no zero.** MM and NN are just other formant triples.

### Measured on the audio, the same way for both

The reference here is Peterson & Barney (1952), men, which is also what the new
plugin's target table holds at C3 (it used Hillenbrand et al. 1995 until the first
listening test, where Hillenbrand's fronted /u/ and high /i/ F1 were heard as OH and
EH; see `data/README.md`), so the new plugin is being measured against
its own targets and v32 against an outside reference. Measured against its *own*
compiled targets (750/1200/2500, 280/2300/3000, 320/800/2250), v32 is off by
−9/+7/+5 % (AA) and +63/−3/+10 % (EE); for OO, F1 is −5 % and nothing is measured near its 800 Hz F2.

The measurement is Discrete All-Pole modelling of the harmonics (`nxs-analysis`).
It is only trustworthy where the harmonics resolve the formants, which in practice
means C3. That limit is measured in `crates/analysis` (`formants.rs` tests): at C4 and
above, the source spectrum's own shape and the sparse harmonics mislead any audio-only
fit, for v32, for the new plugin and for a real singer alike. At C3, against the
reference vowels (Peterson & Barney 1952, men):

| Vowel | Reference F1/F2/F3 | v32 measured | Error | New measured | Error |
|---|---|---|---|---|---|
| AA | 730 / 1090 / 2440 | 685 / 1279 / 2615 | −6.2 / +17 / +7.2 % | 723 / 1075 / 2460 | −1.0 / −1.4 / +0.8 % |
| EE | 270 / 2290 / 3010 | 455 / 2234 / 3311 | +69 / −2.4 / +10 % | 269 / 2303 / 3066 | −0.5 / +0.6 / +1.9 % |
| OO | 300 / 870 / 2240 | 303 / (none) / 2314 | +1.0 % / F2 missing / +3.3 % | 299 / 863 / 2238 | −0.3 / −0.8 / −0.1 % |

For the new plugin the proof goes further, because its source is known: the tests
divide it out of the harmonics before fitting (`tests/proof.rs`). They also measure
the tract filters directly, which works at any pitch:

| Vowel | Filters at C3/C4/C5 | Audio at C3 (F1/F2/F3) | Audio at C4 (F1/F2/F3) |
|---|---|---|---|
| AA | 0.00 % | −1.0 / −1.4 / +0.8 % | −2.7 / −0.9 / +0.5 % |
| EH | 0.00 % | −1.2 / −0.2 / +0.4 % | −1.0 / +0.9 / +0.3 % |
| EE | 0.00 % | −0.5 / +0.6 / +1.9 % | +1.2 / −0.0 / +0.0 % |
| OH | 0.00 % | −0.5 / −1.4 / +1.1 % | −4.3 / −1.8 / +2.2 % |
| OO | 0.00 % | −0.3 / −0.8 / −0.1 % | −1.2 / −0.9 / +0.7 % |

OH's F1 at C4 (555 Hz) lies 32 Hz from the second harmonic, so the audio fit sees
almost none of that resonance. The filters themselves are exact.

## Aliasing

The measure is power at the exact frequencies where partials above Nyquist fold back
(|k·f0| reflected about fs/2). Unlike total off-harmonic power, it ignores noise.
v32 isn't perfectly periodic even with Flutter and Breathiness at 0: its off-harmonic
energy includes noise below 1 kHz, where no alias can land.

| Note | v32 folded (AA / EE / OO) | New folded (AA / EE / OO) |
|---|---|---|
| C3 | −39 / −51 / −43 dB | −99 / −97 / −103 dB |
| C4 | −35 / −45 / −42 dB | −101 / −102 / −104 dB |
| C5 | −31 / −24 / −26 dB | −104 / −107 / −108 dB |
| C6 | −30 / −31 / −27 dB | −109 / −108 / −109 dB |

The new plugin at 44.1 kHz and C6 measures −94 dB (`tests/proof.rs`). With Drive
turned all the way up it measures −73 to −83 dB: the soft clip's anti-aliasing is
first-order. At the default Drive the bound holds with 14 dB to spare.

v32's peaks sit at 0.80 in every clip, at −20 dB Volume exactly as at 0 dB (scaled).
It hard-limits *before* its volume stage, so turning Volume down never removes the
clipping.

## Clicks

The measure is the high band (above 8 kHz) in 1 ms frames:
- **Over-steady:** the loudest frame during a switch against the 99th percentile of
  the steady sound (the brightest of the vowels involved, held).
- **Transient:** each frame against the loudest frame 3 to 15 ms around it.

Every glottal closure is a bright burst, so neither measure reads 0 on a clean note:
the transient measure's floor is 1.0–1.1 dB on steady vowels for both plugins.

| Scenario | v32 over-steady | v32 transient | New over-steady | New transient |
|---|---|---|---|---|
| Fast phoneme switch | **+5.9 dB** | 1.2 dB | −2.3 dB | 1.7 dB |
| Legato phrase | +0.2 dB | 1.7 dB | −0.1 dB | 1.5 dB |

v32's fast switch overshoots everything its steady vowels produce by 5.9 dB. The
legato phrase and the transient measure are ties at the measurement floor; neither
plugin clicks there.

The new plugin's tests add more scenarios, each held to over-steady below 1 dB:
- Morph at its 20 ms minimum;
- Retrigger mode;
- voice stealing in Poly;
- consonant onsets with Lead 0 and 80 ms.

Morph used to go down to 5 ms, but faster than about 20 ms the resonance change is
itself a broadband transient: +3.4 dB at 15 ms, +6 dB at 10 ms, +12 dB at 5 ms. The
range now starts at 20 ms, which is about as fast as real articulators move.

## CPU

Share of real time at 48 kHz, V8, the same machine, back to back:

| Scenario | v32 | New |
|---|---|---|
| 1 held voice | 0.69 % | 0.29 % |
| 4 held voices (Poly) | 1.69 % | 0.70 % |
| 4 voices, phoneme every 50 ms, tenseness sweeping | 1.69 % | 1.06 % |

Run-to-run spread is about ±5 %. `test.mjs` enforces 0.6 %, 1.6 % and 1.7 % on the
packed wasm: just under v32, with room for slower machines. Natively the plugin is held
to 1.5 % and 4 % (measured 0.31 % and 0.90 %) in `tests/proof.rs`. How the new engine
gets there is in [design.md](design.md).

## Contract and repo-rule issues in v32

1. **Memory grows on the audio thread.** `onStateChanged` (function 15) allocates
   about 1 KiB per call from AssemblyScript's stub allocator, which never frees. 20,000
   state changes grew memory from 17 to 544 pages (§2: allocate in `init`; don't grow
   in the audio path). The 64 MiB cap is reached after about 38,000 changes: roughly
   10 hours of continuous editing at the host's maximum of one update per second. A
   trap then disables the device (§4).
2. **No `reset` export.** The transport stopping or an offline render starting
   doesn't clear tails or voices (§4: "Clear tails and voices"; repo rule:
   instruments clear voices in `reset()`).
3. **No name section and no `__stack_pointer` export.** Upload skips the stack check
   (§2).
4. **Not the shared ADSR.** v32 has its own Attack/Decay/Sustain/Release params in
   ms, on squared curves (repo rule: voices use the shared envelope block).
5. **The limiter sits before Volume** (see Aliasing). Peaks are always clipped at 0.8.
6. **The Phoneme param is ignored by default.** PhraseAdvance defaults to
   Auto-Advance, so the stored phrase (`"6,6,6,6"`, all NN) overrides whatever
   Phoneme says. A user who turns Phoneme hears no change.

Clean in v32: no writes to host memory, no non-finite samples across the sweep, no
state reads outside `onStateChanged`, Wasm 2.0 only (`wasm-tools validate`), and
three exposed buffers (134 floats).

## UI rule breaks in v32

1. **Size.** The UI document is 2,038,470 bytes. It bundles React, lucide icons and
   all of Three.js (about 1.3 MB), and Three.js is never used by the editor.
2. **Idle animation.** `animate-spin` (1), `animate-pulse` (2) and `animate-ping` (4)
   run forever, whether or not anything sounds or changes (repo rule: nothing
   animates while nothing changes).
3. **Unreadable text.** There are 25 labels at 8–11 px, which Studio shows at half
   size (4–5.5 px on screen; the repo rule is to design at 2×).
4. **localStorage fallback.** Storage isn't available in the sandbox (§6); the calls
   are wrapped in try/catch, so they fail silently.
5. **State written during render.** The phrase CSV is written to custom state from
   inside a `useMemo`, so state is sent as a side effect of rendering.
6. **Not the kit.** v32 doesn't use the shared knob or envelope panel (repo rules:
   one visual language, shared envelope panel).
