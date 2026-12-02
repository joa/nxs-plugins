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
