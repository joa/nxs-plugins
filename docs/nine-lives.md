# Nine Lives: pre-registration

Nine Lives is a planned delay effect (`vst_effect`) in which every echo is reborn:

- Echo 1 is clean.
- Echo 2 is crushed.
- Echo 3 sings a vowel.
- Echo 4 rings like a whisker.
- Echo 5 is thin.
- Echoes 6 to 8 are open (see "Lives").
- Echo 9 is the ghost.

The user draws the path (which life each echo gets) or picks a journey.

This document was committed **before anything was measured**. It holds the questions
the design must answer, with the evidence each answer needs, and a threshold for
every claim. Measurements go in later commits, beside these thresholds, unchanged:

- A threshold that moves after its test first runs is marked **M**, with the reason.
- A decision is marked **D**.
- A miss stays in the table as a miss.

No plugin code is written until the user agrees the plan.

## Terms

- **T**: the delay time, in samples, from Time (free) or a note length at the song
  tempo (synced).
- **Life**: one sound processor that an echo passes through: Clean, Crush, Vowel,
  Whisker, Thin, Ghost and the open ones.
- **Path**: the life assigned to each of the nine echoes.
- **Journey**: a named path, a factory preset.
- **g**: the per-echo gain set by Feedback.

## The three architectures to render

Each one is defined exactly, because they differ in what echo n has been through.

| | A. Multi-tap | B. Cascade | C. Single loop |
| --- | --- | --- | --- |
| **Structure** | One line holds the dry input. Tap n reads x(t − nT) and runs it through life n. | Nine lines of T in series. Stage n = life n(line n(stage n−1)) · g. Every stage's output is a tap. | One line of T, and one life slot in the loop. The life switches each time T passes since the last hit. |
| **Echo n has passed** | life n only | lives 1..n, in order | lives 1..n, but only for hits further apart than the sum of all nine passes |
| **Feedback loop** | none: feed-forward, ends after echo 9 | none, unless echo 9 is fed back into stage 1 (open, see Q8) | yes, every pass |
| **Lives running at once** | 9 (each on its own tap) | 9 (each on its own stage) | 1 |
| **Delay memory** | one line of 9T | nine lines of T, each rounded up to a power of two | one line of T |
| **Weak point** | No rebirth on rebirth: echo 9 is the ghost of the dry, not of echo 8. | Nine lives' CPU. Echo 9 carries every life's colour and aliasing. | With steady input, every echo in the loop gets the same life at once: the idea holds only for sparse hits. |

C is included as the cheap baseline. Its failure on dense input is a hypothesis that
the renders test, not a given.

### Memory

Delay memory for stereo f32. `DelayLine` rounds each line up to a power of two: for
max time T it allocates `next_pow2(T·fs + 4)` samples per channel. Computed, not
measured. Each cell gives loop / cascade / multi-tap.

| Max T | 44.1 kHz | 48 kHz | 96 kHz | 192 kHz |
| --- | --- | --- | --- | --- |
| 1 s | 0.5 / 4.5 / 4 MiB | 0.5 / 4.5 / 4 | 1 / 9 / 8 | 2 / 18 / 16 |
| 2 s | 1 / 9 / 8 | 1 / 9 / 8 | 2 / 18 / 16 | 4 / 36 / 32 |
| 3 s | 2 / 18 / 16 | 2 / 18 / 16 | 4 / 36 / 32 | 8 / **72** / **64** |

The cap is 64 MiB per instance (contract §2). A quarter note lasts 2 s at 30 BPM and
1 s at 60 BPM. So the longest synced time can't follow the tempo down unbounded: it
is clamped in seconds (Q2).

## Lives

The lives come from code already in the repo, moved into `crates/dsp` where they are
not there yet. Each must first earn its place on a life sheet (Phase 0, step 3).

| Echo | Life | Candidate source | Already in `crates/dsp`? | Known risks to measure |
| --- | --- | --- | --- | --- |
| 1 | Clean | none (the delay itself) | – | – |
| 2 | Crush | Caticom `effects.rs` `Crush`: fixed-step round, and hold by integer factor. Cat-a-pult `types.rs` Crush: rails → step relative to the envelope → hold at 2× | no (two versions in plugins) | **Limit cycles in a loop** (below). Aliasing on purpose. DC. |
| 3 | Vowel | Nyan Vocalist `tract.rs`: a Klatt cascade of TPT SVFs, 5 formants, 4 per F4 vector, pipelined | no | Built for a glottal pulse, not broadband input. Peak gain of the formant resonances is well above 1. `LATENCY` is 5 samples. Coefficients update every 16 samples. |
| 4 | Whisker | `modal.rs`: the Mathews–Smith bank, plus Whiskers' materials | bank yes. The material tables are in `plugins/whiskers/src/materials.rs` | Each mode has energy normalisation g = a·√(2(1−r²)), so on-resonance gain grows with decay. It rings past T into the next echo. |
| 5 | Thin | open: `svf.rs` band-pass, `crossover.rs` mid band, or `biquad.rs` matched high-pass and low-pass | yes | Loses level: a target for the loudness match. |
| 6–8 | open | candidates: saturation (`saturate.rs` TanhAdaa, `shaper.rs` triode, diode or fold), dark (`ladder.rs`), wobble (`delay.rs` chorus, as in Sedere's chorus), wide (mid/side) | yes | Aliasing, which builds up through a cascade. Modulation adds pitch drift. |
| 9 | Ghost | open: `fdn.rs` diffusion with high-pass and a level drop, or a reverse read | yes | Ghost's tail goes past T. If it is fed back, the FDN's own loop gain adds to the echo loop's. |

The user chooses lives 5 to 9 from the life sheets. They are not fixed here.

**Stability depends on the kind of life.** One criterion can't cover them all:

- **Linear lives** (Clean, Thin, Vowel, Whisker, Dark, a linear Ghost): the peak
  |H(f)| over a grid of their settings. Peak gains above 1 (formants, modes) are
  normalised by a fixed trim per setting, so that each life's peak |H| ≤ 1.
- **Memoryless curves** (the saturators): the gain |f(x)/x| ≤ 1 at every level
  (tanh, diode and fold are all bounded by |x|; the triode is checked). The life is
  stable if that holds at every level from −60 to +12 dBFS.
- **Quantisers** (Crush): peak |H| doesn't see these.
  - Rounding to the nearest step with loop gain g maps k steps to round(g·k) steps.
    That equals k whenever k·(1 − g) < ½. So the tail never dies: at g = 0.9 it
    sticks at up to 4 steps, which is half scale at 4 bits.
  - The criterion is that the tail reaches **exactly zero**. A quantiser in a loop
    must round its magnitude toward zero (the classic fix for limit cycles), or must
    sit outside the loop.
  - The envelope-relative step (Cat-a-pult) is scale-free. Whether it decays is part
    of the life sheet.
- **Lives with memory past T** (Whisker, Ghost, wobble): the energy they still hold
  is part of the loop's. A long-run test covers them.

## Questions the doc must answer

Each answer will cite its evidence.

| # | Question | Evidence |
| --- | --- | --- |
| Q1 | **Life model:** A, B or C? Echo n is either life n alone or lives 1..n. | Blind ABX of renders (step 4), with each architecture's memory and CPU beside it |
| Q2 | **Memory ceiling:** what are the longest time and the tempo clamp, per sample rate? | The table above with the chosen architecture, and measured linear memory at init at 44.1–192 kHz |
| Q3 | **Path storage:** stepped params or custom state? The default is nine stepped params, "Echo n life" (D: automatable, and presets are param sets). | Param count against 1024. Buffers against 16 / 2048 floats. A preset round-trip test. |
| Q4 | **Time changes:** glide or crossfade, for what the host actually sends | The host recording (step 5), `clicks.rs`, and listening |
| Q5 | **Stereo:** mono-linked, ping-pong, or a width per life? | `stereo.rs`: mono loss, per-band loss, worst window |
| Q6 | **Stability:** loop gain < 1 at every setting | The life sheets' peak gains and their per-class criteria (above), then long feedback runs |
| Q7 | **Per-echo loudness:** a target decay curve that Feedback alone sets, with every life trimmed onto it | `loudness.rs` (BS.1770), measured echo by echo |
| Q8 | **What comes after echo 9:** silence, or the ghost fed back? | Q6 and listening |
| Q9 | **Latency:** lives without latency preferred. Bypass plays the input delayed by the plugin's latency over a 20 ms crossfade. Presets skip Bypass. | Impulse timing per life; Bypass clicks and null |
| Q10 | **reset():** equal to a fresh instance | `scripts/determinism.test.mjs` |
| Q11 | **What moves into `crates/dsp`,** and how the move is proven harmless | Null renders before and after, per plugin |

### A host fact that shapes Q4 and Q10

Contract §4 says `reset()` is called when the transport stops. Repo convention says
reset clears tails and equals a fresh instance. So **pressing stop silences every
echo still sounding**. This is not a choice; the description will say it.

## Thresholds

Each row gives the threshold, the analyser and signal, and what happens on a miss.
Most thresholds come from earlier plugins (cited in the row). New ones say why they
sit where they do.

| Claim | Threshold | Analyser, signal | On a miss |
| --- | --- | --- | --- |
| **Clicks** on every Time, tempo, path, Feedback and Bypass change | transient excess < 3 dB over the steady neighbours, or the high band under −90 dBFS (Cat-a-pult, Final Cat Pro) | `clicks.rs` on a 1 kHz tone, pink noise and a drum stem, with the change between hits and on a hit | Smooth or crossfade that change. No release with a click. |
| **Aliasing**, saturating lives | full drive, −12 dBFS sine: ≤ −55 dB at 2.5 and 5 kHz, ≤ −50 dB at 10 kHz (Cat-a-pult) | `aliasing.rs`, every life alone, then echo 9 of the worst cascade journey | Oversample that life, or keep it out of the cascade. The figure at echo 9 is reported either way. |
| **Aliasing**, Crush | exempt by design (Cat-a-pult); measured and reported | `aliasing.rs` | – |
| **Formant error**, Vowel | F1 and F2 within 5 % of the tract setting's targets, F3 within 8 %, on pink noise; reported on the drum stem | `formants.rs` on the vowel echo alone | Retune the setting or the bandwidths for broadband input. Report it if the analyser can't tell. |
| **Mode pitch**, Whisker | every mode within 0.5 cent of note × cited ratio; T60 within 2 % (Whiskers) | `modes.rs` on the whisker echo of an impulse | Fix it; the material tables are already proven in Whiskers. |
| **Thin's band** | measured −3 dB corners within ±5 % of the stated ones; ≥ 12 dB down an octave beyond each corner | sweep response (new analyser, below) | Fix the filter or restate the band. |
| **Loop gain margin** | worst case over every life's setting grid, times g at maximum Feedback: ≤ −1 dB (0.891) around any loop; for the cascade, per stage | the life sheets' peak \|H\| and the per-class criteria | Normalise the life, or take it out of the loop. |
| **Long feedback run** | 10 min at maximum Feedback on pink noise at 0 dBFS. Output never more than 6 dB over the input peak. After the input stops, the tail is under −120 dBFS within 9T + 20 s and exactly 0 within 10 s more. | sample peak; tail level | Same as above. Denormals: see CPU in silence. |
| **Quantiser tail** | reaches exactly 0 (no limit cycle) within 9T + 20 s at maximum Feedback | Crush alone in a loop, 1 LSB to full-scale impulses | Truncate the magnitude toward zero, or move Crush out of the loop. |
| **Per-echo loudness** | each echo within ±1.5 LU of the target curve (echo n at n·F dB under the dry, F set by Feedback) on pink-noise bursts shorter than T. Median \|error\| ≤ 1 LU. Within ±2.5 LU on the drum stem. | `loudness.rs` integrated over each echo's window [nT, (n+1)T) | Trim that life (a static trim from its sheet). Report the worst echo. |
| **Mono loss** | broadband < 3 dB, every third-octave band < 6 dB (Caticom, Sedere) | `stereo.rs` on the drum stem and pink noise, every stereo mode | Narrow it, or keep the low end mono. |
| **DC** | \|mean\| ≤ −80 dBFS on a steady 100 Hz tone at echo 9 of the worst journey (Cat-a-pult) | windowed mean | DC blocker in the loop or the life |
| **Echo timing** | echo n starts at n·T ± 1 sample (impulse), free and synced, after absorbing each life's latency | impulse onsets | Read the line earlier by that life's latency. The shortest Time is at least the largest life latency. |
| **Dry latency** | 0 samples | impulse | – |
| **Bypass** | bypassed output equals the input delayed by the plugin's latency, bit-exact once the crossfade (20 ms ± 2 ms) is over; clicks as above | null and `clicks.rs` | Fix it |
| **Null after each code move** | renders before and after the move bit-exact, for every plugin whose code moves, on its own test signals | sample-by-sample compare. A different float order is allowed only if explained, and then the null must be ≤ −140 dB re signal RMS. | Revert the move until it nulls. |
| **Scalar reference** | plain f64 reference against the plugin's f32/SIMD, per life and for the core: error ≤ −80 dB re signal RMS (linear lives), ≤ −60 dB (nonlinear at full drive). For Crush, the same quantiser decision on ≥ 99.9 % of samples. | difference RMS | Find the bug, or explain the error and restate it as **M** |
| **Random automation** | fixed seeds (8 seeds × 60 s): random Time, tempo, path, Feedback and Bypass. Blocks 1–4096, at 44.1, 48, 96 and 192 kHz. Always finite. No output above +6 dBFS for input ≤ 0 dBFS. No clicks as above at the step changes. Loop gain within margin. | harness, `clicks.rs` | Fix it |
| **Finite at extremes** | every param at min and max, alone and together. Silence, DC, impulses, +20 dBFS noise. Every block size 1..4096. Host faults on one non-finite sample. | harness | Fix it |
| **Determinism** | bit-exact across block sizes (random, 1, 100 vs 128); reset() equals a fresh instance | `determinism.test.mjs` | Fix it |
| **CPU, total** | worst path (the heaviest life on every echo) at 48 kHz: ≤ 7 % at block 4096, ≤ 12 % at block 1 (Cat-a-pult's effect budget) | `cpuLimit` / `reportCpu` in `test.mjs` | Cheaper lives, or cap how many heavy lives a path may hold |
| **CPU, per life** | ≤ 0.6 % at block 4096, stereo, one instance, 48 kHz; block 1 reported | the same, life alone | Report it, and count it against the total |
| **CPU in silence** | 10, 30 and 90 s into the tail, a block costs what silence before the input cost, within 10 % (dsp-performance.md) | timing | Flush denormals |
| **Memory** | linear memory after init ≤ 48 MiB at 192 kHz (cap 64 MiB) | `memory.buffer.byteLength` | Lower the time clamp |
| **Init** | ≤ 400 ms (Cat-a-pult) | timing | Fix it |
| **UI** | no console errors; `ui-layout-check.js` returns `{ ok: true }`; nothing animates when nothing changes | test host, layout check | Fix it |

## Analysers, validated on known answers first

The existing analysers already have known-answer tests (`clicks`, `aliasing`,
`formants`, `modes`, `stereo`, `loudness`). These are re-run, and their results
recorded, before anything uses them. The new ones get their own tests in
`crates/analysis`, with tolerances fixed here:

| New analyser | Known answer | Tolerance |
| --- | --- | --- |
| Exponential-sweep response (Farina): magnitude | a matched biquad from `biquad.rs` with an exact analytic response; a pure delay | ±0.1 dB from 30 Hz to 0.9·Nyquist |
| Exponential-sweep: harmonic distortion | x + c·x² and x + c·x³ at −30, −12 and 0 dBFS, with exact H2 and H3 | ±0.5 dB down to −80 dB re H1 |
| Peak \|H\| over a grid | a resonant SVF of known peak (Q) | ±0.1 dB |
| Echo segmentation (loudness per echo) | a synthetic echo train with known per-echo gains (−3, −6, … dB) on pink-noise bursts | ±0.1 LU |
| Formants on broadband input | pink noise through a known 5-pole cascade | each formant within 3 %. Otherwise the formant threshold above is reported, not trusted. |
| Null depth | two equal renders (−∞), and a known −140 dB perturbation | exact, ±1 dB |

## Procedure (Phase 0)

1. This commit: questions and thresholds.
2. Validate the analysers (above).
3. **A life sheet for each candidate,** on the code as it stands:
   - exponential-sweep response and harmonic distortion at −30, −12 and 0 dBFS;
   - peak |H(f)| over its setting grid;
   - the DC it adds, and its latency;
   - CPU per sample;
   - how it behaves on broadband input it wasn't built for (the tract expects a
     glottal pulse).

   The sheets are written by examples and run from `crates/analysis` and the plugins'
   `examples/`. Nothing in `crates/dsp` or `plugins/*/src` changes in Phase 0.
4. **Render, don't argue.** Offline prototypes of A, B and C (an example writing WAVs
   to `target/`):
   - signals: impulses, noise bursts, and a few dry stems from the local source;
   - the stem directory is a command-line argument with no default. No path, title
     or audio is committed.
   - The pairs are loudness-matched (±0.5 LU) and given random names.
   - The answer key is written before listening, and kept outside the repo. Only its
     SHA-256 is committed.
   - **ABX:** 16 trials per pair. A difference counts as heard at ≥ 12/16 (one-sided
     binomial, p = 0.038).
   - The user picks the architecture after the ABX, with memory and CPU beside each.
5. **Record the host.**
   - The test host (`worklet.js`) steps tempo at a block boundary, has no loop, and
     calls reset on stop.
   - What Audiotool itself sends through loops, tempo automation and stop/start needs
     a throwaway probe `.fmx` that exposes the transport per block. It is outside
     `plugins/` and never committed, and is built only with the user's OK.
   - Until then, the design must survive an arbitrary jump in position or tempo at
     every block.

## Proof the build must carry

This is planned now and built after agreement:

- the null tests;
- the scalar reference;
- random automation;
- per-life analysis tests (`formants`, `modes`, `aliasing`, the Thin band);
- CPU via `cpuLimit` / `reportCpu`;
- the determinism test;
- blind listening on fixed renders of the final journeys before they ship.

## Results

Measured values go here in later commits, row for row against the thresholds above.

### Analysers (step 2)

The existing analysers' known-answer tests all pass: 51 tests, covering `clicks`,
`aliasing`, `formants` (on pulse vowels), `modes`, `stereo`, `loudness` (EBU Tech
3341/3342 cases), `distortion`, `pluck`, `key` and `wav`.

The new analysers are in `crates/analysis/src/{sweep,echoes}.rs` and `synth::pink`.

| New analyser | Known answer | Tolerance | Result |
| --- | --- | --- | --- |
| Sweep magnitude | 37-sample delay | ±0.1 dB, 30 Hz–21.6 kHz | pass |
| Sweep magnitude | matched bell (1 kHz, Q 4, +12 dB) against its exact digital response | ±0.1 dB | pass |
| Peak \|H\| | TPT SVF low-pass, Q 10 (peak Q/√(1−1/4Q²) = 20.011 dB) | ±0.1 dB | pass |
| Sweep harmonics | x + c·x² and x + c·x³, c = 0.01 and 0.3, at −30, −12 and 0 dBFS, at 100 Hz, 1 kHz and 5 kHz | ±0.5 dB down to −80 dB | pass |
| Echo loudness | pink bursts at −3 dB per echo | ±0.1 LU | pass |
| Echo loudness | one channel against both | 3.01 ± 0.01 dB | pass |
| Null depth | equal renders; a planted −140 dB perturbation | −∞; ±1 dB | pass |
| **Formants on broadband input** | pink noise through a known 5-formant Klatt cascade | 3 % | **missed** |

The formant miss is a bias, not noise: it is the same across four seeds
(`examples/formants_on_noise.rs`).

| Input | F1 | F2 | F3 | F4 | F5 |
| --- | --- | --- | --- | --- | --- |
| Pink noise | +3.3 to +3.8 % | +1.1 to +1.4 % | −1.7 to −2.2 % | −2.9 to −3.5 % | −12.9 to −13.7 % |
| White noise | +4.3 to +4.9 % | +1.7 to +2.0 % | −1.6 to −2.0 % | −3.0 to −3.3 % | −10.2 to −10.9 % |

As pre-registered, LPC formants on broadband input are now **report-only**.

- **M:** the Vowel life is a linear filter, so its formants are judged from its sweep
  response, which is validated to 0.1 dB.
  - Each formant is the local peak of |H| nearest the target.
  - The threshold stays the pre-registered one: F1 and F2 within 5 %, F3 within 8 %.
  - LPC on the vowel echo of pink noise and of the drum stem is reported beside it.
- The unit test pins the measured bias (F1–F4 within 5 %, F5 within 15 %), so a
  change in the analyser shows up.

### Life sheets (step 3)

`cargo run -p nine-lives-lab --release --example life_sheets` writes the full sheets
to `target/nine-lives/life-sheets.txt`. It measures every candidate on the code as it
stands, at 48 kHz, through `tools/nine-lives-lab/examples/common/mod.rs`. That file
only wraps the code; its one choice per life is the settings.

- **D:** the sheets live in a measurement crate, `tools/nine-lives-lab` (examples
  only, so the wasm build links none of it), not in `crates/analysis`. They need
  four plugin crates, and `crates/analysis` must not depend on plugins.
- CPU is native here. The wasm figures come with the build.

| Life (code) | Grid | Peak \|H\| over the grid | Pink −20 dBFS: loudness change | DC | Latency | CPU (native, % RT) | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Clean | – | 0.0 dB | 0.0 LU | – | 0 | 0 | – |
| Crush, Caticom `effects::Crush` | 2/4/8/12 bits × hold 1/4/16 | +3.0 dB, indicative only: a quantiser and a hold are time-varying, so the sweep's deconvolution doesn't strictly apply. The peaks sit just under half the hold rate, where an alias lands on the fundamental. | −20 to +0.6 LU | none | 0 | 0.02 % | **Quiet input vanishes:** at ≤ 4 bits a −30 dBFS sweep comes out as digital silence, and at 2 bits pink loses 18 LU. Mid-tread rounding to a fixed grid. |
| Crush, Cat-a-pult (the whole plugin, every band Crush) | drive 0–48 dB | +4.6 dB | −0.1 to −0.9 LU (level-matched) | ≤ −125 dBFS | 28–37 samples | **2.7–2.9 %** | Its Crush only exists inside a band (emphasis, 2×/4×, crossovers). Nine of them cost about 25 % native. |
| Vowel, Nyan `tract::Tract` (C3 table) | AA, EH, EE, OH, OO | **+31.8 dB** (AA at 731 Hz); EE +13.5 dB | −6.3 (EE) to **+10.3 LU** (AA); AA peaks at +5.7 dBFS from −20 dBFS RMS | ≤ −170 dBFS | 12–14 samples (pipeline 5 + resonance) | 0.13 % | Linear, with no harmonics at any level. Above F5 nothing passes (5 kHz is −58 to −92 dB): it is dark on broadband. |
| Whisker, `modal.rs` + Whiskers materials, A3 | 4 materials × decay 0.3/1.2/4 s | **+25.6 to +40.7 dB** (+42.7 dB at 8 s), on the pitch mode (Metal on its hum, 113 Hz) | +2.2 to +5.7 LU (energy-normalised, as designed) | ≤ −81 dBFS (Metal 4 s) | 1 sample | 0.03–0.07 % | **The sweep agrees with the exact pole response** wherever its window holds the decay: String 4 s +36.7 dB and +36.7 dB, Glass 1.2 s +33.4 dB and +33.4 dB. That is a cross-check of the sweep analyser. |
| Thin, SVF band (`svf.rs`) | 700/1200/2500 Hz, Q 0.7–2 | 0.0 dB | −6.0 to −11.7 LU | none | 0 | 0.04 % | – |
| Thin, phone (matched HP + SVF LP) | 300–3400, 500–2500 Hz | 0.0 dB | −5.8 / −7.6 LU | none | 0 | 0.04 % | – |
| Saturate, `TanhAdaa` (tanh(g·x)/g) | drive 0–36 dB | 0.0 dB (\|out\| ≤ \|in\|) | −1.8 to −17.7 LU | none | 0 | 0.25 % | Odd harmonics only, as expected (H2 ≤ −74 dB). |
| Dark, `ladder.rs` | 400/1500/6000 Hz × k 0/2/3.5 | +9.7 dB (k 3.5) | −4.9 to −20.4 LU | none | 0–2 | 0.05 % | – |
| Ghost, `fdn.rs` (wet only) | RT60 0.5/1.5/3 s | **+21.2 dB** (a line mode at 269 Hz) | −4.8 to −10.2 LU | **−66 dBFS** at RT60 3 s | **1425 samples** (the shortest line, 29.7 ms) | 0.06 % | Its DC misses the −80 dBFS threshold. Its latency must be absorbed into the echo time. |
| Wobble, Sedere `chorus::Chorus` mode I | – | +2.8 dB (comb), indicative only: the moving delay makes it time-varying | −0.6 LU | −71 dBFS | 0 | 0.19 % | A comb from the dry + wet sum. Its DC misses the −80 dBFS threshold. |

**Quantisers in a feedback loop.** D = 250 ms, 20 s, after an impulse of 0.01 or 0.5:

| Quantiser | Loop gain 0.5 | Loop gain 0.9 |
| --- | --- | --- |
| Caticom, 4 bits | 0.01: silent (under half a step). 0.5: **never 0**, stuck at −18.1 dBFS | 0.5: **never 0**, stuck at **−6.0 dBFS** |
| Caticom, 8 bits (hold 1 or 4) | **never 0**, stuck at −42.1 dBFS | **never 0**, −28.2 to −42.1 dBFS |
| Cat-a-pult, drive 24 / 48 | 0.5: exactly 0 from 13.1 s / 8.6 s. 0.01: −240 dBFS but not 0. | never exactly 0: −95 to −207 dBFS (its filters after the quantiser keep a tail alive) |

This confirms the limit cycle predicted in the pre-registration: a fixed-grid
round-to-nearest quantiser can't sit in a loop. The Crush life therefore needs one of:

- truncation of the magnitude toward zero;
- its step set relative to the echo's level, so a quiet echo is not erased (the
  first row's silence);
- or a place outside any loop.

Plus a flush to exactly zero under −120 dBFS.

**What this means for the lives, before any architecture is chosen:**

1. **Resonant lives can't be trimmed by their peak.** Whisker (+41 dB), Vowel
   (+32 dB) and Ghost (+21 dB) would be 20–40 dB too quiet on broadband input. They
   are trimmed by loudness (Q7) instead. So they may only sit where no loop repeats
   them, unless the loop gain is cut by their peak: −42 dB per pass for a Whisker.
   This favours A and B (feed-forward), and C only if it stops after echo 9.
2. **Crush comes from Caticom's code** (0.02 % CPU), reworked as above. Cat-a-pult's
   costs over 100 times as much and only exists inside its band structure.
3. **Ghost's latency (29.7 ms) and DC (−66 dBFS)** and **Wobble's DC (−71 dBFS)** both
   need fixing: a DC blocker, and a read offset in the line.
4. **Vowel is dark** (nothing above about 4.5 kHz) and its loudness swings 16.6 LU
   across vowels: it needs a per-vowel loudness trim.
5. **Lives that move nothing:** Saturate (0 dB peak; levels only fall) and Thin
   (0 dB). They are always safe.

### Render protocol (step 4), fixed before rendering

These are fixed before anything is rendered, so they can't be tuned to favour an
architecture.

**Settings:**

- **Echo time** T = 375 ms (a dotted eighth at 120 BPM).
- **Per-echo gain** g = −3 dB, so the target curve puts echo n at −3·n dB re the dry
  and echo 9 at −27 dB.
- **Output** = dry + every echo. 48 kHz, stereo.

**The journey rendered:**

| Echo | Life | Settings (from the life sheets) | Static trim |
| --- | --- | --- | --- |
| 1 | Clean | – | 0 dB |
| 2 | Crush (Caticom, as it stands) | 6 bits, hold 3 | 0 dB |
| 3 | Vowel AA | C3 table | −10.3 dB |
| 4 | Whisker String | A3, decay 1.2 s | −2.4 dB |
| 5 | Thin phone | 500–2500 Hz | +7.6 dB |
| 6 | Saturate | drive 24 dB | +7.4 dB |
| 7 | Dark | 1500 Hz, k 2 | +14.5 dB |
| 8 | Wobble | chorus I | +0.6 dB |
| 9 | Ghost | RT60 1.5 s, damping 4 kHz | +5.0 dB |

Trims are the negated pink-noise loudness change from the sheets, the same in every
architecture. Crush's 6 bits isn't on the sheet grid; its trim is 0 dB, between the
4-bit (+0.1 LU) and 8-bit (−0.4 LU) rows. Ghost's 29.7 ms latency is not absorbed in
any prototype: echo 9 lands late in all three alike.

**What follows echo 9:** silence in all three. A has no tenth tap, B no tenth stage,
and C's loop gain is 0 after pass 9. Feedback past echo 9 is Q8, left for later.

**The three prototypes:**

- **A:** echo n = gⁿ · trim_n · life_n(x(t − nT)).
- **B:** stage₀ = x; stage_n = g · trim_n · life_n(stage_{n−1}(t − T)); echo n =
  stage_n. Each life keeps ringing past T, and that tail feeds the next stage.
- **C:** one line of T. Loop input z = x + e; e(t) = g · trim_k · life_k(z(t − T)),
  where pass k = 1 + ⌊(t − last hit)/T⌋, and e = 0 for k > 9.
  - **Hit detector:** a fast envelope (instant rise, 8 ms fall) against a slow one
    (25 ms one-pole mean of |x|). A hit is fast > 4 × slow (12 dB) with fast > −50
    dBFS, and is ignored within 50 ms of the last.
  - **One life runs at a time.** The incoming life starts from silence (reset).
  - **A switch is a 10 ms linear crossfade.** The outgoing life's tail is cut there.

**Signals** (rendered 12 s), with the dry from 0.1 s:

- an impulse (0.5);
- one 100 ms pink burst at −12 dBFS RMS;
- 8 s of a drum loop;
- 8 s of a vocal.

The two stems come from the local source. Their directory is an argument, and no
name, path or audio is committed.

**Measured on every render:**

- **Each echo solo, against the target curve.** Each echo's ungated K-weighted
  loudness over the whole render, rendered alone, minus the dry's. Lives that ring
  past T are counted whole this way.
- Peak, DC, and mono loss (`stereo.rs`).
- **B against C** on the impulse and the burst: the null depth. A null under −30 dB
  counts as "the same on isolated hits", and that pair needs no ABX there.
- **Cost:** CPU as the life sheets' sum over the lives that run at once (A and B:
  all nine; C: one, two during a crossfade). Memory from the table above.

**ABX:**

- Only the pairs the measurements leave open: A against B and B against C, on the
  drum loop and the vocal. That is 4 pairs × 16 trials.
- Both files of a pair have the same length and start, and are matched in BS.1770
  integrated loudness to ±0.5 LU. Both peak under 0 dBFS (both are turned down
  together if not).
- File names are random. Which architecture is "a" or "b", and every trial's X, come
  from a seeded draw written to a key file before any listening. Each trial's X is
  its own file, so the player doesn't know the answer.
- The key file stays outside the repo; its SHA-256 is committed.
- A difference counts as heard at ≥ 12/16 (one-sided binomial, p = 0.038). A
  preference is asked per pair after its trials.

### Renders (step 4)

`cargo run -p nine-lives-lab --release --example architectures -- <out dir> <drum loop> <vocal>`
renders and measures every signal. The renders, the ABX set and its key stay in the out
directory, outside the repo.

**Corrections to the protocol, made before any listening:**

- **M: C's pass counter.** The protocol's `1 + ⌊(t − hit)/T⌋` was off by one. Echo n
  leaves the line n·T after its hit, so it is ⌊(t − hit)/T⌋.
  - The first render then switched lives exactly as each echo landed. The outgoing
    life's 10 ms crossfade heard the start of the next echo: echo 1 read +1.8 LU, and
    the B−C null was −2.8 dB.
  - Now the switch ends as the echo lands: `max(1, ⌊(t − hit + 10 ms)/T⌋)`. That
    was a bug in the prototype, not a property of C.
- **M: trims.** The static pink-noise trims can't hold the target curve. With them:

  | Signal | A, worst echo | B, worst echo | B, median \|error\| |
  | --- | --- | --- | --- |
  | Impulse | −8.6 LU | +44.6 LU | 21.4 LU |
  | Burst | −6.5 LU | +25.5 LU | 9.8 LU |
  | Drum loop | −8.9 LU | +27.5 LU | 8.6 LU |
  | Vocal | +6.7 LU | +23.4 LU | 12.6 LU |

  - In B the errors compound. Each trim assumed pink input, but life n hears what
    lives 1..n−1 left.
  - So an ABX on those renders would compare trims, not architectures. For the ABX,
    every echo is put on the curve with an **oracle trim** per render: chosen after
    rendering, from that echo's own loudness.
  - A's taps are scaled after their lives. B's stages are trimmed in order, so the
    next life hears its input at target level. C uses B's trims.

**The oracle trims show what a static trim would have to do.** In dB, per life
(echoes 1–9):

| Signal | A | B (and C) |
| --- | --- | --- |
| Impulse | 0, −4.3, −4.8, +3.3, +11.7, +16.0, +19.6, +0.9, +8.4 | 0, −4.1, −9.9, −13.0, +0.5, 0, +3.1, −0.9, +1.2 |
| Burst | 0, +0.2, −8.4, −2.0, +7.5, +13.9, +14.3, +0.6, +4.9 | 0, +0.2, −10.6, −10.4, +0.5, +3.4, +4.4, −1.2, −0.8 |
| Drum loop | 0, −0.1, −2.6, −11.3, +16.5, +9.3, +9.6, −0.2, −1.2 | 0, −0.2, −4.0, −12.3, +2.7, +0.5, +3.6, +0.1, +2.5 |
| Vocal | 0, 0, −17.0, −7.7, +3.5, +10.6, +8.0, −0.1, 0 | 0, −0.1, −16.9, −8.3, +1.1, +3.8, +6.7, +0.6, +1.4 |

The same life needs trims up to 13 dB apart on different material (Vowel: −4.0 to
−16.9 dB in B). **Q7's answer is therefore an adaptive per-echo loudness match,** a
K-weighted follower on each life's input and output, as Whiskers matches its wet. No
static table can do it. Proving it holds the ±1.5 LU threshold belongs to the build.

**With oracle trims:**

| Signal | A, echo errors | B, echo errors | C, echo errors | Null B−C | Null A−B |
| --- | --- | --- | --- | --- | --- |
| Impulse | 0.0 | 0.0 | ≤ 0.4 LU (echoes 8, 9) | **−30.0 dB** | −7.8 dB |
| Burst | 0.0 | 0.0 | −1.7 / −1.6 LU (echoes 8, 9) | **−27.7 dB** | −6.4 dB |
| Drum loop (C saw 43 hits) | 0.0 | 0.0 | echo 1 **+7.9**, echoes 2–9 **−10.5 to −13.6 LU** | −8.4 dB | −14.3 dB |
| Vocal (C saw 28 hits) | 0.0 | 0.0 | echo 1 +2.0, echoes 3–9 **−7.9 to −12.2 LU** | −6.0 dB | −9.4 dB |

- **C is B on isolated hits, nearly.**
  - The impulse null sits exactly at the −30 dB threshold.
  - The burst misses it (−27.7 dB), so B−C on the burst goes to the ABX after all.
  - The remainder is the tails that C cuts at each switch (Whisker, Wobble and
    Ghost ring past T): echoes 8 and 9 are low.
- **C fails on dense input, as predicted.**
  - Every hit resets the pass, so most of the loop's content plays as life 1 (echo 1
    +7.9 LU on the drums).
  - Echoes 2–9 are 8–14 LU under the curve: on a drum loop or a vocal, the journey
    barely happens.
- **A and B differ in kind** (nulls −6 to −14 dB), as their definitions say.
- **Mix peaks** reach +3.3 dBFS (A, drums) and +1.6 dBFS (vocal), because full-scale
  stems plus nine echoes add up. The plugin's output stage has to handle it. The ABX
  files are matched and kept under −0.3 dBFS.
- **DC:** −65 to −97 dBFS. The renders where it misses −80 dBFS contain Ghost and
  Wobble (life sheets).
- **Mono loss:** ≤ 0.03 dB, as these lives are mono-linked; Q5 is still open.

**Cost of each architecture** (CPU from the life sheets, native, 48 kHz, this
journey; memory at a 2 s maximum time):

| | CPU | Memory, 48 kHz | Memory, 192 kHz |
| --- | --- | --- | --- |
| A multi-tap | 9 lives at once: 0.80 % | 8 MiB | 32 MiB |
| B cascade | 9 lives at once: 0.80 % | 9 MiB | 36 MiB |
| C one loop | 1 life (2 in a switch): ≤ 0.46 % | 1 MiB | 4 MiB |

**ABX set.** Five pairs, 16 trials each:

1. A–B, drum loop
2. A–B, vocal
3. B–C, drum loop
4. B–C, vocal
5. B–C, burst

- Loudness matched to ±0.5 LU and peaking under −0.3 dBFS.
- A seeded draw of a/b and X, and a local player that doesn't know the answers.
- Key file SHA-256, written before any listening:
  `d097fd17d359399f9323acba784bbea8fd4f19e5687a29067a04ab24d3fd9576`.

### Time changes (step 5, partly)

What the test host sends was **read from its source (`worklet.js`), not recorded**:

- a tempo change lands whole at the next block boundary;
- there are no loops;
- stop delivers `reset()` before the next block.

What Audiotool sends through loops, tempo automation and stop/start is still unknown.
Recording it needs the probe `.fmx` (open choice 1).

For the one known event, the echo time stepped from a dotted eighth at 120 BPM
(375 ms) to one at 140 BPM (321.4 ms) on a block boundary
(`examples/time_change.rs`). The echo alone was measured with `clicks.rs` (high
band against its neighbours, −90 dBFS floor). Threshold: 3 dB.

| Follow | 1 kHz sine | Pink | Drum loop |
| --- | --- | --- | --- |
| Jump | **+47.0** | +1.0 | **+15.2** |
| Glide 50 ms | **+12.2** | +0.7 | +1.7 |
| Glide 200 ms | **+16.3** | +0.8 | +2.0 |
| Crossfade 20 ms, linear | +0.5 | +1.2 | +1.7 |
| Crossfade 50 ms, linear | +0.1 | +0.7 | +1.8 |
| Crossfade 50 ms, equal power | 0.0 | +0.7 | +1.7 |

- A jump clicks.
- A glide fails on the sine. While the read position moves, the Hermite read between
  samples puts energy above 8 kHz where the steady echo has none. A glide also bends
  the pitch, by +4 semitones over 50 ms.
- Every crossfade passes. The renders for listening are in the out directory; the
  choice between 20 and 50 ms waits for the user's ears.

### ABX results

Scored against the key file, whose SHA-256 was checked against the committed hash
before scoring. Heard means ≥ 12/16 (one-sided binomial, p ≤ 0.038).

| Pair | Signal | Correct | p | Heard? | Preference |
| --- | --- | --- | --- | --- | --- |
| 1 | A–B, drum loop | 16/16 | < 0.0001 | yes | A (multi-tap) |
| 2 | A–B, vocal | 7/16 | 0.77 | no | none |
| 3 | B–C, drum loop | 16/16 | < 0.0001 | yes | C (one loop) |
| 4 | B–C, vocal | 12/16 | 0.038 | yes, at the threshold | C (one loop) |
| 5 | B–C, burst | 13/16 | 0.011 | **suspect** | not given |

- **D: pair 5 is dropped** by the listener's decision (too long to run). It isn't
  counted, and it won't be re-run.
- **Pair 2 isn't evidence of "no difference".** The listener stopped investing time
  partway through: the vocal pairs took long to tell apart, and there was no
  preference either way. The finding is "no preference, and not worth the effort to
  tell apart", not a measured null.
- **For later listening tests:** sessions must be short, with fewer pairs and
  shorter clips. Long ABX runs aren't done.
- **One listener, no second producer yet.**

## Decisions (2026-12-02, the user)

- **D: architecture A, multi-tap.**
  - Echo n is life n applied to the dry sound, and it is the default.
  - The user heard A against B on drums (16/16) and preferred A. On the vocal they had
    no preference.
- **D: subtler lives, and Restart on hit.** The user preferred C over B on drums and
  vocal, and named both readings of that:
  - **Subtler:** nine lives at full level are too much on dense material.
  - **Restart:** a "Restart on hit" switch lets each new hit start the journey over,
    which is C's behaviour, offered as an option on A.
- **D: every candidate life stays on the path:** Clean, Crush, Vowel, Whisker, Thin
  (telephone band), Saturate, Dark, Wobble and Ghost.
  - Crush is reworked: magnitude truncation, and a step relative to the echo's level.
  - Wobble and Ghost get a DC fix.
  - Ghost's 30 ms is absorbed in its tap.
- **D: no host probe; design blind.** Time follows any jump in tempo or position at
  any block with a crossfade.

Still to agree before building:

- What follows echo 9 (proposed: silence, so nothing loops and Q6 holds trivially).
- The crossfade length (proposed: 50 ms equal power, the best measured).
- How "subtler" is set (proposed below).

**Agreed (2026-12-02):** the build plan as proposed. After echo 9 comes silence;
time changes use a 50 ms equal-power crossfade; Rebirth (0–100 %, default about
60 %) blends each echo's clean copy with its life; Restart on hit is off by default.

## Build

### What moved into `crates/dsp` (Q11)

| Code | From | To |
| --- | --- | --- |
| Crush (bitcrush and hold) | `plugins/caticom/src/effects.rs` | `nxs_dsp::crush` |
| Vocal tract | `plugins/nyan-vocalist/src/tract.rs` | `nxs_dsp::vocal::tract` |
| Phoneme table and its data | `plugins/nyan-vocalist/src/phonemes.rs`, `data/` | `nxs_dsp::vocal::phonemes`, `crates/dsp/data/vocal/` |
| Materials | `plugins/whiskers/src/materials.rs` | `nxs_dsp::materials` |
| Hit detector | `plugins/whiskers/src/excite.rs` | `nxs_dsp::excite` |
| BBD chorus | `plugins/sedere-di-gatto/src/chorus.rs` | `nxs_dsp::chorus` |

- Every plugin re-exports what it lost under the old path, so its own code is
  unchanged.
- The one change in behaviour's reach: `Targets::calibrate` now takes the loudness
  reference as an argument (Nyan Vocalist passes its own `LOUDNESS_REFERENCE`).

**Null test.** `tools/nine-lives-lab/null.mjs` renders the packed plugins from before
the move (a copy of `dist/` taken first) and after it, through one script per plugin
that turns the moved code on. Threshold: bit-exact.

| Plugin | Settings | Result |
| --- | --- | --- |
| Caticom | Crush 3, 4, 8, 12 bits × Downsample 1, 3, 16 (2 bits silences the test notes, so it proves nothing) | 12/12 bit-exact |
| Nyan Vocalist | every phoneme, 0–10 | 11/11 bit-exact |
| Whiskers (materials and the hit detector) | every material | 4/4 bit-exact |
| Sedere di Gatto | Chorus I, II, I+II | 3/3 bit-exact |

### The loudness match (Q7), prototyped

`examples/loudness_match.rs`, multi-tap, on the protocol's journey. Each tap's life is
trimmed so its output is as loud as its input:

- **What is matched:** K-weighted power, summed over both channels, averaged over τ
  with tails and gaps included.
  - The first try matched the mono sum. That read the Ghost's decorrelated stereo
    3 dB low, and Ghost's echo came out +3.1 LU loud on drums.
- **Where it starts:** the trim starts at the life's static (pink) trim.
- **How it moves:** fast down and slow up, and only while the input is above
  −60 dB.
- **Limits:** at most 18 dB above the start and 48 dB below it.

| τ | Down / up, dB/s | Range below start | Burst, worst | Drums, worst | Vocal, worst | Trim spread, drums / vocal | Sine on the whisker's mode |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 s | 60 / 6 | 18 dB | −0.4 | **+3.1** (mono sum) | +1.3 | 2.3 / 5.2 dB | +16.8 dB |
| 1 s | 120 / 12 | 18 dB | +0.5 | +0.5 | −1.2 | 2.4 / 5.2 dB | +12.5 dB |
| 1 s | 240 / 6 | 48 dB | −0.4 | −0.4 | −1.4 | 2.3 / 5.2 dB | +7.5 dB |
| **2 s** | **240 / 6** | **48 dB** | **−0.4** | **−0.4** | **−1.4** | **1.3 / 2.9 dB** | **+7.7 dB** |
| 3 s | 240 / 6 | 48 dB | −0.4 | −0.5 | −1.4 | 1.0 / 2.2 dB | +7.8 dB |
| 3 s | 480 / 3 | 48 dB | −0.7 | −1.0 | **−2.2** | 0.9 / 2.2 dB | +7.4 dB |

- Errors are per-echo loudness against the target curve, in LU. The first four rows
  use stereo power, except the one marked "mono sum".
- **Trim spread** is the trim's 5th-to-95th percentile after 3 s of signal, a measure
  of pumping.
- **The sine** is a 220 Hz sine switched on at the whisker's first mode. The figure is
  the whisker tap's peak over the sine's peak, after the first 50 ms.

**Chosen: τ 2 s, 240 dB/s down, 6 dB/s up, +18/−48 dB around the start.**

- It passes ±1.5 LU with a median ≤ 1 on the burst, the drum loop and the vocal.
- It pumps less than 3 dB.
- **M: on a single impulse it can't match.** The gate opens for one 64-sample chunk,
  so the static start trims decide, and they miss by up to 8.6 LU (life sheets). An
  isolated click is the one input where the echoes don't sit on the curve.
- **M, reported:** a steady sine exactly on a whisker mode peaks 7.7 dB over its
  input once matched (+41 dB unmatched). At echo 4 and the default Feedback, that is
  still 4 dB under the dry. Peaks are reported, not limited (no limiter was agreed).

### The questions, answered

| # | Answer | Evidence |
| --- | --- | --- |
| Q1 | **A, multi-tap**, with Restart on hit as an option (C's behaviour on A) | ABX results, D above |
| Q2 | Longest time 2 s (0.05–2 s); synced times follow the tempo inside that clamp. 33.6 MiB of linear memory at 192 kHz (budget 48, cap 64). | `test.mjs`, memory |
| Q3 | Nine stepped params, "Echo 1" … "Echo 9"; journeys are param sets | `plugin.json`, `test.mjs` (journeys) |
| Q4 | A 50 ms equal-power crossfade between the old and the new time; a change during a crossfade waits for it to end | `proof.rs`: tempo 120 → 140, +0.4 dB transient excess |
| Q5 | **As measured, mono-linked:** every life but Wobble and Ghost plays both channels alike; those two are stereo from a mono source. No ping-pong. | `proof.rs`: mono loss < 0.01 dB broadband and per band, default journey, full Rebirth |
| Q6 | **Moot:** there is no loop. Each echo is a tap on the dry line, and nothing follows echo 9. | Architecture A, D above |
| Q7 | An adaptive K-weighted match per tap and life, starting at a static trim | `proof.rs`: worst 1.2 LU (drums), 1.4 LU (voice), medians 0.7 |
| Q8 | **Silence.** Nothing is fed back, so there is no tail to stop. | D above |
| Q9 | No latency: the dry is never delayed. Lives with latency (Ghost 29.7 ms, Saturate 13 samples) are read that much earlier, so their echoes stay on the beat. | `test.mjs`: echoes within ±1 sample |
| Q10 | `reset()` (transport stop) clears every tap and the line, and plays like a fresh instance; so stopping the song silences the echoes | `determinism.test.mjs` |
| Q11 | Crush, the vocal tract and phonemes, materials, the hit detector and the chorus, every move null-tested bit-exact | the null table above |

**Restart, as built.** A hit (the Whiskers detector, on the mono input) is dated to
its start, `now − hit delay`, because the detector reports it a peak window late. A
tap whose read point lies before the newest hit's start (by more than twice the duck
time) plays clean: its life fades out over a 5 ms linear ramp and back in when the
tap reads past the hit. So in a dense loop every echo stays clean (it nulls against
all Clean), and a lone hit plays the whole journey, exactly as with Restart off.

### Results against the thresholds

Release builds, 48 kHz unless stated. **M** marks a miss or a gap.

| Claim | Threshold | Measured | Where |
| --- | --- | --- | --- |
| Clicks, tempo change | < 3 dB excess | +0.4 dB | `proof.rs` |
| Clicks, life change | < 3 dB excess | +0.0 and +0.3 dB | `proof.rs` |
| Clicks, Feedback, Mix, Bypass jumps (end to end and back) | < 3 dB excess | Feedback +0.2, Mix +1.0, Bypass +0.4 dB (worst of each pair) | `proof.rs` |
| Aliasing, Saturate | ≤ −55 / −55 / −50 dB at 2.5 / 5 / 10 kHz | −76.3 / −68.7 / −54.9 dB | `lives.rs` |
| Aliasing, Crush | exempt, reported | **M, not measured** | – |
| Formants, Vowel | F1, F2 within 5 %, F3 within 8 % | not re-measured: the tract moved bit-exact, and Nyan Vocalist's formant tests run in `make check` | null table |
| Mode pitch, Whisker | 0.5 cent | likewise, from Whiskers | null table |
| Thin's band | corners ±5 %, ≥ 12 dB down an octave beyond | 501 and 2495 Hz; −12.3 and −12.7 dB | `lives.rs` |
| Loop gain, long feedback run, quantiser tail | – | moot: no loop | Q6 |
| Per-echo loudness | ±1.5 LU, median ≤ 1 | drums: worst 1.2, median 0.7. Voice: worst 1.4, median 0.7. | `proof.rs` |
| Mono loss | broadband < 3 dB, bands < 6 dB | < 0.01 dB, both | `proof.rs` |
| DC | ≤ −80 dBFS | worst life −86 dBFS (Wobble), then Crush −91 | `lives.rs` |
| Echo timing | n·T ± 1 sample | holds, free and synced (all Clean); Saturate's peak and Ghost's onset also land on T ± 1 | `test.mjs` |
| Dry latency | 0 | 0 | `test.mjs` (Bypass) |
| Bypass | bit-exact once faded | bit-exact | `test.mjs` |
| Null after each move | bit-exact | bit-exact, every plugin and setting | null table |
| Scalar reference | ≤ −80 dB (linear) | −145.3 dB, the core against an f64 multi-tap delay (all Clean). **M: no per-life f64 references.** | `proof.rs` |
| Random automation | finite, ≤ +6 dBFS out for ≤ 0 dBFS in; 8 seeds × 60 s at 44.1–192 kHz | finite; worst peak +3.6 dBFS (48 kHz, random blocks, 60 s); 2 seeds × 20 s at 44.1, 48, 96, 192 kHz: worst +3.4 dBFS. **M: fewer seeds and shorter runs than registered.** | `proof.rs` |
| Finite at extremes | always finite | every param at min and max, every life; silence, DC, impulses, loud noise | `test.mjs` |
| Determinism | bit-exact across block sizes; reset ≡ fresh | holds | `test.mjs`, `determinism.test.mjs` |
| CPU, total | ≤ 7 % at block 4096, ≤ 12 % at block 1 | worst 4.0–5.0 % (all Saturate) and 8.7–10.3 % (all Whisker) over two runs; defaults 3.0–3.6 % and 7.5–9.1 % | `test.mjs` (wasm in Node) |
| CPU, per life | ≤ 0.6 % at block 4096 | from "all X" minus "all Clean", over nine taps: Saturate 0.44 %, Wobble 0.27 %, Vowel and Whisker 0.26 %, the rest ≤ 0.17 % | `test.mjs` |
| CPU in silence | flat within 10 % at 10, 30 and 90 s into the tail | 30 s and 90 s: within 10 % on the defaults and on all Ghost, Whisker, Vowel, Wobble and Dark (worst +9.5 %, Whisker at 30 s; Ghost +3 % and +7 %). The 10 s window (4–10 s after the input) still holds sounding echoes, so it isn't silence (Ghost +18 %). Min of three 2 s windows, block 128, wasm. | scratch script, not in `make check` |
| Memory | ≤ 48 MiB at 192 kHz | 33.6 MiB | `test.mjs` |
| Init | ≤ 400 ms | 2.3 ms | `test.mjs` |
| UI | no console errors; layout check `{ ok: true }` | no errors from the plugin; `{ ok: true }` at every extreme and Sync state | test host |

**Output peaks.** Echoes add to the dry, as in any delay. On a drum loop peaking at
0 dBFS, the defaults peak at +5.5 dBFS (a plain all-Clean delay at the same settings:
+6.0 dBFS), steady from the second second on, not a start-up transient; the test
host warns "Output went above 0 dBFS". The worst case (a 0 dBFS sine whose period
divides the echo time, so all nine echoes add in phase, Feedback 95 %, Mix 50 %)
peaks at +17.3 dBFS (all Clean: +18.1). **M:** the registered "+6 dB over the input"
was written for a loop; a nine-tap delay can't meet it at high Feedback, and no
limiter was agreed. Output (−24 to +12 dB) is the user's control.

**What the build changed on the way:**

- **Saturate** is the cubic soft clip with ADAA at 2×, not tanh. Tanh with ADAA at 1×
  aliased at −37 dB (5 kHz) and −19 dB (10 kHz). At 2× it passed, but nine echoes of
  it in stereo cost 8.3 % at block 4096. The cubic passes at the same 24 dB of drive
  for 5.0 % (lab: `saturate_aliasing.rs`, `saturate_cost.rs`). Its short halfband
  pair is −1.6 dB at 20 kHz.
- **The CPU test** warms up for 4 s before measuring. With 0.5 s, most taps still
  read silence, which flattered every life and Saturate most (4.9 % against a steady
  8.3 %).
- Taps live on the heap, built one at a time: nine taps of nine lives overflowed the
  64 KiB stack in `new`.

**Misses, all in one place:**

- The match can't fix a single isolated impulse (up to 8.6 LU off the curve), and a
  sine held on a whisker's mode peaks 7.7 dB over its input (above).
- Not measured: Crush's aliasing (exempt), per-life f64 references. CPU in
  silence is measured by a script outside `make check`.
- Random automation ran fewer seeds and shorter runs than registered.
- One listener so far. The final check (three pairs, a journey against Plain
  Delay, 6 s each, blind order) is with the listener.
