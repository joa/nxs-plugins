# Cathulhu: design

Cathulhu is an instrument that learns a sound the producer drops in and plays it as a
synth. The sound is at most 10 s long. Cathulhu doesn't keep the sound: it keeps a
small parametric model of it. That model has to fit in the device's custom state, it has
to play at any pitch and velocity through the shared ADSR, and it has to expose
parameters that mean something.

This document was written before any code. Every number in it is one of three things:
arithmetic, a citation, or **pending E*n***, which points to a pre-registered experiment
in §8. The results go in [report.md](report.md), and this file links to them. A
threshold written here is not moved after its experiment has run. A miss is reported as
a miss.

Prior art: McAulay & Quatieri's sinusoidal coding (1986); Serra & Smith's Spectral
Modeling Synthesis, sinusoids plus a noise residual (1990); Fitz & Haken's
bandwidth-enhanced partials (2002); MPEG-4 HILN, harmonic lines plus individual lines
plus noise (Purnhagen & Meine, 2000); and DDSP, harmonic plus filtered noise with a
learned decoder (Engel et al., 2020). Cathulhu is a HILN-shaped codec whose bitstream
is tuned for transposition rather than for bitrate alone.

## 0. Constraints that shape everything

| Constraint | Source | Consequence |
| --- | --- | --- |
| Custom state ≤ 64 KiB of UTF-8 JSON; over that the save is refused and **the state is wiped** | contract §5 | The model is binary, stored as base64 in one string key. 64 000 base64 chars give **48 000 bytes** of model, leaving 1 536 bytes for the other keys. The UI checks the encoded size *before* `NXS.state.set` and never sends an oversized state. |
| 48 000 bytes over 10 s | arithmetic | 38.4 kbit/s. At a 5 ms hop that is 192 bits per frame. Frame-rate tracks of everything don't fit; the model is **sparse breakpoints** (§5.3). A shorter sound may spend the whole budget. |
| State is read only in `onStateChanged`, on the audio thread, into memory allocated in `new` | contract §5, AGENTS.md | The DSP owns a 64 KiB text buffer and fixed-capacity model arrays. Decoding validates and clamps every field. A truncated, corrupt or newer-version model falls back to the built-in model and never panics or produces NaN (fuzz test, §9 C). |
| Empty state is normal (UI never opened, offline render) | contract §5 | The DSP ships a **built-in default model**: a short harmonic pluck written as a Rust constant in the same format. It makes sound with no state at all. |
| Every state save is an undo step and a collaborator sync | contract §5 | The UI saves once, when learning finishes, not on every refinement pass. |
| The host's sample rate is unknown to the analyser and may differ from the file's | contract §4 | The model stores Hz and seconds only. The synth drops any partial above `0.45 · fs` at the played pitch, with a short fade-out band below it so a partial never steps in or out (§6.2). |
| No workers, no network; the file is never uploaded | contract §6, brief | Decoding (`decodeAudioData`) and analysis run in the UI thread in chunks that yield between them, with a progress bar. The audio and the file name are dropped once learning ends. |
| Exposed buffers: ≤ 16, ≤ 2048 floats | contract §6 | `env-<base>`: 8 voices × 3 floats. `modulation`: 2 × 4 floats. `voices`: 8 × 2 floats (model time and level per voice, which draws the playheads). That is 48 floats in total. Everything else the UI draws comes from the model, which the UI already holds. |
| Wasm 2.0, no allocation in `process` | contract §2, AGENTS.md | Oscillators use `nxs_dsp::simd::F4`. All voice and model memory is sized in `new`. |

**NSynth facts**, checked in `examples.json` and the WAV headers of the test split:
4 096 notes, 53 instruments, **16 kHz mono**, 4 s each (the key is held for 3 s, then
1 s of release), velocities from {25, 50, 75, 100, 127}. Every measurement against
NSynth therefore says nothing about content above **8 kHz**, and the report repeats
this limit wherever an NSynth number appears. Pitch coverage per instrument is wide
(about 50–75 pitches). Velocity coverage is thin: per instrument, only 2–14 pitches
have three or more velocities. The test split is divided **by instrument** into a dev
half, used to fit the defaults in §3, and a held-out half, used for the Phase B gates
(§9). Both lists are committed to `tools/cathulhu/split.json`.

### What "parametric in letter and in spirit" means here

The bitstream holds only these things:

- sinusoid frequencies and amplitudes on sparse breakpoints;
- one f0 track and one inharmonicity coefficient per harmonic source;
- noise band energies on a fixed band layout, which doesn't depend on the input;
- scalar descriptors such as root, loudness and hold region.

It must never hold:

- any audio sample, or any snippet of one, including for transients;
- any per-STFT-bin coefficient, magnitude or phase;
- any phase track (all synth phases run free; the start phase is the same for every
  partial in every model);
- any residual coder.

A test decodes the format spec (`model.rs`) and asserts that the maximum number of
values per frame is (lanes × 2 + bands + 4). That bound sits far below what a transform
coder of the same frame would need: 1 024 bins at a 5 ms hop.

## 1. Sound classes and tiers

Each tier is a *view* of the same bitstream (§5): a set of sinusoid **lanes** plus a
noise **band envelope**, all on shared breakpoints. The tiers differ in how a lane's
frequency is coded and in what transposition does to it.

| Tier | For | Sinusoids | Noise | Transposes as |
| --- | --- | --- | --- | --- |
| **H, Harmonic** | one pitched note: plucks, keys, bowed and blown notes, voices, bass | Harmonics k = 1..K of one f0 track. The frequency is implicit, k · f0(t) · √(1 + B k²). Only amplitudes are stored. | 20 bands | f0 moves; the timbre is a spectral envelope that partly stays in place (formant follow α, §3) |
| **I, Inharmonic** | bells, mallets, plates, struck metal | L free partials, each with a fixed base frequency and a small per-breakpoint deviation | 20 bands | every partial × ratio; amplitudes as in H, using the partial spectrum as the envelope |
| **C, Chord** | several held notes at once | §2 decides: as I ("one sound"), or as several H sources ("taken apart") | 20 bands | whole, or per source |
| **N, Noisy / percussive** | drums, hats, breaths, noise sweeps, foley hits | up to 16 lanes for body modes, coded as I lanes | 20 bands on a fine time grid around onsets | modes × ratio; noise centre moves by ratio^β (§3) |
| **G, Generic** | loops, mixes, speech, anything else | L tracked sinusoids (MQ tracks) whose frequency changes every breakpoint; births and deaths allowed | 20 bands | whole, × ratio; useful mainly near the root |

**Every sound gets at least G.** If no other tier fits, it falls to G. The analyser
never refuses a sound.

### How the analyser picks the tier

Over the voiced part of the sound, after analysis at a 5 ms hop:

1. **Onset and pitch-event count.** Spectral-flux onsets are detected. If more than one
   onset is followed by a different pitch set, the sound is a sequence (a loop or a
   phrase): **G**.
2. **Harmonic share** E_H: the fraction of energy that the best single-f0 harmonic model
   explains (f0 from YIN, refined by two-way mismatch on the peaks; B fitted). If
   E_H ≥ θ_H and the f0 track is stable (fewer than 10 % of voiced frames jump by more
   than 50 cents): **H**.
3. **Multi-f0 share** E_C: estimate up to 6 f0s by iterative estimate-and-cancel (the
   Klapuri 2006 shape: estimate the strongest f0, subtract its harmonics, repeat). If
   two or more sources are found, each above −30 dB of the strongest, and they explain
   E_C ≥ θ_H between them: **C**.
4. **Stable-sinusoid share** E_S: the energy fraction in peaks that stay within 1 % in
   frequency for at least 50 ms. If E_S ≥ θ_S: **I**.
5. If the sound is noise-dominated (E_S < θ_S) and the decay is short (−40 dB within
   1.5 s of the peak): **N**.
6. Otherwise: **G**.

θ_H and θ_S are fitted on the synthetic class set (§9 A) and on the NSynth dev half,
and frozen before the held-out run. Tier accuracy is a reported metric: **pending E1**.

### How the UI shows it

The UI shows a badge that names the tier in producer words:

| Tier | Badge |
| --- | --- |
| H | "a note" |
| I | "a bell" |
| C | "a chord, n notes" (or "a chord, as one sound") |
| N | "a hit" |
| G | "a texture" |

Beside the badge is a glass display (`.nxs-display`). It draws the model itself:

- the lanes as lines over time;
- the noise bands as a shaded floor;
- the hold region;
- a playhead per sounding voice (from the `voices` buffer).

For a few seconds after learning, while the decoded audio is still in the page, the
producer can force a different tier and learn again. Forcing a tier never fails: any
sound fits any tier's format, just less well.

## 2. Chords: one sound, or taken apart?

**"As one sound" (I/G lanes, no f0 assumption).** Every peak becomes a lane, and the
whole set is scaled by the ratio when transposed.

- Gains: robust. No note detection can fail. The beating and the interplay between
  notes survive as they were.
- Loses: per-note timbre physics. Each note's spectral envelope moves with the others,
  so a transposed chord drifts like a sampler, except where formant follow α applies to
  the summed envelope. The lane count is shared by all the notes.
- Can't do: voicing changes.

**"Taken apart" (multi-f0 into S harmonic sources, S ≤ 6).**

- Gains: each source transposes with the H-tier physics (α, velocity tilt), so it
  behaves like the same notes played at the new pitch, which is exactly the ground
  truth. It could later offer per-note controls ("drop the third").
- Loses: when multi-f0 is wrong (a missed note, an octave error, a shared harmonic
  assigned to one note), the error is baked in and audible as a wrong note. Shared
  harmonics are split by amplitude ratio, which is a guess. Cost: S f0 tracks plus S
  sets of harmonics.

NMF, with harmonic templates or learned, was considered as the decomposition. It was
rejected for the shipped analyser: on 10 s it needs hundreds of iterations over a full
spectrogram, which takes many seconds in UI-thread JavaScript, and its output still
needs a harmonic fit for the synth. Iterative estimate-and-cancel gives harmonic
sources directly. It does go into the offline experiment as a check on multi-f0
accuracy.

**Choice by measurement (E2).**

- Setup: chords of 2–4 NSynth notes from the same held-out instrument and velocity,
  mixed at equal peak.
- Learn at the root. Play at 0, ±12 and ±24 semitones where all the notes exist.
- Ground truth: the same notes, mixed at the new pitches.
- Rule, fixed now: "taken apart" ships as the C tier if it beats "as one" on median
  MR-STFT distance at ±12 by at least 5 % **and** multi-f0 finds every note within
  50 cents in at least 80 % of chords. Otherwise C is coded as "one sound".
- Either way the report states what the user gains or loses, with the numbers.

Result: **pending E2**.

## 3. Transposition and velocity

What a sampler does wrong when it transposes by a ratio r:

- every frequency moves, including formants, body resonances and noise colour;
- time is scaled by 1/r, so attacks and decays speed up or slow down.

Cathulhu decides each of these separately:

| Aspect | Cathulhu | Evidence |
| --- | --- | --- |
| Pitch (f0, partials) | × r | by definition |
| Time: attack, decay, vibrato rate | fixed; the model time runs at real time | E3a: attack time vs pitch in NSynth |
| Spectral envelope (formants, body) | envelope at f / r^α, α ∈ [0, 1] ("Formant Follow"); α = 0 holds formants fixed, α = 1 is sampler-like | E3b fits α per family on the dev half |
| Noise colour | band centres × r^β | E3c fits β |
| Inharmonicity B (strings, piano) | B scaled by r^γ | E3d; physics predicts B ∝ f0² for a fixed string set, but a different key has a different string, so it is measured |
| Velocity: level | gain ∝ (v/v₀)^λ | E3e: fitted on notes with ≥ 3 velocities |
| Velocity: brightness | tilt of δ dB/octave per 6 dB of velocity gain, above f0 | E3e |

How E3b is measured, per dev instrument, for every note pair (root p, target p ± 12,
± 24, same velocity):

1. Learn the root.
2. Render the target with α on a grid of 0, 0.1, …, 1.
3. Compute the log-spectral distance (LSD) against the real target note.
4. α_family = the median of the per-pair argmins.

The fitted α becomes the default of the Formant Follow knob. The family-specific α is
not exposed, because the model doesn't know the instrument family; the analyser only
has the sound. If the per-family values spread a lot, the default is the dev-set median
and the report says how much is lost on families far from it.

Velocity (E3e) is the weakest evidence, because NSynth's test split has few
multi-velocity pitches. The fit uses every pitch with ≥ 2 velocities on the dev half.
The report states n and the confidence interval. Synthetic instruments
(`*_synthetic_*`) are left out of the velocity fit, since many have no velocity timbre
at all. They stay in the transposition gates.

Results: **pending E3a–e**.

## 4. Time

The model has its own clock, the **model time** τ ∈ [0, T], where T is the learned
length. A voice moves τ through the model.

- **Play** (the default). τ advances at `Speed` × real time. Speed runs 25–400 %, or
  is tempo-synced: with Sync on, T is stretched to a note length ("the whole sound
  lasts 1 bar"). This is a time stretch with no pitch change: a parametric model
  stretches for free.
- **Hold.** The analyser finds a **hold region** [h₀, h₁]: the steadiest window of
  ≥ 150 ms after the attack, chosen by lowest spectral flux of the model, or the last
  200 ms if none is steady. When τ reaches h₀ while the key is held, the voice stops
  advancing and **wanders** inside the hold region. τ follows a slow random walk,
  smoothed to under 2 Hz, between h₀ and h₁. Because the synth interpolates parameters
  and its phases run free, wandering has no seams and needs no loop points or
  crossfades. With the `Hold` toggle off, the sound plays through to its end, like a
  one-shot.
- **Release.** At note-off, τ jumps nowhere: it carries on from where it is, at Speed,
  into the learned decay after h₁, while the shared ADSR releases. A plucked sound
  therefore releases with its own learned decay *and* the ADSR. With a long ADSR
  release and the sound already ended, the last breakpoint holds while the ADSR fades.
- **Scan.** The `Position` param (0–100 %) sets where τ starts. With `Speed` at 0 %,
  τ stays at Position, and the knob scrubs through the sound, so a long texture
  becomes a wavetable-like pad. Position is modulatable by the shared LFO (§7).
- **Retrigger.** Each note-on starts its own τ at Position. A stolen voice keeps its
  oscillator phases and crossfades its parameters over 5 ms.
- **Blur.** Model parameters are averaged over a window of ±(Blur × 500 ms) in τ,
  computed on the breakpoints at control rate. At 100 % an evolving texture becomes a
  slow pad.

## 5. Model format

### 5.1 Container

```text
state = { "cathulhu": 1, "model": "<base64>", "tier": "H", "about": "<UI-only summary>" }
```

`model` ≤ 64 000 chars. The DSP reads only `model` (a fixed 64 000-byte text buffer,
decoded in place to ≤ 48 000 bytes). `about` holds UI facts such as the loss history,
in ≤ 1 KiB.

### 5.2 Bitstream (little-endian)

| Part | Bytes | Content |
| --- | --- | --- |
| Header | 32 | magic `CTH`, version, tier, source count S, lane count L, band count NB, breakpoint count F, duration T (ms, u16), root f0 (cents re 8.18 Hz, u16), hold h₀ and h₁ (breakpoint indices), peak loudness, flags |
| Source table | 6 · S | per source: harmonic count K, B (log-coded u16), f0 reference (u16 cents) |
| Lane table | 3 · L | per I/N lane: base frequency (u16, 1/4096-octave from 16.35 Hz), first and last breakpoint (u8) |
| Breakpoint times | 1 · F | Δt in ms (1–255); times are sparse |
| Per breakpoint | see below | |

Per breakpoint, by tier:

| Tier | Bytes per breakpoint |
| --- | --- |
| H (S = 1) | 2 (f0, cents re root, i16) + 1 (gain) + K (amplitudes, u8, 0.5 dB steps below the frame's gain; 255 = silent) + NB (noise, u8 dB) |
| I / N | 1 (gain) + L (amplitudes) + L · d (frequency deviation, i8 in 2-cent steps; d = 1 if any lane moves > 2 cents, else 0) + NB |
| C, taken apart | S × (2 + K_s) + 1 + NB |
| G | 1 (gain) + L × 2 (amplitude u8, frequency step i8 in 6-cent steps) + births × 2 (absolute frequency escape) + NB |

NB = 20 bands. The edges are spaced evenly on the ERB scale from 40 Hz to 20 kHz.
They are fixed, so they don't depend on the input or the sample rate.

### 5.3 Breakpoints

1. Analysis runs at a fixed 5 ms hop.
2. The encoder keeps a subset of frames such that linear interpolation between kept
   frames stays within ε dB of every dropped frame. The error is measured per lane and
   per band as RMS dB.
3. It starts at ε = 0.5 dB and doubles ε until the encoded model fits in 48 000 bytes.
4. Onsets are always kept, at the full 5 ms resolution for the first 50 ms after each
   onset. This is what keeps attacks sharp without storing them as audio.

The chosen ε is reported per sound. It is the codec's honesty meter.

### 5.4 Worked budgets

| Sound | Tier | Per breakpoint | Breakpoints at ε = 0.5 dB (estimate) | Total |
| --- | --- | --- | --- | --- |
| 4 s NSynth note, f0 = 262 Hz (30 harmonics < 8 kHz) | H | 2 + 1 + 30 + 20 = 53 B | ≤ 800 (no thinning) | ≤ 42.4 KB + header; fits even unthinned |
| 10 s cello at 48 kHz, f0 = 110 Hz (K capped at 128) | H | 151 B | ≤ 317 to fit, i.e. a mean Δt ≥ 31 ms | 48 KB; ε grows until it fits |
| 4 s bell, L = 64 | I | 1 + 64 + 20 = 85 B (+ 192 lane table) | ≤ 560 | 48 KB |
| 3-note chord taken apart, K_s = 40 | C | 3 × 42 + 21 = 147 B | ≤ 326 | 48 KB |
| 10 s loop, L = 48, ~2 births per breakpoint | G | 1 + 96 + 4 + 20 = 121 B | ≤ 396, i.e. a mean Δt ≥ 25 ms | 48 KB |

The caps are K ≤ 128 harmonics per source and L ≤ 96 lanes in total. Partials beyond
that are folded into the noise bands. The caps come from CPU, not bytes: 8 voices ×
128 oscillators is the ceiling the synth is designed to, and the measured CPU budget
(§9 C, **pending E6**) may lower it. If it does, the encoder keeps the strongest
lanes.

## 6. Synthesis (DSP)

### 6.1 Per voice, at control rate (every 32 samples)

1. Advance τ (§4), interpolate the two breakpoints around it (Blur widens this to a
   box average), and apply transposition, the timbre rules (§3), Brightness,
   Tone/Noise and velocity.
2. Write target amplitude and phase increment per oscillator. The amplitude ramps
   linearly over the 32 samples. The frequency steps at chunk boundaries (≤ 0.67 ms;
   within a breakpoint segment, the change across one chunk is a fraction of a cent).

### 6.2 Oscillators and noise

**Oscillators** run 4 lanes at a time in `F4`: a phase accumulator in [0, 1) and a
5th-order odd polynomial sine (error < −90 dB, checked in a unit test).

**Band-limiting.** A partial above 0.45 fs has its amplitude set to 0. Between 0.40 fs
and 0.45 fs its amplitude fades linearly, so a gliding partial never clicks in or out.
`crates/analysis` aliasing checks confirm this (§9 C).

**Noise.** Per voice: white noise through 20 band-pass SVFs (2-pole, Q from the ERB
width), 4 at a time in `F4`, each with a gain ramp. Band centres move by r^β; a band
above 0.45 fs is dropped.

**Mix.** Voice sum × ADSR × Volume. The output is mono on both channels, because the
model is mono: stereo files are summed to mono, and the description says so.

## 7. Playable parameters

| Param | What a producer hears |
| --- | --- |
| **Volume** | Loudness. |
| **Tone ↔ Air** | Balance of the pitched part against the breathy, noisy part. Left: pure, like an organ pipe. Right: just the breath, bow or hiss. |
| **Brightness** | Tilts the tone darker or brighter, like a gentle EQ that follows the note. |
| **Formant Follow** | How much the character moves with the note. Low: a voice or a body that stays the same size as you play up and down. High: like speeding up a recording ("chipmunk"). The default is measured (E3b). |
| **Formant Shift** | Makes the "body" bigger or smaller at a fixed pitch: a bigger guitar, a smaller voice. |
| **Stretch** | Inharmonicity. Pulls the overtones apart, towards a bell or piano-string sound, or pushes them into a pure, perfectly harmonic tone. 0 = as learned. |
| **Attack** | How hard the beginning hits: scales the noise and partial energy of the learned onset (the first 50 ms), from soft swell to extra snap. |
| **Speed** (+ Sync) | How fast the sound plays through its learned life, without changing pitch. Synced: the whole sound lasts a note length. |
| **Position** | Where in the sound each note starts. With Speed at 0, it scrubs through the sound: a long texture turns into a pad you can sweep. |
| **Hold** | On: a held key sustains the sound's steady part for as long as you hold it. Off: the sound plays out like a one-shot. |
| **Blur** | Smears the sound in time: details melt into a slow, soft pad. |
| **Velocity → Bright** | How much harder playing also means brighter, from 0 to the measured amount (E3e) and beyond. |
| Shared ADSR (+ Loop) | The amp envelope on top of the learned one. |
| Shared LFO ×1 | One LFO, routable by depth knobs to Position, Brightness and Pitch (vibrato), shown on the knobs (modulation buffer). |

Polyphony: 8 voices. Steal the oldest; a stolen voice crossfades over 5 ms.

## 8. Learning

### 8.1 The pipeline, in the UI, in chunks

The UI processes about 25 ms of work per chunk and yields between chunks, so the
progress bar moves and the page never freezes:

1. **Decode.** `decodeAudioData` at the file's rate. Sum to mono, trim silence below
   −60 dBFS, cut to 10 s (the UI says so if it cut), normalise the peak.
2. **Analyse** at a 5 ms hop:
   - STFT with a Blackman–Harris window, 46 ms long, zero-padded ×2;
   - peaks with parabolic interpolation on the dB spectrum;
   - f0 from YIN plus two-way mismatch;
   - partial tracking;
   - noise from the residual after subtracting the sinusoids' spectra, pooled into the
     ERB bands.
3. **Pick the tier** (§1) and fit B, the hold region and the onsets.
4. **Refine** by analysis-by-synthesis (§8.2).
5. **Encode** (§5.3). Check the size, then save once.

### 8.2 Analysis-by-synthesis

The loss is the multi-resolution STFT distance (§9 metrics), with FFT sizes 2048, 1024,
512, 256, 128 and 64. Each pass of the refinement:

1. Render the current model with the JavaScript reference synth (`learn.js`). Its
   output matches the Rust synth to within −60 dB; a test checks that parity through
   the packed wasm (§9 C).
2. For each breakpoint and each lane or band, compute the ratio of target to rendered
   energy in that lane's or band's region of the matching STFT. Update the amplitude by
   half that ratio in dB, a damped multiplicative update.
3. Keep the pass only if the MR-STFT loss drops. Stop after 8 passes, or when a pass
   gains less than 1 %.

The UI draws the loss as it falls.

This is gradient-free coordinate refinement. It fixes the biases that the analysis
leaves behind: window leakage, overlapping partials, residual noise that is really
partial energy, and the effect of breakpoint thinning.

### 8.3 Neural decoder or not (E5)

**Contender.** A DDSP-style decoder: a small MLP that maps (τ, loudness, f0) to
harmonic amplitudes and noise bands. Its weights are trained offline for each sound
(Python/numpy, `tools/cathulhu/neural.py`) and quantised to 8 bit, all inside the same
48 000 bytes. In the plugin, the network would be evaluated once, in `state_changed`,
into the breakpoint table, so its CPU cost is not on the per-sample path. That makes it
a fair contest of *representations at equal bytes*.

**Rule.** The neural decoder ships only if its median MR-STFT on the held-out H-tier
notes beats the parametric model's at equal bytes by ≥ 5 %, both at the root and at
±12. The report says which won, and by how much. Result: **pending E5**.

## 9. Gates

### Metrics

These are new analysers. Each is validated on signals with known answers before it is
used:

- **MR-STFT distance.** The mean over sizes {2048, 1024, 512, 256, 128, 64}
  (hop = size/4, Hann window) of spectral convergence ‖|S| − |Ŝ|‖_F / ‖|S|‖_F plus the
  mean |ln(|S| + 10⁻⁵) − ln(|Ŝ| + 10⁻⁵)|. Validation: 0 for identical signals; rises
  monotonically with added noise; a known value for a pure gain change.
- **LSD.** For each frame of a 2048-point STFT (hop 512), the RMS over bins of the dB
  difference, with both spectra floored at −80 dB re the reference's maximum; then the
  mean over frames above −60 dB. Validation: a 6 dB gain change gives 6.0 dB.
- **f0 error.** In cents: Cathulhu's own YIN on both signals, over frames voiced in
  both, median absolute. It is cross-checked against librosa pyin offline (E4).
- **Attack time.** 10 % → 90 % rise of the 2 ms-RMS envelope to its first maximum.
  Error in ms. Validation: linear ramps of a known length.
- **Transient smear.** The same rise time, measured on the energy above 2 kHz (above
  1 kHz on NSynth, whose band ends at 8 kHz). Error in ms. Validation: clicks convolved
  with known Gaussian blurs.

Every comparison matches the levels first: candidates are RMS-matched to the reference
over the compared span.

**The sampler baseline** gets the best version of itself: windowed-sinc resampling
(32 taps per side, Kaiser β = 9) of the learned recording by ratio r. Its length is
T/r, and every metric is computed over the span where both exist, so that a sampler
running out early isn't counted against it. It gets the same level match. No ADSR is
applied to either candidate, because NSynth notes carry their own.

**The low anchor** is the original, low-passed at 3.5 kHz (the MUSHRA anchor). Its
distance at the root sets the scale for the absolute thresholds.

### Phase A, the analyser (`learn.js`, tested in node and in `tools/cathulhu`)

| Test signal | Tolerance |
| --- | --- |
| Harmonic tone, f0 ∈ {55, 110, 440, 1760} Hz, known amplitudes | f0 within 1 cent; each harmonic above −40 dB within 0.5 dB |
| Stiff string, B ∈ {0, 10⁻⁴, 10⁻³} | B within 10 % (absolute 2·10⁻⁵ at B = 0) |
| Vibrato ±50 cents at 5 Hz | f0 track within 5 cents RMS |
| Inharmonic set of 8 partials (bell ratios), known decays | every partial found; frequency within 2 cents; decay rate within 10 % |
| Noise with a known band envelope and known time envelope (exponential and gated) | band energies within 1.5 dB; envelope within 1.5 dB RMS over time |
| Synthetic chords mixed from known harmonic notes (2, 3 and 4 notes; intervals including octaves and fifths) | every note within 20 cents in ≥ 90 % of chords; the report lists octave and fifth failures |
| Tier choice on the synthetic class set (20 per class) | ≥ 90 % correct per class |

**Independent reference (E4, offline).** On the NSynth held-out notes:

- f0: Cathulhu vs librosa `pyin` (median absolute difference in cents, over frames both
  call voiced);
- partials: Cathulhu vs sms-tools `harmonicModel` (per harmonic, the median amplitude
  difference in dB over frames where both find it).

Tolerances: f0 ≤ 10 cents median; harmonic amplitudes ≤ 2 dB median for the first 10
harmonics.

### Phase B, model and synth (`tools/cathulhu/eval.mjs`, uses the packed wasm)

| Tier | Data | At the root | Away from the root |
| --- | --- | --- | --- |
| H, notes | held-out NSynth, non-synthetic and synthetic reported separately | MR-STFT < the low anchor's; LSD ≤ 6 dB; f0 ≤ 10 cents; attack error ≤ 10 ms; smear ≤ 10 ms | at ±12 and ±24, median MR-STFT **and** median LSD below the sampler's, and Cathulhu better in ≥ 60 % of the pairs; f0 ≤ 10 cents |
| H, velocity | held-out notes with ≥ 2 velocities | — | LSD at the other velocity below the gain-only sampler's (it plays the learned velocity, rescaled) |
| C, chords | chords mixed from held-out NSynth notes | as H | as H, against the same notes mixed at the new pitch |
| I | held-out mallet notes, plus the synthetic bells | as H, without f0 | as H, without f0 |
| N | synthetic hits, plus NSynth notes the analyser calls N | MR-STFT < the low anchor's; attack ≤ 5 ms; smear ≤ 5 ms | not gated |
| G, loops and mixes | 10 s excerpts: sequences mixed from held-out NSynth notes (known content), and 20 clips from the local FMA set (never committed) | MR-STFT < 1.5 × the low anchor's; LSD ≤ 10 dB; onset times within 10 ms | not gated |

### Phase C, the plugin (`make check`, synthetic signals only, no `~/data`)

- Shared ADSR, EnvelopeView, modulation on the knobs, the shared LFO.
- **No aliasing.** A model with partials up to 20 kHz, played from key 24 to 108 at
  44.1 and 48 kHz: aliasing products ≤ −90 dB re the output, via `crates/analysis`.
- **CPU (E6).** 8 voices on the heaviest legal model (K = 128 per H source, and also
  L = 96 on G), blocks 1 and 4096, wrapped in `cpuLimit`. Ceiling: 12 % at 4096 and
  18 % at block 1, in line with the other instruments' ceilings (Sedere's worst case:
  16 / 20).
- **State.** The UI never saves over 64 KiB (a test feeds it a 10 s white noise and a
  10 s mix). The DSP accepts every encoder output, falls back on truncated or fuzzed
  input with no fault, and never allocates in `state_changed` or `process` (harness
  growth check).
- **Parity.** The JS reference synth and the wasm agree to within −60 dB.
- `make check` green. `make host` clean. The UI loads with no console errors.

### Phase D, listening

`tools/cathulhu/listening/build.mjs` writes one self-contained HTML page into
`~/data/cathulhu/listening/`. It holds NSynth audio, so it is not committed. The page
runs:

- **MUSHRA:** a hidden reference, the low anchor, Cathulhu and the sampler, at the root
  and ±12, ±24, for notes and chords; at the root for loops.
- **ABX:** Cathulhu vs the sampler at ±12.

The order is randomised from a seed, and the page exports a JSON result. Results need
human listeners and are **pending** until producers take it. No listening result is
claimed before then.

## 10. Phases

1. **A:** `learn.js` analyser, metrics, Phase A tests, E1, E4.
2. **B:** format, encoder and JS synth; then the Rust decoder and synth; eval.mjs; E2,
   E3, E5.
3. **C:** plugin, UI, theme, icon, description, the gates in `make check`, E6.
4. **D:** listening kit.

Every pending item above is closed in [report.md](report.md), with its number or with
the word "missed".

## 11. What changed after measurement

The sections above are the design as it was registered before any code. Building and
measuring changed the following. Each change is listed with its reason; none moved a
gate threshold. Where a test signal changed, the report says what the first run gave.

| Where | Registered | Shipped | Why |
| --- | --- | --- | --- |
| §1 tier rules | One harmonic share; E_H ≥ θ_H = 0.8 → H | Two shares. A tight one (5 cents + ⅛ bin) for "one clear note" and for telling chords apart; a loose one (1.5 % + ¼ bin), θ_note = 0.4, for every other note. A bell rule (stable share − loose share ≥ 0.15 → I). A phrase needs ≥ 2 pitch plateaus as well as a pitch-set change. | On NSynth dev notes, vibrato and jitter put real harmonics outside the tight window: 145 of 206 notes passed. With the loose share and the fitted θ_note: 174 of 206. The synthetic class gates (A7) still pass. |
| §1 pitch range | YIN from 40 Hz; windows ≤ 93 ms | From 30 Hz; windows ≤ 150 ms | NSynth goes down to 27.5 Hz; notes below 40 Hz fell to G. |
| §2 chords | C tier "taken apart" if E2 says so | Chords are coded as one sound (tier `c`); "note by note" is an explicit choice | E2: neither beat the other by 5 %, and multi-f0 found every note in 20 of 40 chords (gate 80 %). |
| §3 defaults | α, β, velocity "fitted" | Formant Follow 0.9, noise follow 0, tilt 0.47 dB/oct per 6 dB of velocity, gain ∝ velocity | E3b, E3c, E3e on the dev half. NSynth notes are level-normalised, so gain against velocity can't be measured: gain ∝ velocity is a convention, not a fit. |
| §5.2 format | Lane table 3 B; f0 per breakpoint in cents | Lane table 4 B (frequency, moving flag, a spare byte); f0 as i16 tenths of a cent | Simpler alignment; the cost is 1 B per lane. |
| §5.3 breakpoints | 5 ms onset grid | Plus two breakpoints at each onset, found to the millisecond: just before it, and at it | The 5 ms grid and the long analysis windows let the model rise early (attack errors twice the original's). Designed on held-out notes after the first run (report: "How held-out data was used"); it sharpened the mallets' attacks, not the notes'. |
| §6.1 synth | Frequencies interpolated in log f | Linear in Hz between breakpoints (≤ 255 ms apart) | `pow` per oscillator per chunk cost about a fifth of the CPU. Breakpoints are close, so the curves differ by well under a cent. |
| §6.2 oscillators | 5th-order sine, < −90 dB | Degree-9 odd minimax, −104.5 dB; f64 phase accumulators re-synced every 32 samples | Degree 5 doesn't reach −90 dB over a full period. f64 re-sync: f32 increments drifted phases to −55 dB parity over 0.6 s. |
| §8.2 refinement | Spectral passes only | Plus a temporal pass on onset breakpoints (±2.5 ms energy) | See §5.3. |
| §8.1 learning in chunks | "about 25 ms of work per chunk" | Every stage yields; the longest freeze measured is 1.3 s (10 s at 44.1 kHz, `tools/cathulhu/stalls.mjs`), and the whole learn takes 19–21 s | The first build froze the page for up to 14 s: rendering, thinning and tracking ran without yielding. They were then made resumable. |
| §6 synth: LFO | (not specified) | The LFO steps every 128 samples, on a grid that runs on across blocks | It was read once per block: at block 4096, a vibrato moved 12 times a second. A grid restarted every block put S&H edges and the Delay's end where the host's blocks fell. |
| §9 C state | Corrupt input never faults | And a corrupt state arriving while a valid one waits for the voices to fade cancels the swap | Found in review: the half-overwritten spare model would have been swapped in. |
| §8.1 analysis | Noise from excised bins | Plus a leakage correction (Richardson–Lucy on the window's band leakage matrix) and per-band time smoothing over ~2/bandwidth | Bands below 150 Hz are narrower than the main lobe (A5's lowest band read 3 dB low), and short-frame band powers flicker by ±3 dB. |
| §7 params | "Attack" | "Snap" | The shared envelope owns the name Attack. |
| §9 A5 signal | 1.2 s noise | 3 s noise | The truth is the nominal band power; 0.4 s of a 65 Hz band strays by ±0.8 dB by itself. The 1.2 s run missed by 0.09 dB (1.59 dB). |
| §9 metrics | 2 ms block RMS | 2 ms sliding RMS every 0.25 ms; attack climbs to the local maximum | Blocks of 2 ms quantised a 3 ms edge; found when validating on known edges. |
