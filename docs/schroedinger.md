# Schrödinger: where a burst belongs

> **Status: plan agreed on 2026-12-02**, with one change: the memory and what happens on a
> jump are params (§5). Every threshold in "Proof" was set here before it was measured.

Most glitch effects roll dice. Schrödinger runs on a cat's energy. While the music is
calm, the cat charges up. When the music jumps, a charged cat bursts out, locked to the
beat: tape-speed runs, stutters, a sprint across the stereo field, a gate, a crusher, a
flanger, a chorus. Then it naps and charges again. Sidechain hits (the cat's treats)
charge it faster. The same project glitches the same
way every time it plays or renders. The icon is the cat in its box, edge to edge.

The real question is a detection problem. Producers place stutters and tape stops after
builds and on drops. Schrödinger must find those places from audio, causally (zero latency,
no look-ahead), and land on the grid. It is measured with a miss rate, a false-alarm rate
and a detection delay in beats, against human labels.

## 1. Corpus and labels

Tools and data: `tools/schroedinger/` (README). The audio, names and labels stay in the
data folder; this page has only counts and derived numbers.

- **Choice and split before any audio.** Twelve tracks were chosen from tags and durations
  alone: 8 tagged as dance styles with builds and drops, 4 with a steady beat and rarely a
  drop. A seeded shuffle fixed which are tuned on and which are held out. Spares replaced a
  track only for a measured reason (one track's live tempo drifted 75 ms from any constant
  grid).
- **Labels.** The producer marked build starts, drops and build ends without a drop, once,
  on a sheet with a preset grid. They will not label again. Afterwards they reported that
  most of the sheet's grids were wrong: the "one" on the wrong beat, and clicks on the
  off-beat. The sheet's grid came from an onset comb that locked onto hi-hats.
- **Grids redone.** madmom's joint beat and downbeat tracker (Böck, Krebs & Widmer, ISMIR
  2016) supplies the new grids. Its beats are fitted with one constant grid, by a consensus
  of two starts. The one grid the producer corrected by hand (t01) agrees with madmom's
  within 1 ms, at the same tempo. All 11 tracks in use have a unanimous downbeat vote;
  58–100 % of tracked beats lie within 70 ms of the constant grid (p90 residual 2–22 ms).
- **Marks re-snapped.** Each mark keeps its time and moves to the nearest new downbeat. A
  mark is known only to half a sheet bar: ±2 beats, or ±3 on t08, which the sheet showed at
  2/3 tempo. Every measurement below leaves out the bar on either side of a mark.
- **Classes come from the labels, not the tags.** Two tagged-drop tracks were labelled as
  not fitting, with no marks: they count as no-drop (*by inference*). One tagged no-drop
  track has a labelled drop: it counts as a drop track. One track was excluded: it has
  drops, but none are marked. The tune and held-out roles are those fixed before any
  feature.
- **No hand-made edits.** The producer marked no glitch edit in any track. The brief takes
  the landing rule and the burst vocabulary from those edits. With none, both are
  **assumed** (the producer chose this over a separate edit corpus): see §5.

| | tracks | drop tracks | drops | builds (usable) | minutes | no-drop minutes |
|---|---:|---:|---:|---:|---:|---:|
| tune | 7 | 5 | 7 | 5 (2 long enough) | 29.7 | 8.9 |
| held out | 4 | 2 | 3 | 2 | 17.5 | 8.0 |

This is a small corpus. With 3 held-out drops, a hit rate moves in steps of a third, and
no delay finer than the label uncertainty (±2 beats) can be claimed.

## 2. Host facts

Each fact is marked *contract* (the text of `contract.md`), *measured* (by the probe, in
Studio) or *assumed*. The probe (`tools/schroedinger/probe`, steps A–F in its README) was
first run in Studio on 2026-12-08, in a 44.1 kHz project: steps A (inconclusive), B, C and D. E
can't be copied out of the UI, and F needs a published plugin, so neither was run.

| Fact | Status | Source or plan |
|---|---|---|
| Song position (quarters) at block start, valid while playing; holds while stopped | contract | §3, §4 |
| No time signature in the DSP: bar length must come from a param | contract | §4 |
| Block size 1–4096, may change every call | contract | §4 |
| `reset()` on stop and at the start and end of an offline render; never on play | contract | §4 |
| While bypassed, `process` isn't called and time doesn't advance | contract | §4 |
| Sidechain samples share the main input's frame index | contract; **to measure** | §3; probe A: the sidechain read "connected" over 45 000 blocks, but neither input showed an onset (0 / 0), so no offset or x-corr lag was read |
| `process` runs while the transport is stopped | **measured**: yes, and also while the plugin's UI is closed | probe B |
| `reset()` once per stop | **measured**: the reset count grows by 1 on every stop | probe C.1 |
| After a locate to bar 17, the DSP sees the new position | **measured**: Transport (DSP) read position 64 q while playing from bar 17. The "first block after reset" field read *not playing*: since `process` runs while stopped (B), the first block after a stop's reset is a stopped one, so that field can't show a locate in Studio | probe C.2 |
| Where a server render starts (project start, or a range) | **assumed**: the project start. Probe F can't run, because rendering needs a published plugin | probe F |
| Block sizes Studio actually uses | **measured**: 64 to 128, mostly 128, and only those two sizes over a minute of play (44.1 kHz) | probe D |
| A loop jump lands on a block boundary | **measured**: looping bars 17–19, each jump counted, from exactly 72.0000 q (the block is cut at the loop end). After a change to 300 BPM in the middle, "from" read 71.99999 q: the cut falls on a whole sample, here 0.09 samples before the loop end | probe C.3, C.4 |
| A plugin loaded in dev mode renders on the server | **assumed** | probe F |

## 3. Features: what separates calm, build and drop

`tools/schroedinger/features.py`, on the 7 tune tracks only. The held-out tracks are refused
until X, N and Y are agreed.

Everything is computed as the plugin would compute it:

- **Per beat, from that beat's samples only.** No filter state crosses a beat line.
- **Level-invariant.** Loudness enters only as a difference to the mean of the last W
  bars; the rest are ratios.
- **Below 12 kHz.** The decoded copies are MP3s, and the codec's low-pass would otherwise
  be measured.

The features per beat are K-weighted loudness, spectral centroid, spectral flux, onset
share, the 4–12 kHz share and the 30–150 Hz share. The last one is not in the brief: it is
the kick and bass that leave during a build. Bars are the mean of their four beats.

The unit is the track. The table gives the median (min–max) AUC over tracks. 0.5 is
chance; below 0.5 the feature separates with the opposite sign.

| Question | Best features (median AUC, min–max, tracks) |
|---|---|
| Is this bar inside a build? | bass share 0.05 (0.00–0.10, 2); loudness 0.08 (0.06–0.11, 2); centroid 0.88 (0.79–0.97, 2) |
| Did a drop just happen? Seen at the end of its first **bar** | high share vs last 8 bars 0.96 (0.78–1.00, 5); loudness vs last 8 bars 0.89 (0.00–1.00, 5) |
| Did a drop just happen? Seen at the end of its first **beat** | high share vs last 4–16 bars 0.98 (0.42–1.00, 5); loudness vs last 8 bars 0.94 (0.00–1.00, 5) |

- **Builds** take the bass out, get quieter and brighter, in both tracks with builds long
  enough to measure. The other three builds are 1–3 bars and vanish inside the ±1 bar
  exclusion. That is too little to tune a build detector on, so builds act only as an
  inhibitor and as a measure (bursts inside them are counted as "tramples").
- **Drops** are visible after their first beat. A per-bar summary adds a bar of delay for
  nothing, so the detector works per beat.

## 4. The detector: delay against false alarms

`tools/schroedinger/detect.py`, tune set.

- **Score.** At beat i, a feature minus its mean over the last W = 8 bars.
- **Fire.** When the score reaches θ, and the cat isn't napping.
- **Land.** On the next downbeat.

A landing counts as a **hit** within −2 to +16 beats of a drop label, and as a **trample**
inside a labelled build. Anything else is a **false alarm**, counted per minute,
separately on drop tracks and on no-drop tracks.

Baselines and candidates (7 drops):

| Rule | hit | median delay (beats) | tramples | false/min, no-drop | bursts/min |
|---|---:|---:|---:|---:|---:|
| random downbeats, 0.5/min (500 draws) | 0.08 | – | 0.4 | 0.49 | 0.50 |
| random downbeats, 1/min | 0.14 | – | 0.9 | 1.01 | 1.00 |
| every 16 bars from bar 1 | 0.43 | 0 | 1 | 1.81 | 2.00 |
| every 8 bars from bar 1 | 0.86 | 6 | 2 | 3.62 | 3.89 |
| high share, θ 3 dB, nap 8 bars after a burst | 0.71 | 4 | 2 | 2.37 | 2.78 |
| loudness, θ 4 dB, nap 8 bars after a burst | 0.43 | 4 | 0 | 1.13 | 0.81 |
| loudness, θ 3 dB, nap 32 bars after a burst | 0.43 | 0 | 0 | 0.56 | 0.58 |
| **loudness, θ 4 dB, nap 4 bars after any trigger (stateless)** | **0.43** | **4** | **0** | **0.79** | **0.64** |
| loudness, θ 4 dB, nap 8 bars after any trigger (stateless) | 0.29 | 8 | 0 | 0.11 | 0.37 |

What this says:

- **Every detector beats dice.** At the same burst rate, they find three to five times as
  many drops as random positions.
- **A fixed grid is a serious rival.** Labelled drops sit on 8- and 16-bar boundaries, so
  "every 8 bars" catches most of them, at 3.9 bursts a minute.
- **The high-band jump finds more drops but tramples builds.** A build's rising hats and
  snare rolls raise it too.
- **The loudness jump never landed inside a build here.**
- **A longer nap after a burst can miss the drop.** A false alarm just before a drop
  starts a nap that sleeps through it.
- **The stateless nap** (no trigger in the last R bars, whether or not it fired) performs
  like the stateful one. Unlike it, it forgets, which §5 needs.

The chance of any of these rates being off is large: 7 drops, 5 tracks. A single drop
moves the hit rate by 0.14.

**Agreed (operating point).**

- The loudness jump, W = 8 bars, θ = 4 dB, a stateless nap of R = 4 bars.
- This is the point with no tramples and the most drops found at under 1 burst a minute.
- θ becomes the **Appetite** knob (2–8 dB), so a producer can trade drops found against
  calm passages left alone.

## 5. The energy model and why it is deterministic

**The cat's state is a function of the song position and the last W + R bars of input,
and of nothing else.**

1. **Beat features.** Beat lines come from the host's song position and samples per
   quarter (*contract*). Each beat's features use only that beat's samples. Every
   accumulator and filter restarts at each beat line, so beat k's features are a function
   of beat k's audio alone.
2. **Score.** S_k depends on the features of beats k − 4W … k.
3. **Trigger and nap.** T_k = [S_k ≥ θ]. The cat bursts at beat k iff T_k and no T_j for
   j in k − 4R … k − 1. That is a function of beats k − 4(W + R) … k.
4. **Energy, for the display and the treats.** E_k = (beats since the last trigger, capped
   at 4R) / 4R: full means "charged". Treats are sidechain onsets in the same window. Each
   one shortens the nap by one beat, down to one bar; the effect is to be measured
   (proof 6).
5. **Choices.** Every random choice (burst kind, slice, repeats, sprint direction) comes
   from a stateless hash of (Seed, beat index in the song). There is no generator state to
   carry.
6. **Burst audio.** A burst reads only the capture buffer, which holds the last few bars
   of input (§7).

So two runs fed the same input from a common point on agree, bit for bit, once both have
played W + R bars plus the capture length past it. Block sizes don't matter, because
everything counts samples and beats, never blocks.

- **Warm-up.** For the first W + R bars after load, a reset or a jump, the window is
  incomplete. Missing beats count as triggers, so **the cat sleeps** through warm-up. With
  the proposal that is 12 bars (about 23 s at 125 BPM). The display shows it asleep in
  its box.
- **Loops.** The window holds beats in the order they were played, so a looped section
  feeds itself back. Live play of a loop then matches a render of the same loop, not a
  render of the unlooped song. A jump (a loop or a seek) starts a new warm-up only if it
  leaves the window without a beat.

  *Alternative, to agree*: restart warm-up on every jump. That is simpler and stricter,
  but a loop shorter than 12 bars would never wake the cat.
- **Why not one long-memory energy integral.** A cat that charged up over minutes would
  never agree between a live play started at bar 17 and a render from bar 1. The brief's
  null test (proof 4) would fail by design.

**Agreed, and configurable.** The producer asked for the memory to be a setting:

- **Memory** (W) of 4, 8 or 16 bars; the default is 8. Warm-up is W + 4 bars: 8, 12 or 20.
  - On the tune set, 4 and 8 bars perform alike (hit 0.43, no tramples, 0.79 false/min
    without drops).
  - At 16 bars the cat finds fewer drops (0.14).
- **On jump:** Keep (the default; a loop feeds its own history) or Restart (a fresh
  warm-up after every loop or seek).
- The cat sleeps through warm-up.
- Proofs 1 and 4 are measured at the defaults. Proof 4's "bar 17 + W + R" follows the
  Memory setting.

## 6. Bursts (assumed vocabulary)

No hand-made edits were labelled (§1), so these come from common production practice and
are marked **assumed** until real edits replace them.

- **Landing.** On the next downbeat after the trigger (measured delay: median 4 beats,
  0 at best).
- **Length.** Burst Length (param 31). Auto: 1 bar (weight 3) or 2 bars (weight 1).
  The producer asked for it in musical time (2026-12-02, "very short"): 1/16, 1/8, 1/4
  and 1/2 notes, 1 bar and 2 bars. Bars never run past the next 8-bar boundary; a burst
  under a beat plays its first segment and fades back to the input (2 ms) mid-beat.
- **Segments.** The producer tested it in Audiotool (2026-12-02): bursts sounded like
  "one and the same effect" (52 % of them were a single segment). A burst now changes
  segment on every beat line; the kinds come from the weights below.
- **Uncertainty** u (param 17, default 0.5) is how far a burst strays from the order and
  the settings:
  - u = 0: the switched-on kinds take turns, one per beat, in a fixed order from a turn
    drawn per burst; every value is as set. If tape may spin up, a spin-up ends the burst.
  - u > 0: a segment's kind is drawn by weight with probability u; a segment lasts 2 beats
    with probability u/2, a bar with u/2 of that; knobs stray by u × spread (bits ±3u,
    hold ×2^(±u), gate density (the off-step level) ±0.25u, depths ±0.3u, chorus rate ×2^(±u)); a set choice
    moves to a neighbour with probability u/3, and Auto lets the cat choose.
  - Consecutive segments never repeat a kind while another is on.
- **Controls** (params 18–30, appended so saved projects keep their ids): stutter slice,
  tape mode (both, stop, spin-up) and length, sprint rate, gate rate, density and edge,
  crush bits and downsample, flanger rate and depth, chorus rate and depth. A choice of
  Auto keeps the cat's weighted pick. The controls are read when a burst lands, so a plan
  is a function of (Seed, landing beat, controls) and a looped section replays it.
- **No dice** (param 32, 2026-12-03). The producer's override: while on, the plugin
  bursts. At each beat line with nothing playing a burst lands there (1 bar, the
  controls as set), so bursts run back to back; the cat's planned landings are
  dropped. Off, a burst it started is cut at the next beat line (2 ms). Presets never
  change it. A plan is still a function of (Seed, beat, controls), so a render follows
  the automation exactly.
- **Kinds and weights.**
  - Stutter, 4: slices of 1/4, 1/8 or 1/16 note, repeated to fill.
  - Tape stop, 2: over 1–2 beats, on the fitted curve of §7.
  - Tape spin-up, 1: into the next downbeat.
  - Sprint, 2: an auto-pan run across the field, 1/8 or 1/16 steps.
  - Crush, 2: sample and hold over 4, 6 or 8 samples, then 5, 6 or 8 bits.
  - Flanger, 2: the input plus itself 0.3–4 ms later, swept over 1 or 2 beats, the right
    channel a quarter turn ahead.
  - Chorus, 1: two copies at 12 and 15 ms, each swinging ±3 ms at 0.7 and 0.9 Hz.
  - Gate, 3: steps of 1/8, 1/16 or 1/32, on and off in turn from the beat; an off step
    passes Density (0–1) of the input. The producer asked for this predictable sequence
    on 2026-12-03, after a random 16-bit pattern and then an even spread of open steps.
  - Crushed flanger, 1: the flanger, then the crusher; drawn only with both on.
  - Each kind has its own switch (the producer asked for crusher, flanger, chorus, gate
    and the crushed flanger on 2026-12-02). A burst chains 1–3 of the switched-on kinds.
  - None keeps state: the flanger and chorus are reads behind the write head, swept by
    the time since the segment began. No feedback, since feedback would be state.
- **Seams.** Each repeat crossfades for 2 ms on a smoothstep, `x²(3 − 2x)` (quarter-sine
  and linear fades left corners the click analyser read at 24 dB). Gate steps glide over
  their Edge (2–20 ms, at most half a step). The crusher's hold grid counts from the
  burst's landing, so two crushing segments in a row hold in step. A spin-up runs on at 1× after it reaches speed, so its head never freezes.
  - equal gain where the repeats are correlated (the same slice repeated: correlation
    > 0.7 over the fade), and where both sides follow the input (a gate into a flanger:
    correlated copies, which equal power would swell by 3 dB);
  - equal power otherwise.
  - Both are measured with `clicks.rs` against a threshold in §8.

## 7. Tape physics, buffers, latency

- **Fitted curves: pending.** No recordings of real stops or spin-ups exist locally. The
  producer is asked for turntable and tape takes (README, "Tape physics"). Each take's
  pitch is tracked and a speed curve v(t) fitted per kind. The DSP uses those curves, not
  invented ones.
- **Reading.** A polyphase windowed sinc, built in `new`. Above 1× speed its cutoff
  scales by 1/speed. Hermite only where it measures under the aliasing budget.
- **Above 1×.** A run can only replay what was captured. A spin-up that reaches 1× at the
  downbeat has fallen behind by ∫(1 − v) dt, so it is bounded by the capture length: no
  read may pass the write head.
- **Capture buffer.** 4 s: 2 bars of 4/4 at 120 BPM, and every segment's reach at the
  tempos the corpus uses (a segment reads at most 2 beats behind its start).
  - Stereo f32 at 48 kHz, that is 1.5 MB; under 24 MiB in all at 192 kHz (tested).
  - Reads before the recorded range are silence, so a slow song can't read stale audio.
- **Latency.** Zero: the detector only looks back, and bursts land on the next downbeat.
  Bypass therefore delays by 0 and crossfades for 20 ms (AGENTS.md).
- **Sprint.** A pan of width 0.55 on an equal-power law: the mono sum loses 0.84 dB at
  worst, within the 1 dB asked.
- **Display.** Behind glass, drawn through `NXS.frame`, still while idle and never jumping:
  the cat in its box, an energy ring, and a beat-strip of the last W + R bars.

## 8. Proof: thresholds, set before measuring

**Agreed: X, N, Y** as below, from §4 and from what 3 held-out drops can resolve.

| # | Claim | Threshold (agreed) |
|---|---|---|
| 1a | No burst starts inside a labelled build (held out) | 0 tramples |
| 1b | Drops get a burst within N beats (held out, 3 drops) | X ≥ 1/3 within N = 8 beats, and at least 3× a random rule at the same burst rate |
| 1c | False alarms on held-out no-drop tracks (8.0 min) | Y ≤ 1.0 per minute |
| 2 | A rendered tape stop follows the fitted real curve | within Z = 20 cents (once recordings exist) |
| 3 | `clicks`, `aliasing`, `stereo` judged on signals with known answers first | as their own tests state |
| 4 | Live play from bar 17 and a render cancel after bar 17 + W + R (Studio); the same in the harness with random blocks, seeks, loops and tempo changes | bit-exact in the harness; residual ≤ −90 dBFS in Studio |
| 5 | Blind test: 3 short pairs (the detector against random positions, and against a hand-placed edit) | the producer picks the detector as "punctuates the drop" in at least 2 of 3 |
| 6a | `reset()` equals a fresh instance | bit-exact (determinism test) |
| 6b | Bypass aligned and click-free | latency 0; crossfade under the click threshold |
| 6c | CPU in the worst burst | to set when the DSP exists, in `cpuLimit` |
| 6d | Treats shorten the time to full charge | at least 25 % shorter with a sidechain hit on every beat |

A miss is recorded in §9. No threshold is loosened to pass.

**Results** (2026-12-02).

| # | Measured | Verdict |
|---|---|---|
| 1a | 1 trample: one held-out track, a burst 16 bars into a 16-bar build | **miss** |
| 1b | 1 of 3 drops within 8 beats (delay 4); a random rule at the same rate: 0.046 | pass |
| 1c | 0.25 false alarms per minute | pass |
| 2 | Against its own curve: 0.0 cents over 3 stops (1/2, 1 and 2 beats). Against real takes: not measured | pending |
| 3 | Analysers checked first: a chord alone reads below 0 dB, a 2 ms hole above 40 dB | pass |
| 4 | Harness: bit-exact 8 bars after a live start at bar 17, any block size | pass (Studio pending) |
| 5 | Not run | pending |
| 6a | `reset()` against a fresh instance: bit-exact | pass |
| 6b | Bypass mid-burst: −5.53 dB on the click analyser, threshold 3 dB | pass |
| 6c | Timed over whole bursts, worst kind (chorus): 0.79 % of real time at block 4096, 4.93 % at block 1; budgets 3 % and 6 % | pass |
| 6d | A hit on every beat shrinks the nap from 4 bars to 1: a second jump 2 bars after a burst bursts too (detector test) | pass |

- **Seams** (proof 3's use): 21 cases, every control at its extremes (mostly at no
  uncertainty, so a seam every beat) and the clean kinds at full uncertainty, 12 seeds
  and 3 landings each on a sustained chord. The worst excess over the sound's own reading
  is 0.65 dB against 3 dB (stutter at 1/32), since the gate became an even pattern; it
  was 2.44 dB (all clean kinds, uncertain) with the random one.
- A crushing case is judged by what seams add over its own reading, measured on one
  segment played alone (`Engine::solo`) over the same moments as the burst: the crusher's
  quantisation noise comes and goes with the waveform, so the click analyser reads it as
  clicks with no seam at all. Clean cases are judged alone.
- The crushed flanger at 2 bits reads 67.7 dB on its own: quiet notches round to silence
  and come back. That is its sound, and at that setting seams can't be judged by this
  analyser.
- **Parity.** The plugin's detector and the study's agree on the tune set: hit 0.43,
  delay 4, no tramples, 0.79 false alarms a minute without drops.

## 9. Open items

- **Proof 1a missed.** One burst landed inside a labelled build on a held-out track,
  16 bars into it: the build's loudness jumped by at least the Appetite against the bars
  before. The threshold stands. Other Appetite settings were not measured on held-out
  tracks, since proof 1 runs once.
- Proof 2 against real takes, proof 4 in Studio and proof 5 (3 short pairs with the
  producer) are still to run.
- The new kinds (crusher, flanger, chorus, gate) are assumed vocabulary, like the rest.

- The probe in Studio (A–F) and the tape recordings: both outstanding. Until then, host
  facts are *contract* or *assumed*, and §7's curves are pending.
- The corpus is small, and its classes for two tracks are inferred. One track's labels
  may be incomplete (one drop, no build). One no-drop track has a weak grid (58 % inliers).
- No hand-made edits: the landing rule and vocabulary are assumed.
- The corpus is full mixes. The plugin will often sit on a bus or a single track, where
  "loudness jumps" mean something else. Not measured.
