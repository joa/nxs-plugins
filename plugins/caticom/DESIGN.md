# Caticom (キャティコン): design note

An 8-voice NXS instrument for modern, dirty, wide chiptune. Its core is a register-level
Ricoh 2A03 (the Famicom's APU, NTSC). Everything modern is a **labelled departure** that
has an off position; with every departure off, what leaves the plugin is what the chip
and the console's output stage would make for the same register writes.

Every feature below carries one of three labels:

- **chip**: what the 2A03 does, cycle for cycle.
- **driver**: not part of the chip, but what a sound driver running on the console does
  (FamiTracker-style macros, slides, the volume column). It is possible on real
  hardware, at the driver's tick rate.
- **departure**: impossible on the console. It can always be switched off.

Status: **reviewed 2026-11-30, then built.** Section 9 records the decisions, §10 what
changed while building and why. Measurements are in [docs/report.md](docs/report.md).

---

## 1. Sources

Every constant cites the page it came from. All pages were read on 2026-11-30, and the
current revision is meant unless an `oldid` is given.

| Short name | Page |
| --- | --- |
| [APU] | https://www.nesdev.org/wiki/APU (registers, length counter table) |
| [Pulse] | https://www.nesdev.org/wiki/APU_Pulse (duty, timer, sweep; `APU_Sweep` redirects here) |
| [Tri] | https://www.nesdev.org/wiki/APU_Triangle |
| [Noise] | https://www.nesdev.org/wiki/APU_Noise |
| [Env] | https://www.nesdev.org/wiki/APU_Envelope |
| [Frame] | https://www.nesdev.org/wiki/APU_Frame_Counter |
| [Mixer] | https://www.nesdev.org/wiki/APU_Mixer (oldid 24528, 2026-10-27) |
| [Mixer-2014] | https://www.nesdev.org/w/index.php?title=APU_Mixer&oldid=23451 (last revision with the 440 Hz high-pass) |
| [Cycles] | https://www.nesdev.org/wiki/Cycle_reference_chart |
| [Tests] | https://www.nesdev.org/wiki/Emulator_tests (blargg's APU test ROMs) |

These are **not yet verified**, and nothing below depends on them until they are:

- The FamiTracker conventions: the macro string syntax, pitch macro units, the
  volume-column formula and portamento speed. Each will be checked against
  FamiTracker's own documentation before it goes into code, and the doc will cite it.
- The reference APUs' licences and source archives (§7.2).

No commercial game data is used. Register logs and presets are written by us (§6, §7).

---

## 2. Signal chain

```text
 PER VOICE = one virtual console, running at 2× the host rate
 ┌──────────────────────────────────────────────────────────────────────────────┐
 │ note ─► driver (tick clock, macros, arp, slide, ADSR→volume) ─► register     │
 │         writes                                                               │
 │   ─► 2A03 core: Pulse 1, Pulse 2, Triangle, Noise, frame counter    [chip]   │
 │        │  4-bit channel levels, piecewise constant, changing at exact        │
 │        │  CPU cycles                                                         │
 │        ▼                                                                     │
 │   non-linear DAC on the raw levels                                  [chip]   │
 │        │  output changes only at level changes ─► a step at a fractional     │
 │        │  time                                                               │
 │        ▼                                                                     │
 │   band-limited step buffer (blep.rs)        [chip: removes what can't be     │
 │        │                                     sampled]                        │
 │        ▼                                                                     │
 │   amp (Smooth path only) ─► SVF + filter env                    [departure]  │
 │        ▼                                                                     │
 │   pan (Voice Spread) / Pulse Split                              [departure]  │
 └────────┬─────────────────────────────────────────────────────────────────────┘
          ▼ summed, stereo, still at 2×
   console output filters (Off / NES / Famicom)                     [chip/console]
          ▼
   Growl Drive (asymmetric, ADAA, at 2×)                            [departure]
          ▼
   halfband decimator (halfband.rs) ─► host rate
          ▼
   Bitcrush ─► Downsample (S&H)                                     [departure]
          ▼
   Width (M/S, side high-passed: low end mono)                      [departure]
          ▼
   Volume ─► out
```

### Why each stage sits where it does

- **The DAC acts on raw levels, before any band-limiting** (chip). On the chip, the
  mixer is a memoryless non-linear function of the four 4-bit channel levels [Mixer].
  The mixed output is therefore piecewise constant and changes only when a channel's
  level changes. So we:
  1. keep each console's four levels,
  2. evaluate the DAC once per change, from a 31-entry pulse table and a 16×16
     triangle/noise table,
  3. emit `new − old` as **one step** into a band-limited step buffer, at the exact
     fractional time.

  This reproduces the chip's intermodulation between channels exactly (e.g. the
  triangle ducking under loud noise). Applying the DAC to already band-limited
  waveforms would not: a non-linear function of band-limited signals isn't the
  band-limited version of the non-linear function, and the harmonics would differ in
  the differential test. Cost: two table lookups and one step per level change.
- **Band-limiting by summed steps, not PolyBLEP per oscillator.** `poly_blep` assumes
  at most one edge per sample. The noise at period 4 clocks its LFSR 447,443 times a
  second (1,789,773 / 4 [Noise][Cycles]), and the 32-step triangle at the top of the
  keyboard steps every few samples. So blep.rs gains a **step buffer**: a table of
  windowed-sinc band-limited steps, polyphase with linear interpolation between
  phases, into which any number of steps per sample are summed. This is the method of
  blargg's Blip_Buffer, which Nes_Snd_Emu uses (unverified until the source is read,
  §7.2). It runs at 2× the host rate, with a kernel cutoff at ~20 kHz, so the halfband
  then has little left to remove.
  - The cost scales with level changes, not with the CPU clock. The worst case is
    long noise at period 0: about 224k output changes per second per console, at 16
    taps each. That's 3.6 M multiply-adds per second per console, vectorised with
    `simd::F4`. §7 sets the CPU budget for it.
- **The chip runs event-driven, never 1.79 MHz per sample.** Each unit knows the CPU
  cycle of its next timer expiry. Per output sample, we advance to the earliest
  expiry, apply it and repeat. Timers, sequencers and the LFSR are bit- and
  cycle-exact. Only the moments we *sample* them are on the host's grid, and the step
  buffer takes care of those.
- **SVF per voice, before the sum** (departure). It needs a per-voice filter envelope
  and key tracking. It is linear, so its place relative to the console filters only
  matters through modulation.
- **Console filters on the sum** (console). They are linear and time-invariant, so
  filtering the sum equals summing filtered voices, at an eighth of the cost. With
  all departures off, the chain ends here: chip → DAC → console output.
- **Drive after the console** (departure). Dirt is your pedalboard, not the console.
  On the sum, a chord intermodulates in the drive (that's the dirt). Per voice it
  would cost 8× and sound politer. It runs at 2× because the voices already do; it
  uses ADAA as Crema does in Sedere di Gatto, so it needs no extra interpolator.
- **Crush and downsample after decimation** (departure). Their aliasing is the effect,
  so they sit outside the band-limited path, at the host rate.
- **Width last**: it acts on the finished stereo image, and its side high-pass keeps
  the low end (the triangle's home) in mono.

---

## 3. What "8 voices" means

The 2A03 has one voice per channel: two pulses, a triangle, a noise. The DAC formula
takes exactly two pulse levels and one triangle and one noise level [Mixer].

**Caticom's voice is a whole console.** A note runs its own virtual 2A03, with Pulse 1,
Pulse 2, Triangle and Noise layered as the patch says (e.g. the triangle an octave
below as the bass, a little noise for the attack), and its own DAC.

| Mode | What sounds | Label |
| --- | --- | --- |
| **Mono** (with Legato or Slide) | one console, one note at a time; chords only through the arp | **chip + driver**. One console, its own DAC, played by a driver. Every sample could come from real hardware. |
| **Poly 8** | up to 8 consoles, each one note, summed linearly | **departure**. Each console is exact on its own, but no console can play eight pulse pairs, and the linear sum skips the DAC's compression across notes. |

Voice stealing in Poly takes the oldest released voice, then the oldest held one.

Considered and not proposed: **Chip 3**, which would spread up to three notes over the
real channels (P1, P2, Tri) through one DAC. It is exact poly, but the three voices
differ in timbre, and the triangle has no volume. As a patch mode it would surprise
more than it would teach. It could come later.

**Mono, Legato and Slide.** In Mono, a new note re-triggers the macros and the ADSR;
in Legato it only changes pitch. Slide is FamiTracker-style portamento (driver): every
tick, the period register moves toward the target by Slide Speed, in period units. So
slides are linear in period, not in pitch, which is how they sound on the console. The
contract rejects pitch bend and CC [contract §3], so slide, arp and pitch macros are
driven only from inside the plugin.

**Pan versus a mono DAC.** A console is mono. Voice Spread pans whole consoles, after
their DAC (departure).

**Pulse Split** is a departure that keeps an exact zero: each console renders two DAC
outputs,

```text
  L = DAC(p1 + (1−s)·p2, tri, noise)      R = DAC(p2 + (1−s)·p1, tri, noise)
```

At s = 0 both equal the exact mono DAC. At s = 1, Pulse 1 is left, Pulse 2 is right,
and the triangle and noise are centred. When s > 0, the console needs a second step
buffer, which the CPU budget counts.

**Pitfall:** duty 25 % on one side and 75 % (the 25 % sequence inverted [Pulse]) on
the other cancels in mono. The width test covers that pair (§7).

---

## 4. Features, each labelled

### 4.1 Chip-exact core: a new `nxs_dsp::apu` module

The core is **register-level**: `write(addr, value)` for $4000–$4017 and
`run(cycles)`. The plugin's driver writes registers the way a sound driver would. The
differential test (§7) plays register logs into the same core. Every unit the logs can
reach is implemented.

| Unit | Status | Facts (source) |
| --- | --- | --- |
| CPU clock | chip | NTSC 1,789,773 Hz (21.477272 MHz ÷ 12) [Cycles] |
| Pulse duty | chip | 8-step sequences: 12.5 % `01000000`, 25 % `01100000`, 50 % `01111000`, 75 % `10011111` (25 % negated) [Pulse] |
| Pulse timer | chip | 11-bit t; f = f_CPU / (16·(t+1)); silent when t < 8 [Pulse] |
| Pulse phase reset | chip | writing $4003/$4007 restarts the sequencer [Pulse]. The driver writes the high byte only when it changes, as trackers do (§4.2). |
| Sweep | chip | period P (divider, half-frame clocked), shift S, negate. Change = t >> S. Pulse 1 negates by ones' complement (−c−1), Pulse 2 by two's (−c). Muted when the target > $7FF, even with the sweep disabled [Pulse] |
| Envelope (hardware) | chip, implemented; the driver uses constant volume | start flag, divider V+1 quarter frames, decay 15→0, loop flag, constant-volume flag [Env] |
| Length counter | chip, implemented; the driver halts it | 32-entry table at $00–$1F: 10, 254, 20, 2, … 32, 30 [APU] |
| Triangle | chip | 32 steps 15…0, 0…15; f = f_CPU / (32·(t+1)); keeps its last value when halted [Tri] |
| Linear counter | chip, implemented; the driver uses it to gate the triangle | 7-bit reload, quarter-frame clocked, control flag [Tri] |
| Noise LFSR | chip | 15 bits, shift right, feedback = bit0 XOR bit1 (long) or bit6 (short) into bit 14; seed 1 at power-up; muted while bit0 is set. Periods: 32767 (long), 93 or 31 (short) [Noise] |
| Noise periods (NTSC, CPU cycles) | chip | 4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068 [Noise] (the early RP2A03 used 2046 for the 15th entry; we use 2034) |
| Frame counter | chip | Freerun (4-step) at APU cycles 3728.5/7456.5/11185.5/14914.5, wrapping at 14915, i.e. CPU cycles 7457/14913/22371/29829, period 29830 (1 APU cycle = 2 CPU cycles); the 5-step mode is implemented for logs [Frame]. It runs freely from console power-up and is never synced to notes, as on hardware. So sweep timing depends on when the note lands, as it does on the console. |
| Frame IRQ, $4015 reads | omitted | There is no CPU to interrupt. Status writes ($4015 enables) are implemented. |
| DMC | omitted (level fixed at 0) | 7-bit, weight 1/22638 in tnd [Mixer]. Not in the brief, and with no samples it would be silence. Writes to $4010–$4013 are ignored. |
| Non-linear mixer | chip (default) / departure (Linear) | pulse_out = 95.88 / (8128 / (p1+p2) + 100); tnd_out = 159.79 / (1 / (t/8227 + n/12241 + d/22638) + 100); an all-zero group is 0. Linear: 0.00752·(p1+p2), 0.00851·t + 0.00494·n [Mixer] |
| Output filters | console, switchable | Off / Famicom: first-order HP 37 Hz (default) / NES: first-order HP 90 Hz + first-order LP 14 kHz [Mixer]. The 440 Hz HP of older revisions [Mixer-2014] was withdrawn as wrong (§9). The Famicom's RF stage is uncharacterised [Mixer] and isn't modelled. |

Pitch range, as the chip allows it:

- The pulse covers 1,789,773 / (16·2048) = 54.6 Hz to t = 8 (12.4 kHz). Notes below
  are clamped to t = $7FF. Key 127 is silent on the pulses (t < 8 [Pulse]).
- The triangle reaches an octave lower (27.3 Hz).
- These are chip behaviours, documented in the UI notes, not corrected.

**Period quantisation:** t = round(f_CPU / (16·f) − 1). At C7 this gives t = 52 and
2110.6 Hz, +14.5 cents sharp: chip-exact. **Fine Pitch** (departure) uses fractional
periods: the timer expiry lands at a fractional CPU cycle, which the step buffer
already handles.

### 4.2 The driver (per console): macros, arp, slide, volume

FamiTracker-style per-instrument sequences (driver):

- **Volume** 0–15, **Arpeggio** in relative semitones, **Pitch** in relative period
  units accumulated per tick (FamiTracker's convention, to verify), **Duty** 0–3.
- Each sequence has an optional loop point and release point. On note-off, a sequence
  with a release point jumps past it.
- Each has a **target mask** (P1, P2, Tri, Noise). A FamiTracker instrument drives one
  channel, while a Caticom voice layers four. The mask is how a kick's volume macro
  drives triangle and noise together while its arp drops only the triangle.
- On the noise channel, Arp steps the period index (as trackers do), and the Duty
  sequence selects long/short mode.

**Tick clock.** Each console has its own sample-exact tick clock, because notes land
at block start and ticks must not. It runs in CPU cycles:

| Tick | Rate | Label |
| --- | --- | --- |
| **60** | NTSC frame, 29,780.5 CPU cycles = 60.0988 Hz [Cycles] | driver (NMI-driven) |
| **50** | PAL frame rate, 50.0070 Hz [Cycles], on the NTSC clock | departure: a real PAL machine also has a different clock and noise table [Noise]; we keep the NTSC chip |
| **Sync** | samples-per-quarter / Ticks-per-Beat (4, 6, 8, 12, 16, 24, 32, 48) | departure |

A note-on starts its console's tick at 0 at once. A real driver would wait up to one
frame for the next NMI; we don't, because a DAW note should sound on time.

**Arp.** Arp plays the Arpeggio sequence (Macro), or cycles the held keys (Chord), at
Arp Speed **ticks** per step. Chord in Mono is the classic one-channel chord (driver).
In Poly, Chord gives every voice the held set, offset so they don't move in unison.

**Volume and velocity.**

- Velocity sets a 4-bit volume column. FamiTracker's rule (to verify): the effective
  volume is ⌈instrument × column / 15⌉, never 0 when both are non-zero. The Velocity
  knob sets how far velocity moves the column.
- The amp ADSR has two paths. With **Amp Path = Register** (driver, the default), the
  shared ADSR is read once per tick, multiplied into the 4-bit volume and quantised.
  You hear the 60 Hz staircase the console makes, and the DAC keeps seeing true 4-bit
  levels.
- The triangle has no volume [Tri]. In the Register path it is gated by the linear
  counter when its volume reaches 0, as trackers do.
- With **Amp Path = Smooth** (departure), the volume register stays at the macro value
  and the ADSR multiplies the console's output, continuously.
- A voice ends when its ADSR has finished releasing.

**Phase continuity.** The driver writes $4002/$4006 every tick but $4003/$4007 only
when the high three period bits change. Writing the high byte restarts the sequencer
(chip), which clicks. So arps and slides stay phase-continuous except where they cross
a high-byte boundary. That click is the chip's, and the click test reports it
separately (§7).

**Sweep.** It writes $4001/$4005 at note-on with the Sweep params. The
ones'/two's-complement difference between P1 and P2 is kept (chip).

### 4.3 Departures

| Feature | What the chip does instead |
| --- | --- |
| **Poly 8** (§3) | one console, one note per channel |
| **Fine Pitch** | 11-bit periods only |
| **Continuous PW**, 3–97 %, LFO-modulated. 0 % and 100 % are DC and silent, hence the clamp. | four duties |
| **Tick 50 / Sync** | NMI at the frame rate |
| **Linear mixer** | non-linear DAC |
| **Amp Path Smooth** | 4-bit volume per tick |
| **LFO 1 → pitch** | none. Driver-style vibrato (FamiTracker 4xy) changes the period register per tick. That is what we do with Fine Pitch off, so it is quantised to the period grid. With Fine Pitch on, it is continuous, in cents. |
| **Growl Drive**: asymmetric waveshaper (Drive, Bias), ADAA, at 2×, then a DC blocker (the asymmetry makes DC) | none |
| **Bitcrush** 2–16 bits, **Downsample** 1–32× sample-and-hold | none: the chip has no sampler. The aliasing here is deliberate. |
| **Voice Spread**, **Pulse Split**, **Width** (M/S side gain 0–200 %, side high-passed at Mono Below, 120 Hz default, 2nd order) | mono |
| **Resonant SVF** (LP/BP/HP, svf.rs) with a second shared envelope block (Filter), key track | none (only the fixed console filters) |
| **DC blocker** at 5 Hz when Console Filter = Off. The chip's output is unipolar; without any high-pass, the host would get a DC offset. | n/a |

The shared ADSR (Amp, Filter) and the shared LFO blocks follow AGENTS.md exactly:
`EnvelopeParams`/`LfoParams`, an `EnvelopeView`/`LfoView` per block, and a
`modulation` buffer for Cutoff and Pulse Width.

---

## 5. Macros as custom state

Constraints from the contract [§5], and how the design meets them:

- **State is one JSON object of at most 64 KiB.** It holds one key per sequence, in
  FamiTracker's macro text (to verify), e.g. `"vol": "15 13 11 | 9 7 / 4 2 0"`, where
  `|` marks the loop point and `/` the release point.
  - The text can be pasted between Caticom and a tracker, and a human can read a
    preset's macros.
  - At most 64 steps per sequence, so at most ~400 bytes each; the whole state stays
    under 4 KiB.
  - Mask, Arp Mode and the like are params, not state, so they automate and undo like
    any knob.
- **Reading only in `state_changed`, without allocating.**
  - `new` allocates one 512-byte scratch buffer and, per console, four fixed
    `[i8; 64]` sequences with their loop and release indices.
  - `state_changed` reads each key with `State::string` into the scratch buffer and
    parses it with a no-alloc tokenizer (a unit test runs it under the growth
    harness).
  - Malformed text keeps the previous sequence.
  - The new macros take effect at the next tick of each console.
- **State arrives about once a second, and the UI never runs offline.** Empty state is
  normal, so the DSP carries the six factory macro sets.
  - **Rule: empty state ⇒ the macros of the factory preset selected by the Preset
    param.** A factory sound therefore renders correctly offline and in a project
    where the UI was never opened.
  - Editing a macro writes state, and state then overrides.
- **Applying a factory preset** means one `set()` per param (as in Sedere di Gatto)
  plus one state write of `{}`, which falls back to that preset's built-in macros.
  - That is two undo entries; the contract doesn't let us merge them.
  - The UI shows the edited macros within the ~1 s latency the host allows.
  - To check while building: whether the packer passes extra preset fields through
    `NXS.plugin.presets`. With the rule above it doesn't need to.

**Factory presets.** All are written by us, in macro text; none is taken from a game.
As built there are twenty-five: ten classic chip instruments, then fifteen modern
versions that use the triangle and the departures (§10). Each is listed with its macros in
[docs/presets.md](docs/presets.md).

---

## 6. Params and buffers (proposed layout)

| Ids | Group | Params |
| --- | --- | --- |
| 0–9 | Global | Volume, Preset, Voices (Poly 8 / Mono), Glide (Off / Legato / Slide), Slide Speed, Tick (60 / 50 / Sync), Ticks per Beat, Arp Mode (Off / Macro / Chord), Arp Speed, Velocity |
| 10–29 | Chip | P1 Level, P1 Duty, P2 Level, P2 Duty, P2 Detune (period units), P2 Octave, Triangle (on/off), Tri Octave, Noise Level, Noise Mode, Noise Period, Noise Pitch (Fixed / Key), Sweep (Off / P1 / P2 / Both), Sweep Period, Sweep Shift, Sweep Dir, Mixer (Non-linear / Linear), Console Filter, Amp Path (Register / Smooth), Fine Pitch |
| 30–39 | Dirt & Width | PW Mode (Chip / Continuous), Pulse Width, Drive, Drive Bias, Crush Bits, Downsample, Voice Spread, Pulse Split, Width, Mono Below |
| 40–47 | Filter & mod | Filter (Off / LP / BP / HP), Cutoff, Resonance, Env Range, Key Track, LFO 1 Pitch, LFO 1 PW, LFO 2 Cutoff |
| 48–56 | Envelope "Amp" | shared block with Loop |
| 57–65 | Envelope "Filter" | shared block with Loop, prefix "Filter " |
| 66–75 | LFO 1 (pitch, PW) | shared block |
| 76–85 | LFO 2 (cutoff) | shared block |

`NUM_PARAMS` = 86. Macro target masks are four stepped params (0–15, a bit per
channel), 86–89, so `NUM_PARAMS` = 90.

Buffers (limit: 16 buffers, 2048 floats):

| Buffer | Floats |
| --- | --- |
| `env-48`, `env-57` | about 16 each; exact sizes from `EnvelopeView` |
| `lfo-66`, `lfo-76` | about 16 each |
| `modulation` | 4 |
| `scope` | 512 |
| `peaks` | 2 |
| `macro-pos` (current step per sequence, newest voice) | 4 |
| `chip` (newest voice's four levels and periods, to light the Chip panel) | 8 |

That is 9 buffers and about 600 floats. All of them read exact zeros (or −1 slots) in
silence, so the UI stays still.

---

## 7. Proof plan

Every analyser is validated on signals with known answers before it measures Caticom.
Each threshold is set before the code that has to meet it.

### 7.1 LFSR, bit-exact

The wiki states the rule, the seed and the period lengths [Noise], not a listing. So
the test checks:

1. A hand-worked listing of the first 20 states from seed 1, written in the test as
   literals and derived by hand from the rule: 0x0001 → 0x4000 → 0x2000 → … → 0x0002
   → 0x4001 → …
2. Long mode: from seed 1, the period is exactly 32767, and every non-zero state is
   visited once.
3. Short mode: every state lies on a cycle of length 93 or 31 (the two lengths
   [Noise] gives), and seed 1's cycle length is asserted.
4. The output bit is muted while bit 0 is set.
5. Independently, the differential test (7.2) compares the noise *output* against a
   second implementation.

Threshold: **exact**.

### 7.2 Differential test against a reference APU

A native tool in `tools/apu-reference/` sits outside the workspace and is never linked
into the plugin.

- It renders our register logs through a reference APU and writes **numbers only**
  (harmonic levels, fundamental, per case) to `plugins/caticom/tests/reference.json`,
  which is committed.
- `make check` compares Caticom's chip-exact render against that file, so it runs
  without the tool.
- `make apu-reference` regenerates it, after fetching the reference source at a pinned
  version and hash into `target/`. Nothing is vendored.
- It builds with the `clang++` already on this machine.
- Candidates (licences to verify): blargg's **Nes_Snd_Emu** (LGPL, I believe) or
  **Mesen2**'s APU (GPL-3). Either is fine fetched-not-vendored next to Apache-2.0
  code. Neither is fine copied into the repo.
- Register logs are written by us, generated by a test script: every duty, a pitch
  sweep across the range, both sweep negates up to the $7FF mute, all 16 noise periods
  in both modes, the triangle with its linear counter, the hardware envelope with
  loop, and the length counter.
- Both sides: console filters off, the reference's EQ flat, DMC silent.

Tolerances:

- **Harmonic levels within ±0.3 dB**, for partials above −60 dBc and below 10 kHz.
  Why 0.3 dB: the smallest 4-bit volume step is 15 → 14, 20·log₁₀(15/14) = 0.60 dB.
  Agreeing within half of that proves the two cores set the same register levels and
  the same DAC curve. A wrong volume, duty or mixer weight moves partials by more.
- **Fundamental within 0.1 cent.** Equal periods give equal frequencies; one period
  step near A4 (t ≈ 253) is ~6.8 cents.

### 7.3 Clean path: aliasing

- Chip-exact path at C7, 48 kHz: P1 at 12.5 % and 50 %, and the triangle (alone).
  Aliasing **< −80 dBFS** in 20 Hz–18 kHz, measured by `aliasing.rs` at the
  *quantised* f0 (2110.6 Hz for the pulse).
- Short-mode noise has a tone but no simple harmonic grid. It is printed as a
  measurement via `offgrid.rs`, with no threshold.

### 7.4 Width

At Voice Spread = Pulse Split = 1 and Width 200 %:

- mono-sum loss broadband **< 3 dB**,
- every third-octave band holding a partial **< 6 dB** (as in Sedere di Gatto),
- side energy below Mono Below **< −40 dB** relative to mid (low end mono).

The 25 %/75 % duty pair across Pulse Split is in the test set.

### 7.5 Clicks

At macro and arp steps:

- transient excess **< 3 dB** over the neighbouring frames, with the −90 dBFS floor of
  `clicks.rs`. Steps that stay within one high byte must pass.
- Steps that cross a high byte (the chip's own $4003 phase reset) are printed
  separately, not hidden.
- The known blind spot of `clicks.rs` on open pulse waves means the test runs through
  a closed SVF (as in Sedere di Gatto) and on the triangle.

### 7.6 CPU

wasm in Node, in the test host loop. Worst case: 8 voices, all four channels, long
noise at period 0, Pulse Split on, Drive on.

- Block 4096: **< 10 %** of real time.
- Block 1: **< 15 %**.

### 7.7 Finite output

Never NaN or infinity, peak ≤ 4.0:

- random params at the extremes, every key, modes switched mid-note, malformed and
  empty macro state,
- block sizes 1–4096, at 44.1, 48 and 96 kHz.

### 7.8 Headroom and stillness

- Each preset with 8 voices: < 0 dBFS.
- Buffers bit-identical in silence.
- `ui-layout-check.js` passes at every param's extremes and in every mode.

---

## 8. UI (outline)

- **Chassis**: warm grey, with lavender and purple accents (`ui/themes/caticom.css`).
  Knob caps read as gamepad buttons through `--nxs-cap-*` and `.nxs-theme-caticom`
  only. No console names, logos or trade dress.
- **Size**: 800×600, the maximum. Everything has to fit there, so Caticom uses
  **small** knobs for its own controls and **mini** for the shared blocks and the
  depths beside them. That is a decision, like Nyan Vocalist's minis, and AGENTS.md
  gets a line saying so.
- **Panels** (`.nxs-panel` faceplates; the brief calls them "racks"): Chip, Macros,
  Shape (tabbed), Dirt & Width, and the output display.

```text
 0                                    420                                  800
 ┌──────────────────────────────────────────────────────────────────────────┐  0
 │ [cat] Caticom   Voices[Poly|Mono] Glide[Off|Leg|Slide] ◦Slide  ◦Vol      │ 56 header
 ├──────────────────────────────────────┬───────────────────────────────────┤
 │ CHIP                                 │ MACROS  [Vol|Arp|Pitch|Duty]      │
 │  P1 •     P2 •     TRI •    NOISE •  │         P1 P2 TR NS  (targets)    │
 │  ◯Lvl     ◯Lvl     [On]     ◯Lvl     │ ┌───────────────────────────────┐ │
 │  12 25    12 25    Oct      Long     │ │ ▌▌▌▌▌▌▌▌▌▌|▌▌▌▌/▌▌▌           │ │
 │  50 75    50 75    0 −1 −2  Short    │ │ ▌▌▌▌▌▌▌▌▌▌|▌▌▌▌/▌▌▌   lane     │ │
 │           ◦Det ◦Oct         ◦Per Key │ └───────────────────────────────┘ │
 │  Sweep [Off|P1|P2|Both] ◦Per ◦Shift ↑↓│ 15 13 11 | 9 7 / 4 2 0  (text)   │
 │  Mixer[NL|Lin] Filter[▾Famicom]      │ Arp[Off|Seq|Chord] ◦Spd           │
 │  Amp[Reg|Smooth] Fine  Tick[▾60]     │ Tick-synced: ◦Ticks/beat          │
 ├──────────────────────────────────────┴──────┬────────────────────────────┤ 300
 │ SHAPE  [Amp | Filter | LFO 1 | LFO 2]       │ DIRT & WIDTH               │
 │  one grid cell, four stacked tabs:          │ [Chip|Cont] ◦PW ◦Drive     │
 │  Amp:    envelope (row) + ◦Velocity         │ ◦Bias ◦Bits ◦Rate          │
 │  Filter: envelope + [LP|BP|HP|Off] ◦Cut     │ ◦Spread ◦Split ◦Width ◦Mono│
 │          ◦Res ◦Range ◦Key                   ├────────────────────────────┤
 │  LFO 1:  LFO block + ◦Pitch ◦PW             │ ┌─ display ──────────────┐ │
 │  LFO 2:  LFO block + ◦Cutoff                │ │ scope          ▮L ▮R   │ │
 │                                             │ └────────────────────────┘ │
 └─────────────────────────────────────────────┴────────────────────────────┘ 600
   ◯ small knob   ◦ mini knob   [a|b] choice   ▾ menu   • live level LED
```

- **Chip** is laid out as four channel strips, like a tracker's channel columns. Each
  strip's LED glows with that channel's current 4-bit level (from the `chip` buffer),
  so you can see which part of the console is making the sound. Duty and Octave are
  segmented choices, not knobs. The console-wide settings (Mixer, Console Filter, Amp
  Path, Fine Pitch, Tick) are pills and compact menus in the panel's foot.
- **Macros**: one sequence lane with four tabs (Vol, Arp, Pitch, Duty), stacked in one
  grid cell so nothing jumps.
  - Draw by dragging bars; drag the loop (`|`) and release (`/`) markers.
  - A text field below takes macro text.
  - A playhead shows the newest voice's step (the `macro-pos` buffer). It redraws only
    when that buffer changes.
  - A drag is `begin`/`set`/`end`, writing state once at `end`.
  - It is a new **kit** control, `data-nxs-sequence`, so the language stays one.
- **Shape** puts the envelopes and LFOs in tabs, each block with the knobs it moves:
  the filter knobs on the Filter tab, the depths on the LFO tabs.
  - The tabs use the kit's existing `.nxs-tabs` look (as in the LFO block), promoted
    to a generic kit container, `data-nxs-tabs`. Panes stack in one grid cell and swap
    with `visibility`.
  - A tab shows a small lit dot while its block is moving a sound, from the existing
    `env-*`/`lfo-*` buffers. That way a hidden envelope isn't a surprise.
  - The Cutoff and Pulse Width knobs draw their modulation arcs as usual.
- **Dirt & Width**: nine small knobs and the PW mode pill. Below them, the scope and
  L/R peaks in a `.nxs-display`.
- `scripts/ui-layout-check.js` must pass with every tab open, every mode and every
  param at its extremes. The pixel budget above is the plan; the check is the proof.
- **Icon**: Caticom's cat in the theme's colours, filling the square, holding (or
  shaped like) a generic D-pad, inlined as the header logo.

---

## 9. Decisions (2026-11-30)

1. **Console filter**: Off / **Famicom (HP 37 Hz, default)** / NES (HP 90 Hz + LP
   14 kHz) [Mixer]. No 440 Hz high-pass. The maintainer removed it on 2026-10-27 as
   wrong ("Enough people have implemented it and observed it sounds wrong that we
   should stop claiming it", https://www.nesdev.org/w/index.php?title=APU_Mixer&action=history);
   the claim had been listed since 2014 ([Mixer-2014]).
2. **Voice model** as in §3: a voice is a console. Mono is the chip-exact mode; Poly 8
   is a labelled departure. There is no Chip 3 mode.
3. **Reference APU**: nothing of it enters the repo, neither vendored nor as a
   submodule. It is fetched at a pinned version and hash into `target/` only when the
   reference numbers are regenerated, and only those numbers are committed (§7.2).
4. **UI**: 800×600, the maximum. Smaller knobs, the envelopes and LFOs in tabs (§8).

The brief's "Chip-exact core" block appears twice in the pasted text (the second copy
starts mid-sentence). It is read as one.

---

## 10. As built: what changed after review, and why

Each change below was made while building. The sections above keep the reviewed text,
so this list is where the plan and the plugin differ.

**Engine**
- **Three step buffers per console, not two.** One holds what both sides share (triangle
  and noise, and the pulses without Split), the others each side's pulses under Split. A
  fast noise channel is then stepped once, whatever Split does. That was needed for the
  CPU budget. Split turning on or off moves the pulse part between the buffers as equal
  and opposite steps, so the output can't jump.
- **The APU clocks an audible noise channel in a burst** while nothing else is due, and the
  DAC uses compile-time tables. Same results, a third of the cost.
- **Per-voice work moved to a `prepare` call once per control chunk.** That also fixed a
  bug: the filter envelope ran once per `process` call, so too fast with small blocks.
- **Consoles start settled at their power-up DC** (the triangle holds level 15 from power-up).
  Without that, a console's first note began with a step from 0, a thump no long-running
  console makes.
- **An always-on 5 Hz DC blocker per voice** (§4.3 put it only where the console filter is
  off). The chip's output is unipolar and a halted triangle holds a level, so a voice needs
  it to settle at exactly zero before it stops. Inaudible, but "every departure off" is the
  chip plus a 5 Hz high-pass.
- **Pulse Split keeps 20 % crossfeed at full.** At 100 % it was a hard pan, and the mono sum
  failed its budget (§7.4).
- **Chord arp forces one console**, in Poly too: the one-channel arpeggio of the chip. The
  "each voice gets the held set" of §3 was dropped.
- **Arp Speed paces the arpeggio macro too**, not only the chord arp.
- **The chip view (`chip` buffer) shows each channel's volume**, not its instantaneous level,
  which flickered with the waveform.

**Conventions.** FamiTracker's help (the Dn-FamiTracker fork's; famitracker.com could not
be read) confirms `|` and `/` as the loop and release markers, the volume range 0–15, the
duty values (0–3; noise 0 long, 1 short) and slides in "pitch units per tick". It doesn't
define the following, so they are Caticom's own and labelled as such in the code:
- the pitch macro's sign (positive is higher);
- the volume rule ⌈a·b/15⌉ (two non-zero volumes never make silence);
- how loop and release points interact;
- that a 60 Hz tick is the NTSC frame, 60.0988 Hz.

**Proofs**
- **The differential test uses the Linear mixer.** The reference (blargg's Nes_Apu, from
  Game_Music_Emu 0.6.4, LGPL 2.1; Mesen2 was not needed) mixes linearly. Three of its
  conventions are corrected exactly, each traced to its source: its sample clock, its
  output scale, and its band-limiting of the triangle and noise (see docs/report.md).
- **Width (§7.4), revised after measuring.** The budget holds at Width 100 % with Spread
  and Split full. Width above 100 % is side gain, which loses mono by construction; its
  loss is printed, not held. The 25 %/75 % pair is excluded: the chip is silent in mono
  there.
- **Low end (§7.4), revised before measuring.** At least 20 dB of side below 60 Hz at full
  width. The −40 dB claimed in §7.4 was more than a 4th-order high-pass gives just under
  its corner.
- **Headroom (§7.8) held as written** once consoles started settled at power-up (before
  that, the triangle's power-up DC stepped in with every first note, and eight notes at
  once went over 0 dBFS).
- **CPU (§7.6): the worst case at block size 1 missed** (17–18 % against 15 %). The test
  keeps a 20 % guard and says so. Block 4096 passes, with little margin.

**UI**
- **The kit gained four things:** `data-nxs-tabs` (with its live dots),
  `data-nxs-sequence`, a `data-nxs-label` for toggles, and `data-nxs-scale="auto"` for
  the scope. A chip voice swings only about ±0.08, too small for a full-scale scope.
  Step buttons now draw centred SVG icons.
- **The Shape tabs' dots light while a voice runs the block**, not only when it changes the
  sound.

**Presets.** Twenty-five instead of six, at the user's request. First ten classic chip
instruments (Cat Lead, Tri Bass, Tri Lead, Chord Arp, Pulse Pluck, Sweep Zap, Kick, Tom,
Snare, Hat), then fifteen modern versions that use the triangle and the departures. See
docs/presets.md.

**Also while building**
- **Cutoff, Resonance and Voice Spread glide** over about 15 ms instead of stepping once
  per block.
- **A released key releases every console playing it.** Switching Voices to Mono, or the
  arp to Chord, while keys were held used to leave Poly voices gated.
- **The differential test grew to 16 logs** (both ends of the period range, the triangle at
  two periods, short noise at three). The hardware envelope, the length counter and long
  noise stay outside it; a steady harmonic comparison can't see them.

