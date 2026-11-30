# Sedere di Gatto: design report

A 6-voice polysynth for Italo-disco stabs and prog pads. Voice: a unison stack of 1 to
16 PolyBLEP saws, pulses (with PWM) or both, or a JP-8000-style supersaw (5 saws by
default), plus a sub-octave square; a 24 dB/octave ladder low-pass; two shared ADSRs,
one for the amp and one for the filter (with Sync and a ±7-octave Range), as on the
Synthex; a triangle LFO; Crema (tanh with
antiderivative anti-aliasing); a Juno-60-style BBD chorus. Everything up to Crema runs
at twice the host rate and is decimated by a 100 dB halfband.

## Budgets

The thresholds were written into `tests/budgets.rs` and `test.mjs` before the engine.
Each test prints its measured value next to its threshold and keeps the lines in
`target/budgets/` (`make check` prints them).

| Budget | Threshold | Measured | Where |
| --- | --- | --- | --- |
| Aliasing, C6 supersaw at 48 kHz, 20 Hz–10 kHz | < −80 dBFS | **−96.5 dBFS** worst (Unison 5 at detune 0 / 0.45 / 1 and spread 0 / 1; Unison 16 at every detune; Unison 1, 2 and 7; both channels) | `budget_aliasing_c6_supersaw_below_minus_80_dbfs`. Conditions: velocity 127, Volume 0 dB, filter open (20 kHz, no resonance, no envelope), LFO, Crema and chorus off: everything after the oscillators linear, so this is the oscillators and decimator alone |
| Mono-sum loss at full spread | broadband < 3 dB | **2.11 dB** worst (chorus I); Off 1.61, II 2.08, I+II 1.65; Unison 2, 3, 4, 7, 9, 16 (chorus off) 1.68 | `budget_stereo_chorus_*`, `budget_stereo_across_unison` |
| No null at any detune | < 6 dB in every third-octave band holding a partial, and in every 50 ms window | bands **4.77 dB**, windows **5.34 dB** worst | same, 8 detunes × 2 mixes × C2/C3/C4, 50 note-ons each (10 with chorus, and across Unison) |
| Clicks on note-on, steal, release | transient excess < 3 dB over the neighbours (or a −90 dBFS high-band floor) | **−5.91 dB** worst (nothing rises above its neighbours) | `budget_no_clicks_on_note_on_steal_or_release`, filter closed at 300 Hz, 1 ms attack, 1 ms and 50 ms release |
| CPU, 6 voices × 5 saws + chorus + Crema, wasm in Node V8 | block 4096 < 8 %, block 1 < 12 % | **3.5 %** and **5.1 %** of real time (see "The CPU loop measured itself" below: earlier block-1 figures, 9.2–11.1 %, included about 6 points of the test loop's own cost) | `test.mjs` |
| CPU, worst case: 6 voices × 16 saw+pulse (Unison 16) | block 4096 < 16 %, block 1 < 20 % (set before the unison engine was written) | **7.4 %** and **9.2 %** (the earlier 13.8–14.8 % included the same loop cost) | `test.mjs` |
| Supersaw vs Szabo (2010), at C5, Unison 7 (all seven of his saws) | partials within 0.1 cent; side/centre levels within 0.5 dB | **0.0077 cent**, **0.04 dB** | `budget_supersaw_matches_szabo`, detune 0.25–1, mix 0.2–1, spread 0 |

Also measured (no threshold in the brief; the thresholds here are ours):

| Check | Threshold | Measured | Where |
| --- | --- | --- | --- |
| Crema's own aliasing, one C6 saw (a single series, so every off-grid product is aliasing) | none set; printed | **−94.4 dBFS** at Crema 0.3 (the default), **−90.5 dBFS** at 1.0 (−97.4 with Crema off) | `measurement_crema_aliasing_on_a_c6_saw` |
| Never non-finite: random params (resonance and Crema to the top), every key, modes and chorus switched mid-note, block sizes 1–4096 | finite, ≤ 4.0 | finite at 44.1, 48 and 96 kHz (voices at 192 kHz), Unison random too; peak 0.54 | `output_is_finite_and_bounded_for_any_rate_block_and_settings` |
| Headroom: each preset, 6 voices plus two steals, Volume 0 dB | < 0 dBFS | Cosmic Chords −3.2, Milano −4.5, Sogno −7.7, Espresso −8.2, Rimini −10.6 dBFS | `test.mjs` |
| UI still in silence | 0 DOM changes | DSP buffers bit-identical after release (`test.mjs`); in the browser, **0** DOM mutations over 30 identical silent buffers, 0 running animations | preview page, MutationObserver |
| Layout | no overflow or truncation | `{ ok: true }` at every param's minimum, middle and maximum, envelope free and synced, with the widest readouts ("6 / 6", "−1.00") | `scripts/ui-layout-check.js`, extended to choice segments and page-filled readouts |

The aliasing budget doesn't cover the supersaw *through* Crema: there, the saws' intermodulation lands off the saws' harmonic grids too and can't be told apart from aliasing. The Crema row above measures Crema's aliasing on its own.

### New analysers, and how they were validated

- `nxs_analysis::offgrid`: aliasing in dBFS for any known set of partials (the existing
  analyser assumes one harmonic series, which a detuned supersaw isn't). A full-scale
  sine reads 0.0 dBFS on, between and off bins. Tones planted at −80 and −60 dBFS
  between five band-limited saws read within 0.5 dB. Naive saws read far above −50 dBFS.
  Its floor next to −12 dBFS partials is about −100 dBFS (the window's sidelobes), so
  the −100.9 dBFS above sits at the floor of what this meter can see.
- `nxs_analysis::stereo`: mono-sum loss. Identical channels read 0 dB, unrelated noise
  3.01 dB, one silent channel 3.01 dB and anti-phase over 100 dB. A 1 ms comb shows up
  in the 500 Hz band (> 6 dB) and not at its 1 kHz peak; a 100 ms anti-phase moment
  shows up in the window measure while the broadband figure stays under 1 dB.
- `nxs_analysis::clicks`: two new known-answer tests. A 0.05 jump in a dark saw reads
  about 17 dB. A **blind spot**: a 0.2 jump in an open saw reads under 3 dB, because
  the saw is itself a train of steps. So the click budget runs with the filter closed.
  The new `transient_excess_above` floor (−90 dBFS) hides a 1e-5 step and still reads
  a 0.05 step at more than 20 dB.

### Loop, a synced LFO with Retrigger, and the live views (2026-11-30)

- **Loop** on both envelopes (the shared block's new option): while a key is held,
  attack and decay cycle instead of holding the sustain; with Sync, the cycle follows
  the song's note lengths. Unit test in `crates/dsp` (`env.rs`), and end to end in
  `test.mjs` (a looping filter envelope only ever shows attack and decay).
- **The LFO** is now the shared LFO block: Rate in Hz (0.3–20) or, with Sync, as a note
  length (8 bars to 1/32, locked to the song position while the transport plays), and
  Retrigger, which gives every voice its own phase from 0 at note-on (free running, all
  voices share one). Six shapes (triangle, sine, square, saw up, saw down, sample &
  hold) all start at 0, or their first level, and rise. A second tab holds Delay and
  Fade In (per voice, from note-on), Phase (start phase), Smooth (a one-pole over up to
  a quarter cycle) and Polarity. `test.mjs` checks a synced 1/4 at 120 BPM (half a
  cycle in 0.25 s), that a retriggered voice starts at 0 while the first runs on,
  silence through a delay, half depth half way through a fade, and that S&H holds one
  level per cycle. Sogno di Gatto now uses a sine vibrato that fades in after 0.6 s.
  With a unipolar LFO, PWM sweeps from the knob's width up; bipolar, over the whole
  range as before.
- **Live views.** The DSP exposes where each voice is on both envelopes (`env-20`,
  `env-29`), each voice's LFO phase (`lfo-39`) and, for the newest voice, the cutoff and
  pulse width it plays (`modulation`). The kit draws markers on the curves and an arc on
  the Cutoff and Width knobs. All of them are exact zeros (or −1 slots) in silence, so
  the UI stays still (`test.mjs` compares every buffer bit for bit).
- **Param ids moved** to make room for the Loop params at base+8: Unison 28 → 38, and
  the LFO's rate 14 → 39 (its block takes 39–48). Ids only need to be unique; presets
  are stored by name and are unaffected.

#### The CPU loop measured itself

The block-1 CPU figure crept up with every param added (9.2 % → 10.5 % → 12.3 %) while
the native cost did not move (3.3–3.8 %). The test's host loop looked every param up by
name in JS before each call; measured on its own, that loop costs **6.2 %** of real
time at block size 1 with 43 params. It now writes the param and transport region as
one prepared byte image per call (still before every block, as the host does), and the
plugin's own cost shows: 5.1 % (ceiling 12 %) and 9.2 % in the worst case (ceiling
20 %). The ceilings are unchanged. Every block-1 figure reported before this, including
the v13 comparison below (which used the same loop for both), carries that offset.

### Unison, added later (2026-11-30)

Unison (1–16) came after the first version, with the budgets kept and extended before
the code: the accuracy test moved to Unison 7 (now all seven of Szabo's saws, where it
had checked five); aliasing and stereo sweep stack sizes too; and a worst-case CPU
ceiling was set. The first run of the stereo sweep failed at Unison 2 (3.25 dB
broadband, 7.3 dB in a band): two hard-panned saws. That led to the 1.5 dB pan limit
below. The default sound changed slightly: Unison 5's offsets are now Szabo's seven
stretched to five (inner pair ±0.041, was ±0.063) and its side saws carry Szabo's full
side power (was 4/6), so Milano 1983 peaks 2 dB higher (−4.4 dBFS).

The aliasing worst moved from −100.9 to −96.5 dBFS because the sweep now includes
Unison 1 and 2: with one or two oscillators each carries the whole level, so its
leftover aliasing is louder than in a five-saw stack (one saw alone measures −97.4 dBFS,
the same as the Crema-off row below). Unison 16 measures −105 dBFS or lower.

### What changed after the first run (stated, not hidden)

1. **Band-null criterion.** It was written as "every third-octave band above −60 dB
   re the loudest". The first run failed with 29 dB "nulls" in bands 52–59 dB down
   (chorus) and 8.8 dB at 63–100 Hz (Crema). Those bands hold no partial of the note,
   only the chorus modulation's skirts or Crema's difference tones. The criterion is
   now "every band that holds a partial". The worst loss in any band above −60 dB is
   still printed: 28.6 dB (chorus II), 8.8 dB (chorus off, from Crema).
2. **Chorus wet level.** An equal wet/dry mix lost 3.6 dB in mono near unison (two
   mirrored delays cancelling). Wet now sits 4.4 dB under dry (ratio 0.6), which
   measures 2.05 dB. No Juno figure was found for this, so the choice is ours.
3. **Stereo width rule.** In a one-off prototype (50 seeds, not kept as a test),
   equal-power panning of near-unison saws left holes in the mono sum up to 23 dB
   deep in one band. The same prototype measured −78 dBFS of aliasing at 1×, which is
   why the engine runs at 2×. Width now grows with
   the slowest beat between two saws: full once it reaches 2 Hz, mono at unison.
4. **A real bug found by the click test.** Voices stopped rendering when the envelope
   ended while the VCA slew still held level: 27 dB clicks at a 1 ms release. A voice
   now runs until its VCA has settled.

## Design numbers and their sources

Source keys: **[SZ]** Szabo, *How to Emulate the Super Saw*, KTH 2010,
TRITA-CSC-E 2010:131
([archived PDF](https://web.archive.org/web/20191104212834/https://www.nada.kth.se/utbildning/grukth/exjobb/rapportlistor/2010/rapporter10/szabo_adam_10131.pdf)).
**[PA]** Andy Harman, measurements of a Juno-60 from recordings,
[github.com/pendragon-andyh/Juno60](https://github.com/pendragon-andyh/Juno60).
**[RS]** Roland Support, "JUNO-60: Technical Specifications".
**[EMM]** Jenkins & Beecher, "Roland Juno 6", *Electronics & Music Maker*, July 1982.
**[SOSX]** Wiffen, "Elka Synthex [Retrozone]", *Sound On Sound*, Dec 1999.
**[JPOM]** Roland JP-8000 Owner's Manual.

| Number | Value | Source |
| --- | --- | --- |
| Supersaw detune curve | 11th-order polynomial, 0.0030115596 … 10028.7312891634·x¹¹ | [SZ] p. 12 |
| Supersaw offsets | −0.11002313, −0.06288439, −0.01952356, 0, +0.01991221, +0.06216538, +0.10745242 | [SZ] Table 1, p. 9 |
| Frequency rule | f₀·(1 + offset·detune(x)) | [SZ] pp. 8–9 (prose) |
| Mix curves | centre −0.55366·y + 0.99785; side −0.73764·y² + 1.2841·y + 0.044372 | [SZ] p. 15 |
| Phases | random on every note-on | [SZ] §3.4, pp. 20–22 |
| Saws in the JP-8000 | 7 | [JPOM] p. 55 |
| Filter after the oscillators | OSC → FILTER → AMP | [JPOM] p. 49 |
| Chorus I / II / I+II rates | 0.513 / 0.863 / 9.75 Hz, triangle | [PA] (measured, not Roland's) |
| Chorus delay, I and II | 1.66–5.35 ms | [PA] |
| Chorus delay, I+II | 3.3–3.7 ms, mono | [PA] |
| Chorus topology | two BBD lines, right sweep inverted, each mixed with dry | [PA] |
| BBD chip | MN3009, two circuits | [EMM] (Juno-6; that the 60 uses the same rests on forum posts) |
| BBD length | 256 stages per line | [PA] |
| LFO rate range | 0.3–20 Hz (and synced note lengths, ours) | [RS] |
| Envelope minimum attack | 1 ms | [RS] |
| Resonance up to self-oscillation | yes (hardware) | [RS] |
| Pulse width range | 50–97 % | [EMM] (Juno-6) |
| Sub-oscillator | square, one octave down, from the main oscillator's flip-flop | blog.thea.codes, "The Design of the Roland Juno oscillators" (analysis, paraphrased by the research tool; secondary) |
| Filter slope | 24 dB/octave (IR3109, 4-pole) | sdiy.info IR3109 wiki; Electric Druid; Wikipedia (all secondary, no Roland document found) |
| Ladder transfer function | 1/((1 + s/ω)⁴ + k) | Stilson & Smith, ICMC 1996 (a standard reference; not re-checked in this work. The unit test checks the filter against this formula directly) |
| SVF | TPT form | Zavalishin, *The Art of VA Filter Design* (2012/2018) |
| PolyBLEP | two-sample residual | Välimäki & Huovilainen, IEEE SPM 24(2), 2007 (record verified; that it is the PolyBLEP source rests on its index keywords, the full text wasn't read) |
| Crema | tanh, ADAA with F = ln cosh | Parker, Zavalishin & Le Bivic, DAFx-16, §5.1 eqs. 19–21 |
| Halfband | Kaiser window, β = 0.1102·(A − 8.7), A = 100 dB, 79 taps | Kaiser, ISCAS 1974 (a standard reference; not re-checked here. The unit test measures the result: ±0.01 dB to 20 kHz, ≤ −100 dB from 28 kHz) |
| Synthex lineage | 8 voices, 2 DCOs, 4-pole multimode filter, chorus with 3 presets | [SOSX] |

Numbers that are ours, not the hardware's: the 2× rate; Crema's range (+24 dB) and its
blend; the chorus filters (9 kHz, chosen under a 256-stage BBD's Nyquist at 5.35 ms:
256/(2·5.35 ms) = 23.9 kHz clock, 12 kHz Nyquist) and the wet ratio 0.6; the 2 Hz
width rule; the 1.5 dB pan limit and the stretched/even offsets for Unison ≠ 7; Env Range's limits (±7 octaves); LFO Filter's (±3 octaves); the VCA slew
(2 × 0.3 ms); the 5 ms steal fade; the output level (one note ≈ −18 dBFS RMS).

## Where it differs from the hardware, and why

- **Unison 1–16 instead of a fixed seven.** Unison (default 5, as the brief asked)
  sets how many oscillators each voice stacks, in every Osc Mode. Supersaw spaces
  them on Szabo's seven offsets, read piecewise-linearly across the stack, so
  **Unison 7 is exactly the JP-8000** (unit test, and the accuracy budget is measured
  there). Saw, Pulse and Saw+Pulse space them evenly across the same span, like a
  classic unison; that is the only difference between Supersaw and a Saw stack. In
  both, Detune runs through Szabo's curve, and the side oscillators share the power of
  his six side saws (6·s²) however many there are, so Mix keeps its meaning at any
  count. An even stack has two centre oscillators sharing the centre level, and the
  sub gets its own phase at f₀ there (a Juno's sub divides its one oscillator; with no
  oscillator at f₀ there is nothing to divide). At Unison 2 both are centre, so Mix
  does nothing. The stack is normalised to one oscillator's power, so neither Mix nor
  Unison changes the loudness.
- **Narrower pans for edge-heavy stacks.** Stacks whose power sits at the edges
  (Unison 2: one saw hard left, one hard right) would lose 3 dB in mono by
  themselves. Pans are pulled in until the expected mono loss (uncorrelated
  oscillators, equal-power pans) is at most 1.5 dB. This touches Unison 2–4 and
  Unison 5 at Mix ≈ 1; the default stack (1.25 dB) is untouched. Not in the JP-8000.
- **Band-limited.** The JP-8000's saws alias on purpose ("airiness", [SZ] p. 23), and
  it high-passes the sum at the fundamental to hide aliasing below f₀ ([SZ]
  pp. 16–19). These saws don't alias (budget above), so the HPF is left out: it would
  also take level off the lower detuned saws and the sub.
- **Szabo's own ripple.** His fit dips 1.2 % between Detune 0.032 and 0.046. It is
  kept as published; a test pins its shape as a check on the transcription. At
  Detune 0 his curve still detunes slightly (0.0030), and that is kept too.
- **Width depends on the beat.** Not in the JP-8000 (see above). At Detune 0.45 a C4
  plays at about 75 % of its Spread; low notes at low detune play nearly mono.
- **Tail Wiggle** is the LFO's master depth: it scales Vibrato, LFO Filter and PWM
  together, and it is how far the cat's tail swings. At the default patch those three
  are at zero, so the tail swings with an LFO you can't hear. Turn one of them up to
  hear what the tail shows.
- **Two envelopes, stepped for the filter.** Like the Synthex (and unlike the
  Juno-60's single ADSR), the amp and the filter each have one; both are the shared kit
  ADSR, with Sync to note lengths. The filter envelope steps once per control chunk
  (16 host samples, 0.33 ms at 48 kHz) and the cutoff glides linearly between steps,
  so even its 1 ms minimum attack is a ramp of three chunks, not a jump. The presets
  give the filter its own shape (a slower swell on the pads, a faster close on the
  pluck); Milano 1983 uses the same curve for both, as the Juno-style version did.
- **The filter is linear.** It is the exact pole layout of a 4-pole ladder, built from
  two TPT SVFs, with the ladder's 1/(1 + k) bass loss. It doesn't saturate and can't
  self-oscillate. Resonance stops at k = 3.92 (about +26 dB). The hardware sings on
  its own at full resonance.
- **Chorus sources.** The rates and delays are measurements by a third party, not
  the service manual (which was not found). The manual reportedly gives
  0.5 / 0.83 / "1" (probably 10) Hz for the Juno-60, and 0.4 / 0.67 / 8.06 Hz for the
  Juno-6. No BBD noise or clock bleed is modelled.
- **Synthex.** Its lineage here is the dark faceplate, the bright stripe and the
  chorus as a fixed effect. No Synthex number drives the DSP, because none was found
  beyond those in the table. Its use in Italo disco is not documented beyond one
  interview remark (bonedo.de), so the report claims nothing more.

## Presets: what the contract allows

The `.fmx` format has **no preset field**. Studio's presets store a device's params and
custom state (§5), and nothing ships factory presets. The five presets ("Milano 1983",
"Espresso Dirty", "Cosmic Chords", "Rimini Pluck", "Sogno di Gatto") are therefore
param sets in `plugin.json`. The packer hands them to the UI, which applies one on
click as one `SPVFUI` per param (Volume stays). Consequences:

- A preset load is about 26 undo steps in Studio, not one: the contract has no
  multi-param gesture.
- The **Preset** param only remembers the last pick, for the UI. It is
  non-automatable, but it still shows in the host's param list, where changing it
  does nothing.
- Without the UI (offline renders) presets do nothing, by design: the params are the
  sound.

## Listening test

```sh
cargo run --release -p nxs-sedere-di-gatto --example render
```

Writes `target/sedere-di-gatto/renders/` (48 kHz, 32-bit float stereo, Volume 0 dB, no
normalisation):

| File | Preset | Notes (120 BPM) | Length, peak |
| --- | --- | --- | --- |
| `stab.wav` / `stab.mid` | Milano 1983 | two bars of off-beat sixteenths (beats 1&…4&), Cm7 (C4 Eb4 G4 Bb4) then Abmaj7 (Ab3 C4 Eb4 G4), velocity 110 | 5.4 s, −5.4 dBFS |
| `pad.wav` / `pad.mid` | Cosmic Chords | one bar each, held 3.9 beats: Am(add9) A3 C4 E4 B4 · Fmaj7 F3 A3 C4 E4 · C C3 G3 C4 E4 G4 · G(add9) G3 B3 D4 A4, velocity 96 | 12.0 s, −4.0 dBFS |

Record the hardware playing the `.mid` files with a comparable patch, level-match the
takes by loudness, and play them blind in random order.

## Baseline: v13

The earlier `Sedere_di_Gatto_v13.fmx` was measured as a baseline, as data only; it is not
in the repository. It folds presets into its waveform switch and has its own ADSR.
Its UI embeds a JPEG and runs `requestAnimationFrame`. Same CPU loop, same chord:
**2.66 %** (block 4096) and **8.73 %** (block 1), against this plugin's 3.08 % and
9.23 %. This plugin costs about 15 % more and does more for it: 2×
oversampling, five saws per voice, a 4-pole filter and the BBD chorus. A C3 note at
v13's defaults loses 0.98 dB in mono. Its aliasing and supersaw curves could not be
measured, because its oscillator frequencies are unknown.
