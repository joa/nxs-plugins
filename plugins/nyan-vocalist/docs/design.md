# Design note: why a source-filter engine

## The decision

Nyan Vocalist is a **source-filter** synthesiser:
- **Source:** an LF glottal pulse, controlled by Rd.
- **Vowels:** a Klatt-style *cascade* of five formant resonators.
- **Nasals:** a nasal pole–zero pair at the head of that cascade.
- **Frication:** a *parallel* branch of noise bands.

It is not a Kelly-Lochbaum waveguide tract.

## The two candidates

| | Source-filter (Klatt cascade/parallel) | Kelly-Lochbaum waveguide |
|---|---|---|
| Controlled by | formant frequencies and bandwidths | a cross-sectional area function, 40–50 tubes |
| Matches a measured table | directly: each table value is one filter setting | indirectly: an area function must be found whose resonances match the table, a non-unique inverse problem, solved by optimisation |
| Bandwidths | set per formant | come out of loss terms, not independently controllable |
| Tract length ratio | scales every frequency by 1/ratio exactly | needs fractional-delay tubes or a resampled tract |
| Nasals | one pole–zero pair | a second branched waveguide |
| Cost per voice | 8 two-pole filters (two SIMD vector steps per sample) | about 49 scattering junctions per sample at 48 kHz (17.5 cm tract, two-way), plus a nasal tract |
| Stable under per-sample modulation | yes: TPT state-variable filters, stable for any positive g and k | yes, if area changes are smoothed, but formants move non-monotonically while areas interpolate |

Three requirements decide it.

**1. Phases 1 and 3 are about formants.** The target is a table of F1–F4 and B1–B4
per phoneme and pitch, and the proof asserts the output against that table. A cascade
takes the table as its parameters, so what is measured is what is set. A waveguide
would first have to turn the table into area functions. That inverse has many
solutions, and whichever one we picked would be an extra source of error between the
table and the sound.

**2. The CPU bar.** v32 runs at 0.70 % of real time for one voice and 1.68 % for four.
A waveguide spends about 6 multiply-adds per junction across about 49 junctions, plus a
nasal branch, before any source or smoothing: roughly 300 operations per sample per
voice, against about 40 vector operations for the cascade. The cascade fits under the
bar with room to spare (measured: 0.29 % and 0.70 %); a waveguide would not.

**3. Each phoneme class needs exact control.**
- Diphthongs need trajectories between two measured targets.
- Nasals need an antiresonance placed where the data says.
- F1 tuning needs F1 to follow f0 independently of F2.

A cascade does each with one parameter; a waveguide would need each expressed as area
changes.

What we give up is the waveguide's built-in physics: area-based articulation and
natural coupling between formants. For a singing instrument whose quality is judged
against measured formants, that trade is right.

## Source

- **LF model, controlled by Rd.** Fant (1995) gives Ra, Rk and Rg from Rd; the LF
  equations come from Fant, Liljencrants & Lin (1985). The Tenseness param *is* Rd,
  from 0.3 (pressed) to 2.7 (breathy), on a logarithmic knob. Each pulse is solved
  exactly once: α by bisection, ε by Newton, and zero net flow per period. Tested in
  `crates/dsp/src/lf.rs`.
- **Band-limited by construction.** In `init`, each of 12 Rd rows is sampled finely
  (16,384 points), and its harmonics are written into 40 tables a quarter-octave apart
  in pitch. Each table holds only the partials that stay below 0.49·fs up to the top of
  its range, so nothing can alias, at any pitch. A level change drops only partials
  above 0.41·fs, more than 60 dB down, so levels switch without a cross-fade. Rd rows
  do cross-fade, so Tenseness sweeps never step. Result: −108 dB folded aliasing at C6.
- **Perturbations in physical units.**
  - Jitter and shimmer are *local* jitter and shimmer in %, the measures Praat and MDVP
    report. Each period gets a Gaussian offset with σ = value·√π/2, because consecutive
    differences of such offsets average 2σ/√π.
  - Vibrato is ±cents at 4–7 Hz, faded in over 300 ms.
  - Breath is noise, halved during the closed phase (Klatt 1980).
  - All three are tested in `source.rs`.

## Tract

- **TPT state-variable filters** (Zavalishin; Simper). Their states keep their meaning
  whatever the cutoff, and they are stable for any g > 0, k > 0. That is what lets the
  formants glide. The stress test (`tests/proof.rs`) jumps the phoneme, tract length
  and tenseness every 10 ms at C6.
- **Coefficients** are computed every 16 samples and ramped linearly in between. The
  ramp is applied to a1, a2, a3, which saves a division per sample; an experiment with
  exact per-sample coefficients gave identical click measurements.
- **SIMD pipeline.** The eight filters run as two f32x4 vectors: [nasal, F1, F2, F3]
  and [F4, F5, band A, band B]. Lane i processes the sample lane i−1 finished one
  sample earlier, which turns a serial cascade into vector work at the price of 5
  samples (0.1 ms) of latency. Tested against a scalar cascade.
- **Interpolation in log-frequency.** Targets, pitch interpolation of the table, morphs
  and diphthong trajectories all run on ln F and ln B.
- **20 ms is the fastest articulation.** Faster, the resonance change is itself a
  broadband transient: +12 dB at 5 ms (Phase 0 report). The Morph range starts there.
- **Settled means idle.** On a held vowel the control path stops: targets are only
  rebuilt when an input changes, and settled coefficients are held. This, more than
  SIMD, is what took the cost from 0.92 % to 0.29 %.

## Singing behaviour

- **The table has three pitch columns** (C3, C4, C5), because singers change their
  vowels with pitch. Between them, everything is interpolated in log against log-pitch.
- **F1 tuning:** F1′ = (F1²⁴ + f0²⁴)^(1/24). F1 is unchanged until f0 comes within
  about 7 % of it, then rides just above f0 (Joliveau, Smith & Wolfe 2004).
- **Tract length** is a ratio; every resonance is divided by it.
- **Equal loudness.** Each target's output power through its own filters is predicted
  exactly. The bilinear SVF's response has a closed form, and the source's harmonic
  powers are precomputed. Each voice is normalised to an AA at C4 with Rd 1. Without
  this, a C6 OO (F1 on f0) is 14 dB louder than at C3 and slams into the soft clip.
  The gain moves between targets exactly as the formants do (the same one-pole, in
  the log domain), so the two arrive together. Measured and rejected: a gain from the
  moving tract (every formant crossing a harmonic becomes tremolo) and a slower gain
  (a quiet vowel's gain carries into a loud one and hits the soft clip). A Tenseness
  change, which crosses nothing, is followed at once, or a full sweep overshoots by
  13 dB; so is a pitch jump when a sounding voice is stolen.
- **Formant speed limit:** no resonance moves faster than about 65 octaves a second.
  Faster, the sweep itself is a broadband click; only large, fast moves are slowed.
- **Tenseness and Breath glide** over 30 ms, so one block's jump never steps.
- **Consonant lead.** NXS delivers notes at block start with no lookahead or latency
  reporting, so a consonant can't start before its note. The Lead param (0–120 ms)
  delays every note by the same amount, and the onset consonant fills the gap. The
  vowel then lands exactly Lead after the note, whatever the consonant, and moving the
  track earlier by Lead puts every vowel on the beat. With Lead 0 there is no latency
  and the vowel comes after the consonant. *Pending the user's confirmation.*
- **Voicing modes:** Legato (mono; glides while a note is held; returns to held
  notes), Retrigger (mono; re-attacks and glides from wherever the voice is) and Poly
  (4 voices; steals the oldest). All of them use the shared ADSR.
- **Output:** a cubic soft clip with first-order antiderivative anti-aliasing (Parker,
  Zavalishin & Le Bivic 2016). At Drive 0 it is only a ceiling at 0 dBFS; one voice
  sits near −18 dBFS RMS.

## Reverb

No reverb. CPU would allow one now (four moving voices cost 1.1 % against v32's 1.7 %),
but every DAW track already has reverb sends, a reverb here would double them, and it
smears exactly what the tests measure. If you want one later, it belongs after the soft
clip, with its own bypass, and measured in the same bench.

## Phrases

- **Storage.** The phrase is custom state (§5): `{ "phrase": ["NN-AA", "AA", …] }`, up
  to 32 steps, each an optional consonant onset plus a nucleus.
- **Parsing.** The DSP parses it in `onStateChanged` into a fixed array, without
  allocating. That callback arrives at most about once a second, so the phrase never
  changes in the middle of a note.
- **Advancing.** Stepping happens on the audio thread. In Step mode the Step param
  (◀/▶, or automation) is the step. In Auto a note sings step (Step + notes since
  reset) mod length, so ◀/▶ and chip clicks aim the next note by moving Step by the
  distance from the next step, which telemetry reports. That distance is only zero
  when nothing needs to change, so a click is never lost to an unchanged param value.
  `reset()` restarts at Step, so offline renders are deterministic.
- **Telemetry** reports the sounding step back to the UI.

## Telemetry

Two buffers, 277 floats in all (the limit is 16 buffers and 2048 floats):
- **`wave`:** 256 samples, a zero-crossing-triggered scope that draws the rainbow.
- **`voice`:** 21 floats covering level, f0, F1–F4, B1–B4, mouth shape (jaw, rounding,
  closure), nasality, frication, phoneme, the sounding and the next step, a sounding
  flag and the seconds of sound so far (which move the stars).
  The layout is in `src/lib.rs`.

When nothing sounds, every value comes to rest (the level snaps to 0), so the UI can
stop redrawing.
