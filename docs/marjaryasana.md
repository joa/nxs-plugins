# Marjaryasana: facts, design, proof

Marjaryasana delays its input by an exact, user-set amount and does nothing else. It
is for manual delay compensation in Audiotool: it keeps dry or parallel tracks in
time with tracks that run through plugins that add latency.

Everything below is either measured (with the test that measures it), taken from
the code (with the file), or marked **D** (a decision) or **open**.

## 1. Facts

### 1.1 Does Audiotool compensate plugin latency? **No (measured in Studio)**

Test A (§5.4), run in Audiotool Studio on 2026-12-08: the kit's click on two
tracks, one dry (panned left) and one through Floof at Mix 0 % (panned right), the
mix exported as WAV and read with the kit's reader:

```text
export: 44100 Hz, 705600 frames
right is 2560 samples (58.050 ms) behind left
left − right as exported: 3.0 dB relative to left
left − right lined up by 2560: -138.2 dB relative to left, largest difference 2.98e-8
```

The processed track is exactly Floof's latency at 44.1 kHz (2560 samples, §1.2)
late, so Studio compensates nothing. Lined up, the two copies null to −138 dB:
Floof at Mix 0 % is the input delayed, in Studio as in the harness.

(An earlier "no", reported on 2026-12-07, came without a figure; the kit's first
click was a 24 kHz burst that Studio may not have kept, so this measurement
replaces it.)

The contract explains why:

- An NXS plugin has **no way to report latency**. The contract (§2, Exports) lists
  every export the host calls; none reports latency. Plugin code says the same
  (`plugins/cat-a-pult/src/lib.rs`: "NXS can't report latency to the host").
- So Studio cannot know an NXS plugin's latency.

**Design consequence (D):** Marjaryasana is built for a host that compensates
nothing, so nothing is compensated twice: it only acts where the user puts it.

### 1.1b Does Match hold in Studio? **Yes (measured)**

Test B (§5.4), Audiotool Studio, 2026-12-08: the kit's drum loop through Floof at
Mix 0 % (panned left) and through Marjaryasana, Match: Floof (panned right),
exported and read with the kit's reader:

```text
export: 44100 Hz, 705600 frames
right is 0 samples (0.000 ms) behind left
left − right as exported: -138.0 dB relative to left
left − right lined up by 0: -138.0 dB relative to left, largest difference 1.49e-8
```

As exported, with no lining up, the polarity-flipped null is −138 dB; the largest
difference is 1.49e-8 (2⁻²⁶), a rounding step of 32-bit floats near the signal's
level. In the harness the same pair nulls to exactly 0, so what remains is Studio's
mixer and export, not the timing.

### 1.2 The latency of every plugin in this repo

From the code, now shared in `crates/dsp/src/latency.rs` (the plugins and
Marjaryasana run the same functions; §2.2). Samples:

| Plugin | 44.1 kHz | 48 kHz | 96 kHz | 192 kHz | Depends on | Source |
| --- | --- | --- | --- | --- | --- | --- |
| Floof | 2560 | 2560 | 5120 | 10240 | rate (FFT 2048 up to 50 kHz, 4096 up to 100 kHz, 8192 above; latency N + N/4). No setting changes it: the dry path is delayed to match. | `latency::floof` |
| Final Cat Pro | 145 | 151 | 223 | 367 | rate: warmth 40 + limiter W + 8 + 32 − 1, W = round(1.5 ms × rate), at least 8. No setting changes it. | `latency::final_cat_pro` |
| Cat-a-pult | 46 | 46 | 46 | 46 | nothing: the halfband round trip (77 samples at 2×) and a stage (15 at 2×), halved. The 2× types are padded to the 4× path. | `latency::cat_a_pult` |
| Nine Lives | 0 | 0 | 0 | 0 | none: each life reads its input earlier by its own read-ahead (`plugins/nine-lives/src/lives.rs`), so echoes land on time. | |
| Whiskers | 0 | 0 | 0 | 0 | none | `plugins/whiskers/src/lib.rs` |
| Schrödinger | 0 | 0 | 0 | 0 | none: the detector only looks back | `plugins/schroedinger/src/lib.rs` |

Fractional parts:

- **Final Cat Pro's warmth stage** is 39.75 samples late when Warmth is up
  (halfbands 38.5, FIR 1, ADAA 0.25). The plugin aligns everything else to 40, and
  at Warmth 0 the stage is a plain 40-sample delay. So with Warmth up, the processed
  sound is a quarter sample earlier than the plugin's latency. The effect of that
  quarter sample is in §2.4.
- Floof and Cat-a-pult are whole samples. Cat-a-pult's sum is a whole number by
  construction (a compile-time assertion).

There is **no de-esser in this repo**. A third-party one is handled by typing its
latency (§2.5 explains why there is no Learn).

Nine Lives was named among the plugins that add latency; it doesn't (above). It
needs no compensation and has no Match setting.

## 2. Design

### 2.1 Params

| Id | Name | Range | Notes |
| --- | --- | --- | --- |
| 0 | Bypass | Off/On | see §2.6 |
| 1 | Unit | Time/Samples | which of the next two is in effect |
| 2 | Time | 0–2000 ms, step 0.001 (stepped) | kept as ms: the same time at any rate |
| 3 | Samples | 0–384000, step 1 (stepped) | kept as samples: the same count at any rate |
| 4 | Match | Off/Floof/Final Cat Pro/Cat-a-pult | not Off: the plugin's latency at the current rate, computed in the DSP |

**D: store what the user meant.** Both Time and Samples are kept; Unit says which
plays. Switching Unit in the UI first copies the current delay into the other param
(rounded to the microsecond, which always rounds back to the same sample: 0.0005 ms
is 0.1 sample at 192 kHz), so a switch never changes the sound.

**D: Match is a param the DSP resolves**, not a number the UI writes. An offline
render, a project opened at another rate, or a DSP running without its UI all get
the right latency for their own rate.

### 2.2 Shared latency code

Another plugin crate can't be a dependency of Marjaryasana's wasm: its
`export_effect!` symbols (`init`, `process`) would collide. So the definitions moved
to `nxs_dsp::latency`, and the plugins now read them from there:

- `floof::fft_size` and `floof::latency`, used by Floof's engine;
- `final_cat_pro::WARMTH` and `final_cat_pro::latency`, with the limiter's latency
  as a pure function of the rate (`Limiter::latency_at`, used by `Limiter::new`);
- `cat_a_pult::INNER_TAPS`, `STAGE_DELAY` and `LATENCY`, used by Cat-a-pult's 4×
  stage; the halfband round trip is `halfband::ROUND_TRIP_DELAY`.

Each plugin's own latency tests still pass after the move
(`crates/dsp/src/latency.rs` pins the table above, and checks the limiter built
against its formula at six rates).

### 2.3 Range and memory

**D: 2 s maximum** for Time, and 384000 samples (2 s at 192 kHz) for Samples. One
line of 384000 samples per channel is allocated in `new` at every rate (a power-of-
two ring: 2 × 524288 floats, 4 MiB), so a stored sample count plays as stored at
any rate. The module ends `init` at 82 pages (5.1 MiB), far under the 64 MiB cap. At
rates above 192 kHz a 2000 ms Time is clamped to the line.

Time is rounded to the nearest sample in the DSP; the UI shows the rounded result
from the DSP's own report (buffer `delay`), and converts with the DSP's sample
count, so it never rounds a time to samples itself.

### 2.4 Whole samples only (D)

A fractional delay would let Marjaryasana match Final Cat Pro's 39.75-sample warmth
path. It isn't worth its cost:

- **What a quarter sample costs when it is left in.** Two equal copies a quarter
  sample apart, summed 50/50, lose |cos(π f · 0.25 / fs)|: at 48 kHz, −0.12 dB at
  10 kHz and −0.47 dB at 20 kHz. Inaudible on a parallel blend. (A polarity null
  would stop at −30 dB at 1 kHz, but Final Cat Pro's warmth is a non-linear stage,
  so it never nulls against a delay anyway.)
- **What a fractional delay costs.** Linear interpolation at a quarter sample loses
  1.4 dB at 10 kHz and 5.2 dB at 20 kHz (48 kHz), and 11.7 dB at 20 kHz at half a
  sample: far worse than the error it fixes. A windowed-sinc FIR is flat enough, but
  it is no longer bit-exact and needs its own latency and a second code path.
- Every other latency in the repo is whole samples, and an integer delay is
  provably exact (§3).

### 2.5 Learn: not built (D)

A Learn button would cross-correlate the main input with the sidechain to find the
offset. It isn't small, so it is left out:

- To find lags up to 2 s, it must correlate several seconds of audio: an FFT of
  2¹⁸ points or more, several milliseconds in one call on the audio thread, or a
  scheduler that spreads the work over many blocks.
- The UI can't do it instead: only 2048 floats of buffers reach it, about 30 times
  a second.
- Our own plugins are covered by Match. For other plugins, the offset can be
  measured once with the kit's reader (§5.4) and typed in.

It is a reasonable follow-up if third-party plugins turn out to matter.

### 2.6 Changes and Bypass

- **A change of delay** crossfades linearly over 20 ms (960 samples at 48 kHz)
  from a tap at the old delay to a tap at the new one. A linear fade never makes
  the output louder than the louder tap. A change that arrives during a fade waits
  for it to end; the latest one wins. (Raising the delay must replay what was
  already heard, since the new tap is later; the fade makes that a smooth blend,
  not a stutter.)
- **D: Bypass plays the input undelayed.** AGENTS.md asks an effect's Bypass to
  delay by the plugin's own latency. Marjaryasana's own latency is 0: the delay is
  what it does, not a side effect, so Bypass takes it out. It crossfades over 20 ms
  and, at rest, is the input bit for bit.
- `reset()` empties the line and lands on the delay last asked for, as a fresh
  instance does (`scripts/determinism.test.mjs` checks every plugin).

### 2.7 UI

A typed-value field is a new kit control (`NXS.field` in `ui/nxs-ui.js`,
`.nxs-field` in `ui/nxs-ui.css`): Enter or leaving the field commits, Escape
reverts, refused text stays marked with the reason as its tooltip, arrows and
wheel nudge. The plugin reads the text (`plugins/marjaryasana/marjaryasana.js`,
`parseDelay`).

The display is glass: the cat's arch from "in" to "out" along a ruler that scales
in 1-2-5 steps, and beside it the delay in the other unit and the sample rate. The
Match cards show each plugin's latency at the current rate, from the DSP.

A typed value that changes the unit or turns Match off is two or three edits, so
two or three undo steps (the contract has no grouped edit across params).

## 3. Proof

| Claim | Test | Threshold | Result |
| --- | --- | --- | --- |
| Null: output − input shifted by N is 0.0, every block size 1–4096, at 44.1, 48 and 96 kHz | `tests/proof.rs` `null_for_every_block_size_at_three_rates`: 8 390 656 samples of stereo noise per run, block sizes 1..=4096 in shuffled order, six settings (0 samples, 54 ms, 2400 samples, each Match) | every sample equal, bit for bit | **pass** at all 18 combinations |
| The same in the packed wasm | `test.mjs` `the wasm nulls for every block size` (48 kHz, 54 ms) | every sample, difference 0.0 | **pass** |
| The analyser finds known shifts | `crates/analysis/src/lag.rs` tests: noise shifted by 0, 1, 46, 151, 2560 and 9999 samples, a negative shift, a scaled copy, unrelated noise, a half-sample shift | whole lag exact; refined within 0.05 (half sample: 40.5 ± 0.05); coefficient > 0.99 for a copy, < 0.05 for unrelated noise | **pass** |
| The cross-correlation peak sits at the set lag | `proof.rs` `the_cross_correlation_peak_sits_at_the_set_lag`: 54 ms (2592), 46, 12 345, Match Floof (2560) at 48 kHz | peak at the set lag, refined within 0.05, coefficient within 0.1 % of the ideal √((len − d)/len) | **pass**: 2592.000, 46.000, 12345.000, 2560.000 |
| Each Match nulls against the real plugin in a neutral setting, at 44.1, 48 and 96 kHz | `test.mjs`: both packed `.fmx` files, a drum loop (left) and noise (right) peaking near −6 dBFS. Neutral: Floof Mix 0; Final Cat Pro at rest (Match Depth, Glue, Warmth 0; Width 1; Mono Below 0; Ceiling 0 dBFS); Cat-a-pult Bypass | Floof and Cat-a-pult exactly 0; Final Cat Pro < 1e-6 (its own test's threshold: its gain stages are not bit-transparent at rest) | **pass**: Floof 0 and Cat-a-pult 0 at all three rates; Final Cat Pro 2.98e-8 (−150.5 dBFS) |
| Processing, each plugin lines up best at its Match latency | `test.mjs`: residual against the input shifted by the latency ± 3 | smallest at the Match latency | **pass**. Floof at Mix 100 % with nothing on: −138.0 dB at 2560, −6.8 dB one sample off. Cat-a-pult at Drive 0: best at 46 (+0.7 dB), see §4 |
| A change crossfades without a click | `proof.rs` `changing_the_delay_crossfades_without_a_click`: a chord over hiss, three changes (10 ms → 35.4 ms → 3 samples), high band (> 8 kHz) in 1 ms frames | changes ≤ 3 dB over the steady sound; a hard jump at the same points ≥ 10 dB (so the measurement would see a click) | **pass**: −0.4 dB faded, +16.5 dB hard |
| After a fade, exact again; a change during a fade waits; the latest wins | `src/line.rs` tests, `proof.rs` | bit-exact after the fade | **pass** |
| Bypass: undelayed, 20 ms fade, exact at rest | `test.mjs` | equal after 960 samples; between the two signals during the fade | **pass** |
| Typed values survive UI → normalized → host (f32) → plain → snapped | `test.mjs`: every sample count 0–384000, times on a 7 µs grid over 0–2000 ms | every value back as typed | **pass** |
| The readout never jumps | `scripts/ui-layout-check.js` (min, mid, max; it now skips empty readouts, which it measured as a zero box at the page's corner), and `tools/marjaryasana/layout-sweep.js`, 96 states: 44.1, 48 and 192 kHz × Match × Unit × {0, max, 1234.567 ms / 98765 smp, 0.021 ms / 1 smp}, with the DSP's buffer simulated | nothing moves or resizes; no text overflows | **pass** (after fixing: Match cards widened at 192 kHz; readout lines were 0 high before the first buffer) |
| Reset ≡ fresh | `proof.rs` `reset_plays_like_a_fresh_instance`, `scripts/determinism.test.mjs` | equal | **pass** |
| CPU | `test.mjs`, bare wasm at 48 kHz, 1 s delay | ≤ 0.5 % of real time at block 4096, ≤ 3 % at block 1; init ≤ 50 ms | **pass**: 0.03 %, 0.37 %, 0.6 ms |

## 4. Misses

- **Test C waits for publication** (§5.4): whether typed values (`2400 smp`,
  `54 ms`) survive saving and reloading a Studio project. A dev-mode plugin can't
  be saved in a project and reloaded, so this runs once Marjaryasana is published.
  The f32 round trip passes in the harness (§3). Tests A and B are measured (§1.1,
  §1.1b).
- **Cat-a-pult's processing path never nulls against a delay.** At Drive 0 its
  three bands sum through the crossovers' allpasses, which shift phase around the
  split frequencies; the residual against the input delayed by 46 samples is
  +0.7 dB, about as loud as the signal. It is still best aligned at 46 (the
  neighbours are worse, +1.0 to +1.4 dB), and its Bypass path nulls exactly. So
  Match: Cat-a-pult is right in time, but a parallel blend of dry and Cat-a-pult
  drums will still show the crossovers' phase, as it does inside Cat-a-pult's own
  Mix.
- **Final Cat Pro with Warmth up** is a quarter sample early relative to its Match
  (§2.4); computed effect on a 50/50 blend at most −0.47 dB at 20 kHz.
- **No Learn** (§2.5).

## 5. Running it again

### 5.1 Tests

`make check` runs everything above. Measured values go to
`target/budgets/marjaryasana-*.txt`.

### 5.2 Test host

`make host PLUGIN=marjaryasana`. Its terminal stayed clean through typing, Unit
switches and Match changes.

### 5.3 Layout

Paste `scripts/ui-layout-check.js` into the console of the UI (the generic check:
params at their extremes), then `tools/marjaryasana/layout-sweep.js` and await
`window.__states` (the 96 states, with the `delay` buffer fed as the DSP does). Both
must report no problems.

### 5.4 In Audiotool (open)

```sh
node tools/marjaryasana/studio-kit.mjs make <dir>      # click.wav, drums.wav (48 kHz)
node tools/marjaryasana/studio-kit.mjs read <export>   # offset and L − R null
```

Both tests put two copies of a sound on two tracks, pan one hard left and one hard
right, and export the mix as WAV, so one stereo file holds both copies. The reader
finds the offset between the channels by cross-correlation and computes left minus
right: the polarity-flipped null, measured rather than listened to. The reader was
checked on synthetic exports with known shifts (2560, 0 and 1 sample, 24-bit and
32-bit float files): it found each exactly, and the lined-up null was exact.

- **Test A (does Studio compensate?)** `click.wav` on two tracks: one dry, panned
  left; one through Floof (Mix 0 %), panned right. Expected (§1.1): right is 2560
  samples behind at 44.1 or 48 kHz.
- **Test B (does the match hold in Studio?)** `drums.wav` on two tracks: one through
  Floof (Mix 0 %), panned left; one through Marjaryasana (Match: Floof), panned
  right. Expected: offset 0, and left − right far below the signal, exact if
  Studio's pan and export are linear. If the mixer can flip a channel's polarity,
  centre both tracks, flip one and listen: silence.

- **Test C (are typed values kept?, after publishing)** Type `2400 smp` in one Marjaryasana and
  `54 ms` in another, save, reload the project: both must read the same. Studio's
  stored precision isn't known; the f32 round trip passes in the harness (§3).

Keep the master free of effects, and the levels below 0 dBFS.
