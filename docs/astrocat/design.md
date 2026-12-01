# Astrocat: design

A particle synth. A note fires particles from one emitter into a small 3D solar
system. Every particle is an oscillator; planets bend the sound of the particles
that pass near them; the camera is the listener.

```text
  note ─► voice ─► cloud (≤ 48 particles) ─► 48 soft squares ─► L/R ─► × amp ADSR × velocity ─┐
                    ▲ gravity (emitter + 5 planets)                                            │
                    │ planets' effects (tune, level, wave, pulse, detune, grit, capture)       ├─► Volume ─► DC block ─► out
                    │ listener (pan, distance, air, Doppler)                                   │
                  params (control rate, 750 Hz)                     other voices ─────────────┘
```

Status: Phases 0, 1 and 2 are done: the engine, its proof, and the plugin (§13).
Section 11 has the measured numbers; section 12 has the decisions I made for you and
the questions only you can answer.

---

## 1. Roles

Four musical roles. Each is a preset that the renders, the sweeps and the tests share
(`plugin.json`), and each has a target the tests check (`tests/renders.rs`):

| Role | Preset | What it is | Target (measured, §11) |
| --- | --- | --- | --- |
| Evolving pad | Nebula Pad | A slow stream of swelling particles on a ring that faces you, passing a Wave planet and a Detune planet | dense (≥ 20 particles), wide (side/mid ≥ −16 dB), dark (centroid < 400 Hz) |
| Arp cloud | Arp Cloud | Short plucked particles spiral out on a pentatonic spread; a Pulse planet narrows them, a Level planet spotlights them | sparse (4–16 particles), brighter than the pad |
| Riser | Event Horizon | A shell of 48 particles spirals into a black hole at the centre, speeding up and climbing in pitch until it is swallowed | centroid of its 4th second ≥ 1.25 × its 1st |
| Percussive scatter | Star Scatter | One burst of struck particles flies out in every direction, fizzing through a Grit planet | brightest of the four; every hit falls ≥ 20 dB within its 0.5 s |

### Every param moves between the roles

| Param | Pad | Arp | Riser | Scatter | What it does |
| --- | --- | --- | --- | --- | --- |
| Mode | Stream | Stream | Burst | Burst | particles all at note-on, or a stream while the key is down |
| Count | – | – | 48 | 24 | burst size |
| Rate | 6/s | 16/s | – | – | stream rate |
| Life | 6 s | 0.6 s | 20 s | 0.35 s | each particle's lifetime |
| Contour | +1 (swell) | −0.7 | 0 (flat) | −0.6 (struck) | a particle's level over its life |
| Speed | 1.05 | 2.5 | 0.15 | 8 | launch speed (units/s) |
| Gravity | 0.8 | 0.5 | 0.1 | 0 | the emitter's pull: orbits vs free flight |
| Spin | 1 | 0.4 | 1 | 0.2 | launch straight out (0) … round the aim (±1) |
| Spread | 20° | 60° | 180° | 180° | cone or ring thickness |
| Pattern | Ring | Spiral | Cone | Cone | where particles are born and which way they go |
| Tilt | 75° | 80° | – | – | the aim: up (0°) … toward you (90°) |
| Radius | 0.7 | 0.15 | 1.4 | 0.3 | the emitter's size: where particles are born |
| Wave min/max | 0–0.3 | 0.2–0.8 | 0.3–0.7 | 0.5–1 | each particle's sine→square |
| Level min/max | −4–0 | −12–0 | −6–0 | −18–0 dB | each particle's level |
| Pitch Spread | 12 | 24 | 0.2 | 36 st | each particle's offset from the note, ± |
| Scale | Fifths | Pentatonic | Off | Off | snaps the offset |
| Space | 0.5 | 0.8 | 1 | 1 | how much distance changes level and tone |
| Doppler | 0.2 | 0.1 | 0.5 | 0.5 | pitch from radial speed |
| Planets | Wave, Detune | Pulse, Level | Black Hole | Grit | §6 |

Seed and Volume are not role params: Seed picks another, equally good cloud (§9).

**Caveat from the sweeps (§11):** Spin, Tilt, Space and Doppler barely move the
broad measures (centroid, width, motion) at the default setting. What they change is
*how* the cloud moves (orbit shapes, swoops). They stay until you have listened to
`sweep-spin.wav`, `sweep-tilt.wav`, `sweep-space.wav` and `sweep-doppler.wav`
(question 5).

---

## 2. Physics

Units: one length unit is the size of the system (planets orbit within 1.5), time is
in seconds. The emitter sits at the origin.

**Equations of motion.** Particles are test masses: they feel the emitter and the
planets but not each other (that would be O(n²) and buys nothing audible).

```text
  a(x) = Σ_j  GM_j · (p_j − x) / (|p_j − x|² + ε_j²)^(3/2)          Plummer softening
  Φ(x) = Σ_j −GM_j / √(|p_j − x|² + ε_j²)                           (for the energy check)

  GM_emitter = Gravity (0 … 4)          ε_emitter = 0.08
  GM_planet  = 2 · Pull (−2 … 2)        ε_planet  = 0.06      (negative Pull repels)
```

**Integrator.** Velocity Verlet ("kick, drift, kick"): symplectic and time-reversible,
one force evaluation per step, and a bound orbit keeps its energy instead of
spiralling out.

```text
  v½ = v + a·dt/2      x' = x + v½·dt      a' = a(x')      v' = v½ + a'·dt/2
```

**Control rate and interpolation.** One step every 64 samples (dt = 1.33 ms at 48 kHz,
750 Hz). At each step a particle's place becomes its oscillator's targets (pitch,
pulse shift, rounding, left and right gain, grit); inside the chunk the bank ramps
linearly to them, sample by sample. The grid counts from each voice's note-on, across
host blocks, so the block size never moves it (§9).

**Stability.** Leapfrog is stable for ω·dt < 2. The fastest motion is deep in a
softened core, ω² = GM/ε³: 88 rad/s for the emitter at Gravity 4, 96 rad/s for a
planet at Pull 100 %, 131 rad/s for both on top of each other. At the longest step
(44.1 kHz, 1.45 ms) that is ω·dt ≤ 0.19.

**Speed clamp.** |v| ≤ 8 units/s, applied after each step. It bounds Doppler and
keeps a particle from crossing a softening radius in one step (8 × 1.45 ms = 1.2 cm
≪ 6 cm).

**Capture and escape.**
- A **Black Hole** ends a particle that crosses its horizon (a sixth of its Reach), once
  the key is up. While it is down, the hole holds the particle on its horizon (§12, answer 6).
- A particle farther than 4 units from the emitter *and* moving away has escaped.
- Either way it fades out over 8 steps (10.7 ms) and its slot frees.

**Sample rate.** dt is 64 samples, so trajectories at 44.1 kHz and 48 kHz differ
slightly. At one rate, every render is identical.

---

## 3. Voices, particles and how they end

- 8 voices × 48 particles = 384 at most (§4).
- **Note-on** takes a silent voice, else the oldest released one, else the oldest.
  A **stolen** voice fades out over 5 ms before the new note starts in it.
- The **same key again** releases the old cloud (it rings out) and starts a new
  voice.
- **Note-off** stops the stream; the shared amp ADSR (on the voice's sum) releases
  the whole cloud. When the release ends, the particles go with it.
- **Stream full** (48 alive): new births are dropped, not stolen, so nothing that
  sounds is cut.
- **Birth**: a 4 ms S-curve fade-in; pitch and shape start at their targets (no glide
  in from the slot's last particle).
- **End of life**: the Contour reaches 0 through at least a 10 ms fade.

Every one of these paths is a case in the click test (§11).

---

## 4. Budgets

**The oscillator first.** A bank of soft squares (§10), four particles per SIMD
register, measured on wasm in Node before anything else was built:

| Particles | block 1 | block 32 | block 128 | block 4096 |
| --- | --- | --- | --- | --- |
| 48 | 1.16 % | 0.61 % | 0.60 % | 0.58 % |
| 384 | 5.46 % | 3.68 % | 3.66 % | 3.67 % |

That is about 0.0096 % of real time per particle (2 ns per particle-sample).

**Caps.** 48 particles per voice, 8 voices, 384 in all. The UI's buffer can show all
384, so there is no "invisible" particle.

**Whole plugin, worst case** (every voice full, five planets pulling, Doppler and Grit
on; `test.mjs`, wasm):

| | block 1 | block 128 | block 4096 |
| --- | --- | --- | --- |
| measured | 11.3 % | 8.1 % | 8.0 % |
| ceiling | 25 % | 15 % | 15 % |

The oscillators are about half of that, the control step (physics, planets,
listener: about 100 to 200 ns per particle per step) the other half. At 32-sample
steps the control step was two thirds and the total 11.5 %, which is why it runs at 64. If Phase 2's filter and LFO
push past the ceiling, the control step goes to SIMD next (four particles per lane,
like the bank).

**Per process call** nothing scales with the particle count: params are compared
with the last block and the sky is resolved only when something changed; the UI's
views are written every 1024 samples (about 47 times a second), not per block.

**Buffers** (16 buffers, 2048 floats):

| Buffer | Floats | Contents | Phase |
| --- | --- | --- | --- |
| `particles` | 384 × 4 = 1536 | x, y, z, ±level per slot; the sign flips at every birth in the slot (so a reused slot never draws a tail across the sky); all 0 for a free slot | 1 |
| `env-22` | 8 × 3 = 24 | amp ADSR: stage, progress, level per voice | 1 |
| `env-<filter>` | 24 | filter ADSR | 2 |
| `lfo-<base>` | 24 | cutoff LFO: phase, output per voice | 2 |
| `modulation` | 1 × 2 = 2 | [Cutoff id, Hz] for its knob's arc | 2 |
| `planets` | 5 × 4 = 20 | where each planet is now (it orbits), and its glow | 1–2 |
| **total** | **1630** in 6 buffers (as built; the test host reports the same) | | |

In silence every buffer is exactly zero and stops changing (tested), so the kit drops
them and the UI draws nothing.

**Memory**: 8 voices × (48 particles + their bank) ≈ 70 KB.

---

## 5. The listener

The camera is the listener: eye at (0, 0.9, 2.6), looking at the emitter, up +y, a
60° wide view. The UI draws the sky through the same camera, so a particle is heard
where it is seen.

```text
  pan       = clamp( sin(azimuth) / sin 30°, −1, 1 )     the view's edges are the speakers;
                                                          continuous everywhere (behind you
                                                          it folds to the front)
  gains     = L √((1 − pan)/2),  R √((1 + pan)/2)         equal power
  level     = 1 + Space · (min(D_ref / d, 3) − 1)         D_ref = 2.75, the emitter's distance
  air       = wave − Space · 0.6 · clamp(d / D_ref − 0.5, 0, 1)   far particles are rounder
  Doppler   = f · c / (c + Doppler · v_r),  c = 30 units/s, |Doppler · v_r| ≤ c/2
```

Air is not a filter: it moves the particle's own wave toward the sine (§10), which
costs nothing.

**What it replaces in the planet list:** your **Width** (a particle's width *is* where
it is), and the level and tone that distance gives anyway. The Level planet stays: it
is a place, not a distance (a spotlight, or a dark moon).

---

## 6. Planets

Up to five, each nine params: **Type**, **Pull** (mass; negative repels), **Reach**
(radius of influence), **Curve**, **Far**, **Near**, and its place: **Orbit**,
**Angle**, **Height**.

```text
  proximity p = clamp(1 − distance / Reach, 0, 1)
  shaped      = p / (p + k·(1 − p)),   k = 4^(−Curve)      (no powers, never NaN)
  amount      = Far + (Near − Far) · shaped                (Near < Far is fine: inverted)
```

"Far" applies to every particle outside the reach, so a Level planet with Far −100 %
and Near 0 % is a spotlight: silence everywhere except near it.

| Type | Amount ±100 % means | Several of them |
| --- | --- | --- |
| Level | gain ×0 … ×2 | multiply |
| Tune | ±24 semitones | add |
| Wave | the wave −1 … +1 toward sine/square | add |
| Pulse | the soft square's edges move (shift ±0.85): pulse width | add |
| Detune | each particle its own random share of ±50 cents | add |
| Grit | noise on the amplitude (airy, rough) | add, clamp 0…1 |
| Black Hole | like Tune (a red shift, usually down), and it ends particles that cross its horizon | add |
| Cutoff | the voice's filter cutoff, ±4 octaves (added after review) | add, then averaged over the voice's particles, weighted by level |
| Resonance | the voice's filter resonance, ±1 (added after review) | add, then averaged likewise |

The filter belongs to the voice, not to a particle, so the Cutoff and Resonance planets
act on the level-weighted average of what they ask of each of the voice's particles,
updated every control step and ramped per sample. With nothing sounding, the filter
keeps its last value. Tested: a Cutoff planet at −50 % takes 14 dB off the energy above
400 Hz of a C3 square through a 1 kHz low-pass (budget 6 dB), and a Resonance planet
puts the spectrum's peak at 916 Hz (cutoff 1 kHz).

**Your list, and my verdicts:**
- **Amplitude** → Level. Kept.
- **Tune** → Tune. Kept.
- **Per-particle tone** → Wave. A filter per particle would be redundant rather than
  ruinous: a resonant SVF is about ten operations per sample per particle (+30 % on
  the bank) plus coefficients at the control rate, and its job (brightness) is what
  the soft square's Wave already does for free and without aliasing. Resonance
  belongs on the voice's filter (Phase 2).
- **Pulse width** → Pulse. Kept, and free: it is the shift c in the formula (§10).
- **Width** → dropped: the listener does it (§5).
- **New:** Detune (chorus-like shimmer near a planet), Grit (the scatter's fizz) and
  Black Hole (capture: a riser has to end somewhere).
- **Rejected:** Drive/fold. The soft square *is* a drive (sine → square is
  saturation), and folding per particle would alias. Drive goes on the voice filter.

---

## 7. The emitter

Exactly one, at the origin.

| Param | Range | Note |
| --- | --- | --- |
| Mode | Burst / Stream | |
| Count | 1–48 | Burst only (shares the cell with Rate in the UI) |
| Rate | 0.5–64 /s | Stream only |
| Life | 0.05–20 s | |
| Contour | −1 … +1 | struck … flat … swell |
| Speed | 0–8 units/s | launch **speed**. "Velocity" only ever means the note's, which sets level only |
| Gravity | 0–4 | the emitter's **mass** (renamed: "mass" could mean a particle's) |
| Spin | −1 … 1 | turns the launch from straight out to round the aim: sets the orbits |
| Spread | 0–180° | cone half-angle, or a ring's thickness |
| Pattern | Cone, Ring, Spiral, Pulsar | Ring: the golden angle apart; Spiral: 30° apart in order (a stream draws arms); Pulsar: two opposite jets |
| Tilt | 0–180° | the aim (your "direction"), one angle: up → toward you → down |
| Radius | 0–1.5 | the emitter's size, where particles are born |
| Wave min/max | 0–1 | each particle draws its sine→square in this range |
| Level min/max | −24–0 dB | each particle draws its level |
| Pitch Spread | 0–48 st | each particle draws an offset in ±spread |
| Scale | Off, Chromatic, Major, Minor, Pentatonic, Fifths, Octaves | snaps the offset |

**Renames:** "shape" → **Pattern** (Wave and the LFO already have shapes), "mass" →
**Gravity** (emitter) and **Pull** (planets), "min → max amount" → **Far → Near**,
"direction" → **Tilt**, "velocity" → **Speed**.

**Added (not in your list):**
- **Radius.** Orbits need it: born inside the softened core, a particle can't reach
  a wide circular orbit without escaping.
- **Contour.** It is the difference between a pad's swell and a scatter's strike.

**Dropped:** a second aim angle (azimuth). With the listener in front, Tilt alone
moves a ring from flat to facing you, and that is what changes the sound.

Counts and rates are normalised: the cloud's level is scaled by 1/√(expected
particles), so Count and Rate change density, not loudness.

---

## 8. Where planets live: params, not custom state

**Recommendation: params (45 ids).** They are automatable (moving a planet through a
cloud during a track is the performance gesture this instrument is built for), presets
are param sets in this repo, and the DSP reads them every block. Custom state arrives
at most once a second and can't be automated.

**Placing a planet in 3D on a 2D screen:**
- Drag the planet itself and it slides in its orbital plane (the plane at its
  height): the mouse ray is cut with that plane, giving Orbit and Angle.
- Shift-drag, or drag its "stalk" (a thin line down to the plane), and it moves up or
  down: Height.
- The plane is drawn as a faint ellipse while dragging; the knobs show the same three
  params for exact values.

---

## 9. Determinism

- **Seed of a note:** `lowbias32(Seed · φ ⊕ hash(key) ⊕ hash(variation))`.
  - With Vary off, the variation is 0: the same note with the same Seed renders the
    same every time (tested, with the planets still).
  - With Vary on (the default), it is the bar the note starts in while the transport
    plays, read from that block's own transport (a note arrives before its block), so
    the first note after play or a seek gets its bar. Stopped, it is the note's count
    since the last reset.
  - Either way it never reads the clock, so live and offline renders agree. Tested on
    the wasm: a note at bar 3 played through from bar 1 equals one started at bar 3,
    and bar 4 differs.
- **A particle's draws:** `hash(note seed, particle index)`: direction, pitch offset,
  wave, level, detune share, start phase. Grit's noise is seeded from the note too.
- **Velocity** sets level only.
- **The clock:** each voice counts its 64-sample control steps from its note-on, across
  host blocks. Ramps, envelopes, the volume smoother and the DC blocker run per sample.
  Output is bit-identical at block sizes 1, 7, 64, 128, 1000, 4096 and random (tested).
- **`reset()`** restores every voice, counter, smoother and filter: after a reset
  the plugin plays exactly like a fresh instance (tested, and in
  `scripts/determinism.test.mjs` on the wasm).

---

## 10. The oscillator: a soft square with a known bandwidth

```text
            s + c
  y = ──────────────── · norm        s = sin θ,  c = pulse shift,  δ = rounding
      √((s + c)² + δ²)
```

- Large δ gives a sine; small δ gives a square; c moves its edges (pulse width).
- It is analytic in θ except where sin θ = −c ± iδ, so for c = 0 its n-th harmonic
  falls like e^(−n·asinh δ). The bandwidth can therefore be *set*:
  - Wave maps to a decay d between 6 nepers per harmonic (a sine to −104 dB) and
    0.01 (a hard square), evenly in log terms.
  - d never drops below 6.9 nepers (60 dB) divided by the number of harmonics that
    fit under Nyquist.
  - A square at C7 plays as a rounded square; at C3, as nearly a hard one.
  - No oversampling, no tables.
- **Cost:** one polynomial sine (−104 dB), a multiply-add, a square root and a
  division per sample, four particles at a time.
- **Above 0.40 fs** a particle fades out, silent by 0.45 fs, after Tune, Doppler and
  Detune.
- The formula, its decay rate (measured within 10 %) and its peak normalisation are
  unit-tested in `crates/dsp/src/soft_square.rs`.

---

## 11. Phase 1 proof: thresholds and measurements

Numbers are from `cargo test -p nxs-astrocat` and `plugins/astrocat/test.mjs`;
`make test` prints them from `target/budgets/`.

**Not every threshold came before its number.** What changed after a first
measurement:
- **Energy.** The first metric was the worst momentary relative excursion against
  E(0). It read 1.44e-3 against 1e-3. It is now the drift of the mean (first 2 s vs
  last 2 s) relative to K + |Φ|, which is what "drift" means for a bounded leapfrog
  error, with the swing reported and bounded separately (1e-2).
- **Clicks.** The metric was redefined twice:
  - First it was relative to the whole take's average power, which punishes
    percussive sounds.
  - Then it was relative to the sound within ±10 ms, which reads f32 rounding in the
    last whisper of a fade as a click.
  - Then it got its floor, 40 dB under the take's loudest moment. The −60 dB
    threshold itself didn't change.
- **Role targets and CPU ceilings** were chosen after seeing the numbers (the roles'
  presets were then tuned to meet them). Treat them as regression guards, not as
  independent evidence that the roles sound right: nothing has been listened to yet.

Thresholds set before measuring and not changed: aliasing (−60 dB), stereo tracking
(0.02), determinism and reset parity (bit-identical), the fault fuzz.

| Test | Threshold | Measured |
| --- | --- | --- |
| Energy drift: 12 bound particles + a pulling planet, 18 s; mean of the last 2 s vs the first 2 s, relative to K + \|Φ\| | < 1e-3 | **1.2e-5** (largest swing 2.9e-3, budget 1e-2; clamp never engaged) |
| Speed clamp in a deep well (Gravity 4, a Pull 100 % planet on the emitter) | ≤ 8 units/s | holds |
| NaN fuzz: 40 edge cases (planets on the emitter and on the camera, max masses, zero spread/radius/speed, every type) and 60 random param sets, 8 notes + a steal, keys 0 and 127, random blocks 1–4096, at 44.1, 48 and 96 kHz | finite, guard never engaged, peak < 4 | all finite, worst peak 1.31 |
| Clicks: sine particles; loudest 1 ms frame above 8 kHz relative to the sound within ±10 ms (floored 40 dB under the loudest moment) | < −60 dB | births −67.0, burst of 48 −71.3, deaths −67.0 (flat) / −63.7 (struck), note-off −60.2†, steal −69.0, same key −60.2†, escape −66.7, capture −63.0 |
| Aliasing: one still particle, Wave 100 %, folded partials vs harmonics | < −60 dB | C7 square −85.8 (44.1k) / −90.9 (48k); C7 pulse −93.6 / −94.5; C7 + 12 st by Tune −82.4; C5 −86.3 / −93.1; C3 −106.2 / −96.0 |
| Determinism: defaults and the four roles at block sizes 1, 7, 64, 1000, 4096 and random vs 128 | bit-identical | identical |
| Reset parity: played, every param moved, reset → vs fresh | bit-identical | identical |
| Same note + Seed repeats; another Seed differs | identical / different | yes / yes |
| Stereo: one particle on a circular orbit; measured position (P_R − P_L)/(P_R + P_L) vs the pan computed from the x, y, z in the UI buffer through an independent copy of the camera | < 0.02 | **0.0003** over pans −0.44 … 0.44 |
| Worst-case CPU (wasm, `cpuLimit`), before the filter (with it: §13) | 15 % / 25 % (block 1) | 8.0 % / 11.3 % |
| …with a planet automated every block (every block re-reads the settings) | 15 % / 25 % (block 1) | 7.9 % / 13.8 % |
| Silence: every buffer all zeros and unchanged | exact | yes |

† The two thinnest margins are not a particle switching: they are the shared amp
ADSR ending its release (it cuts to 0 at −80 dB, by design, in every plugin), 66 ms
after note-off and 61 dB under the take's loudest moment; the click itself is near
−120 dBFS. A 0.2 dB margin may still flip on another machine's libm (CI); if it does,
the fix belongs in that test's reading of the release's end, not in a looser floor.

Two new analysers in `crates/analysis/src/stereo.rs`, each validated on signals with
known answers first: `position` (reads an equal-power pan p exactly) and
`side_to_mid_db` (p = 0.5 reads −11.4 dB, as the pan law says).

**Roles, measured** (`target/astrocat/role-*.wav`):

| Role | Centroid | Width (S/M) | Motion | Density | RMS | Peak |
| --- | --- | --- | --- | --- | --- | --- |
| Nebula Pad | 224 Hz | −14.4 dB | 0.13 | 62.8* | −25.6 dB | −8.4 dBFS |
| Arp Cloud | 415 Hz | −19.3 dB | 0.10 | 8.7 | −32.0 dB | −17.2 dBFS |
| Event Horizon | 289 Hz | −10.7 dB | 0.29 | 48.0 | −22.9 dB | −11.3 dBFS |
| Star Scatter | 988 Hz | −18.6 dB | 0.20 | 24.0 | −38.1 dB | −15.0 dBFS |

\* three voices (a chord). The riser's centroid climbs from 256 Hz in its first second
to 342 Hz in its fourth (numbers in this table predate the review in §12).
"Motion" is the standard deviation of the stereo position over 50 ms windows. For
scale, an equal-power cloud spread evenly over the whole stereo field reads −9 dB
side/mid.

**What Phase 1 changed in the design:**
- The first riser was a stream into a black hole. A stream settles into a steady mix
  of young and old particles after one fall time, so nothing rose across the note
  (222 → 223 Hz). A riser needs the whole cloud to evolve together: now a burst on a
  shell that falls in.
- Pan was sin(azimuth), which put the whole system within ±0.2. The view's edges
  are now the speakers.
- A newborn particle used to glide in from its slot's old pitch (−47 dB clicks).
  It now starts at its own pitch, with a 4 ms S-curve fade-in.

**Sweeps** (`target/astrocat/sweep-*.wav`, a held C4 from the defaults, 3 s per
value; `target/budgets/astrocat-sweeps.txt` has every number):
- Speed moves width (−20.6 → −3.8 dB) and density (escapes at 6).
- Radius moves width (−43.5 → −8.0 dB).
- Gravity moves width (−7.9 → −23.0 dB).
- Pattern moves centroid (Cone and Pulsar ≈ 235 Hz, Ring and Spiral ≈ 355 Hz).
- Pitch Spread, Wave and a Tune planet's Near move centroid strongly.
- Contour moves level and peak.
- Spin, Tilt, Space and Doppler hardly move these averages at the defaults (see §1).

---

## 12. Decisions, and your answers (review of 2026-12-01)

**Decided by me:**
- Planets are params (§8).
- Particles don't attract each other.
- One aim angle.
- Radius and Contour added.
- Black Hole, Detune and Grit added; Width dropped.
- Air is the wave, not a filter.
- A stolen voice fades over 5 ms before the new note starts.
- A repeated key layers a new cloud over the old one's release.

**Your answers, and what they became:**

1. **Planets orbit.** A new param, **Orbits** (Still, 1 … 64 bars), sets how long
   one turn takes at orbit 1. Each planet's period grows as orbit^1.5 (Kepler), so
   inner planets overtake outer ones.
   - Angle is the planet's place at song position 0.
   - While the transport plays, planets follow the song position, so live and render
     agree.
   - Stopped, they move only while a voice sounds, so a silent, stopped sky stands
     still and the UI draws nothing. Like the shared LFO, a reset (the transport
     stopping) puts them back at their song-position-0 places.
   - A `planets` buffer (5 × 4 floats: where each planet is, and a glow for later)
     lets the UI draw them exactly where the DSP has them. Buffers: 1630 floats in 6.
2. **Vary** (default On). While the transport plays, a note's seed also takes the
   bar it starts in (live = render). Stopped, it takes the note's count since the
   last reset. With Vary off and Orbits Still, the same note and Seed repeat exactly
   (tested both ways, and reset parity still holds).
3. **The camera stays fixed.**
4. **8 voices × 48 particles.**
5. **Spin, Tilt, Space and Doppler stay.**
6. **The riser hangs.** While the key is down, a black hole holds the particles that
   reach its horizon: they are put back on it, lose their inward speed, and slide
   round the edge at the pitch the horizon gives them. At note-off it swallows them
   (tested: 48 held after 7 s, 0 within 0.1 s of note-off).
7. **Hotter.** The cloud is +6 dB, default Volume 0 dB, and each role has its own
   Volume.

   | Role | RMS | Peak |
   | --- | --- | --- |
   | Nebula Pad | −19.3 dB | −4.5 dBFS |
   | Arp Cloud | −19.8 dB | −7.7 dBFS |
   | Event Horizon | −14.6 dB | −4.2 dBFS |
   | Star Scatter | −26.2 dB (sparse hits) | −1.9 dBFS |

   The role test now requires peak ≤ −1 dBFS and RMS ≥ −27 dB.
8. **The cat sits beside the galaxy.** The palette is mine to choose: something
   cosmic, a nebula (Caticom already has lavender).

**The sweeps sounded bad. Cause, measured:** Doppler. The speed of sound was
4 units/s and default particles pass the core at about 5 units/s, so even Doppler
30 % swung pitch by up to 3–11 semitones in the sweeps (Star Scatter: 12). It is
now 30 units/s:
- Doppler 100 % bends at most about −4 … +5 semitones at top speed.
- The pad, arp and riser swing at most 0.1–0.2 semitones.
- The sweeps swing at most 0.5–1 semitone.
- The default Detune planet is halved (Near 30 %).

---

## 13. Phase 2: the plugin

### Sound

- **Filter, per voice:** drive (tanh, ADAA, 0 … +24 dB in, half that back out), then a
  low-pass TPT SVF.
  - Its cutoff is set once per control chunk and ramped per sample:
    Cutoff · 2^(Filter Env · fenv + LFO Cutoff · lfo + Key Track · (key − 60)/12).
  - Resonance takes the damping from 2 down to 0.04.
  - A new note starts at its own cutoff instead of sweeping in.
- **Shared blocks:** the amp ADSR (22) and the filter ADSR (83), and the LFO (91) on
  cutoff, with its views.
  - The free-running LFO counts samples since the last reset, so every block size
    gives the same phase.
  - Synced and playing, it follows the song position.
- **Modulation:** the `modulation` buffer carries [Cutoff, Hz] for the newest
  sounding voice, which draws the arc on the Cutoff knob.
- **Planet glow:** the fourth float per planet is 1 − e^(−Σ closeness × level) over
  every sounding particle, and 0 in silence.
- **Presets:** 33 (13, then 12 more after review, mostly pads and basses, then 8 more pads), each the
  defaults plus its values; the first is the defaults
  themselves (First Orbit).
  - `tests/renders.rs` plays them all on one score and requires every pair to differ
    on at least one axis: centroid by ×1.15, density by ×1.3, width by 2 dB or motion
    by 0.05.
  - Every preset must also peak at or under −1 dBFS and not be quiet (peak ≥ −8 dBFS
    or RMS ≥ −24 dB). All pass; the table is in `target/budgets/astrocat-presets.txt`.
- **A Preset param** (101, not automatable): the UI applies the chosen preset with one
  `set()` per param, and the DSP ignores it.
- **Worst-case CPU with the filter:** 7.9 % at block 128 and up, 11.2 % at block 1, and
  15.1 % at block 1 with a planet automated every block (ceilings 15 % and 25 %).
- **Drive** crossfades in over its first 10 % and ramps per chunk, so crossing 0
  doesn't switch the curve on. Off, the ADAA state keeps following the input.

### Look

**The page:**
- **Header:** the cat icon as the logo, the name, the preset menu, and a live particle
  count.
- **Middle:** the sky, and the planet panel (P1–P5 tabs: Type, Pull, Reach, Far,
  Near, Curve, Orbit, Angle, Height).
- **Bottom:** Launch, Cloud, Notes and Space tabs on the left; Filter, Amp, F.Env and
  LFO on the right.
- **Theme** (`ui/themes/astrocat.css`): a nebula. Deep indigo, magenta and ionised
  cyan (Caticom owns lavender), with visor-glass caps.

**The sky** is three layers, drawn through the DSP's camera (`astrocat.js` repeats
`Listener` and a test proves the two agree):
- **Space** (2D canvas): nebula clouds, far stars and the galaxy's 1760 white dots
  (two arms and a bulge in the orbital plane), drawn once per resize.
- **Live** (2D canvas, one canvas pixel per CSS px):
  - Particles are additive sprites in their voice's colour (eight colours round
    the nebula), sized by level and depth, stamped from a glow image made once per
    colour.
  - Tails come from a ring of each slot's last 8 places, kept in the UI. A slot whose
    ±level sign flips starts a new tail.
  - Planets are drawn with their orbit, a reach halo and a glow from the DSP.
  - The emitter and its launch shell.
  - Particle heads, planets and the emitter carry a faint wide halo baked into their
    glow image, where bloom used to be.
- **No WebGL** (since the performance check, 2026-12-01). It was WebGL2 with bloom
  and a 2D fallback. Browsers cap the live WebGL contexts per page, Studio already
  uses several, and every open Astrocat took one more. The 2D path became the only
  one, made cheaper (numeric glow keys, 1× backing): see "Performance check" below.
- **No cat in the sky** (removed at review: it didn't look good). The cat lives in the
  icon, which is also the header logo.

**Placing a planet:** drag it and it slides in its orbital plane (the mouse ray is cut
with the plane at its height). Shift-drag lifts it. An orbiting planet keeps the turn it
had when the drag started.

**Shimmer** happens only when a buffer arrives: each particle's brightness wobbles a
little per frame, and nothing runs on a timer.

### Measured

| Check | Budget | Measured |
| --- | --- | --- |
| `make check` (fmt, clippy native and wasm, every test, pack, validate, end-to-end) | green | green (exit 0), the Phase 1 tests included |
| Validator | VALID | VALID (102 params) |
| `make host` terminal | clean | clean: every load VALID, no faults, no rule violations |
| Console in the host | no plugin errors | none (the two messages come from the host page itself) |
| `ui-layout-check.js`: every param at min/mid/max, envelopes free and synced, on every tab of all three tab groups | `{ ok: true }` | `{ ok: true }` on every combination |
| DevTools trace, silence (transport stopped, no notes, 5 s) | 0 animation frames from the plugin | **0** |
| DevTools trace, the host's arpeggio playing (5 s) | ≤ 2 ms main thread per frame (p95) | 218 frames (about 40 a second, one per buffer); median 0.32 ms, p95 0.52 ms, max 0.62 ms |
| DevTools trace, the worst picture: 384 moving particles with tails, glowing planets, 40 buffers a second for 5 s (standalone page) | ≤ 2 ms (p95), WebGL2 | median 0.45 ms, p95 0.85 ms, max 1.18 ms |
| The same, 2D fallback forced (WebGL2 switched off) | ≤ 6 ms (p95) | median 3.41 ms, p95 4.43 ms, max 5.79 ms; draws without errors (tails shorter: 4 dots instead of 14). Superseded: 2D is now the only renderer, see "Performance check" |
| Studio's half size (page scaled 0.5) and the icon at 44 px | readable | tails are dots, not 1 px lines, so they survive; the cat and its star eyes read at 44 px |
| Vary at the start of playback (wasm) | bar 3 played through = bar 3 started there | equal within 1e-4; bar 4 differs |
| The UI's camera vs the DSP (`test.mjs`, the wasm): one orbiting particle, `Astrocat.pan` of the place in the `particles` buffer vs the measured stereo position | < 0.02 | passes |
| Planet drag (standalone page): a 60 px drag to the right | moves Orbit and Angle, selects the planet's tab | 0.6 → 1.0, 30° → 17.4°, P1 selected |

## Performance check (2026-12-01)

A host performance check reported five warnings. What each one was, and what changed:

| Warning | Cause | Change | Measured after |
| --- | --- | --- | --- |
| Param automation peaked at +210.8 dBFS | (1) Wave jumping between sine and square: the soft square's δ² ramps linearly across a control chunk, and from ≈ 4e4 down to ≈ 1e-4 the last samples can land a rounding error below 0. With s + c near 0, `u / √(u² + δ²)` then divides by ~1e-15 (a 1e12 spike the filter rings out). (2) The cloud's level came from what Count/Rate/Life/Mode expect, not from the particles alive: drop Life or switch to Burst while 48 live, and each jumped to nearly full gain. | (1) `bank.rs` clamps the ramped δ² at 0 per sample. (2) `cloud.rs` normalises by max(expected, alive / 2): held still a cloud never has more than twice what it expects, so all 33 presets render bit-identically (8-note chords, hashed). | `tests/stress.rs`, every param random every block under four velocity-127 notes: +227 dBFS, then +12.6 dBFS after (1), +3.8 dBFS after (2); fails above +9. What is left is gain staging: held still, five Level planets at +100 % with Volume +6 dB reach +42.6 dBFS. `bank.rs` unit test fails without the clamp. |
| "Denormal tail": silence after a note 1.10× (worst window 14.1×) | Not denormals (the SVF already flushes). A released voice whose particles had all died kept running its filter, noise and control steps on silence until the amp release ended: in Swarm, from about 1 s to 3.5 s after note-off. | A voice ends at a control-chunk boundary once it is released, its cloud is spent and both filter states are below 1e-6 (−120 dB). | wasm, Swarm, 1.2–3.2 s after note-off: 15.6× before, 0.99× after (`test.mjs`). Native: every voice ends 0.9 s after note-off. |
| 1 WebGL context | The live sky was WebGL2. | 2D canvas only (above). | 384 particles with full tails (about 1,900 sprites), 40 buffers a second, host buffers blocked: frame script median 2.5 ms, p95 3.1–3.3 ms. Same feed on the old WebGL2 renderer: median 0.4 ms, p95 0.6 ms (its GPU time not counted); old 2D fallback: p95 4.4 ms. The worst case only: the host's arpeggio stays near 1 ms. |
| 6850 DOM changes a second inside costly CSS | Under automation every knob redrew, including the ones on hidden tabs (P2–P5, Cloud, Notes, Space, Amp, F.Env, LFO), and every menu rewrote `aria-selected` on all its choices. The kit's hidden-pane check looked the pane up once, before the envelope and LFO blocks put their knobs in the page. | Kit: knobs, menus, envelope and LFO curves skip drawing on a hidden pane and draw when it is shown; the lookup happens when asked; a menu touches only the old and new choice. | All 101 params random every frame at 60 fps: 26,000 mutations a second before, 8,700 after (the ~21 visible knobs). The `ui-layout-check.js` holds on every tab. |
| 4 busy UIs: one missed 30 % of frames | The two above. | | Not re-measured here: needs the host's check. |

