# Caticom: report

An 8-voice chiptune instrument whose core is a register-level Ricoh 2A03 (`nxs_dsp::apu`),
played by a FamiTracker-style driver, with every modern addition a labelled departure
that switches off. The design, the sources and every decision are in
[DESIGN.md](../DESIGN.md); §10 there lists what changed after review.

## Budgets

The thresholds were written into DESIGN.md §7 before the code that had to meet them.
Each test prints its measured value next to its threshold and keeps the lines in
`target/budgets/` (`make check` prints them). Where a threshold was changed after
measuring, it says so.

| Budget | Threshold | Measured | Where |
| --- | --- | --- | --- |
| LFSR bit-exact | exact | the first 18 states as worked out by hand; long mode visits all 32 767 non-zero states once; short mode: 352 cycles of 93 steps and one of 31, seed 1 on a 93 | `crates/dsp/src/apu.rs` tests |
| Differential test against blargg's Nes_Apu (Game_Music_Emu 0.6.4), 11 register logs: four duties, a volume, Pulse 2, triangle, short noise, three sweeps | pitch within 0.1 ct; harmonics within ±0.3 dB (half the smallest 4-bit volume step) | pitch **≤ 0.012 ct** against the reference, **≤ 0.036 ct** against the period formula; harmonics **≤ 0.085 dB** (pulses), **≤ 0.24 dB** (triangle, noise) | `tests/reference.rs`. See "The differential test" below |
| Aliasing, chip-exact path at C7, 48 kHz, 20 Hz–18 kHz, on the chip's own pitch grid | < −80 dBFS | **−115.0 dBFS** worst (pulse 50 %), −123.3 (12.5 %), −115.2 (triangle) | `budget_aliasing_at_c7_below_minus_80_dbfs` |
| Width: Spread 100 %, Split 100 %, Width 100 % | broadband < 3 dB, every band within 30 dB of the loudest < 6 dB | **1.91 dB** worst broadband, **4.73 dB** worst band | `budget_width_keeps_the_mono_sum_and_the_low_end`. Revised after measuring, see below |
| Low end mono: two triangles panned apart at Width 200 % | side < −20 dB re mid below 60 Hz | **−37.7 dB** | same. Revised before measuring (the stated −40 dB couldn't hold just under the corner of a 4th-order high-pass) |
| Clicks at macro and arp steps | transient excess < 3 dB over neighbours (or −90 dBFS) | **0.09 dB** worst (triangle), −7.3 dB (pulses behind a closed filter) | `budget_no_clicks_at_macro_and_arp_steps` |
| CPU, wasm in Node V8, 8 voices: the default | block 4096 < 10 %, block 1 < 15 % | **1.8 %** and **6.9 %** | `test.mjs` |
| CPU, the worst case: 8 voices, all four channels, long noise at its fastest period, drive, split, crush, filter | block 4096 < 10 %, block 1 < 15 % | **9.0–9.8 %** (passes, with little margin) and **17.0–18.0 %**: **MISSED** | `test.mjs` keeps a 20 % guard so it can't get worse |
| Never non-finite: random extreme params, 8 notes, malformed macro state, blocks 1–4096, 44.1/48/96 kHz | finite, ≤ 4.0 | finite, peak 2.27 | `output_is_finite_and_bounded_at_every_rate`, `engine.rs` |
| Headroom: every preset, a four-note chord struck in one block | < 0 dBFS | −3.7 dBFS loudest (Crush Snare) | `test.mjs`. Changed from eight notes, see below |
| Stillness | buffers bit-identical in silence, output exactly 0 | yes | `test.mjs` |
| Layout | `ui-layout-check.js` `{ ok: true }` on every tab | yes, all four tabs of both tab groups | browser |

## The differential test

The reference mixes the channels **linearly**, with the wiki's linear weights (its
non-linear mode needs a part Game_Music_Emu doesn't ship). So Caticom plays the logs with
its Linear mixer, through the same code path every voice uses. The test therefore checks
everything before the mixer: timers, duty sequences, the triangle, the noise register,
the sweep (both negate rules, and the frame-counter timing that clocks it), and the
4-bit levels. The non-linear mixer is checked against the wiki's formulas and tables in
`crates/dsp/src/apu.rs`.

Three of the reference's own conventions are taken out before comparing, each with its
cause in the reference's source:

- Its time base: Blip_Buffer converts CPU cycles to samples with a 16-bit fixed-point
  factor, round(48000 / 1789773 · 2¹⁶) = 1758 instead of 1757.62. Its sample clock runs
  0.38 cents fast. Corrected exactly; Caticom's pitch also matches the period formula on
  its own.
- Its output scale: twice the wiki's amplitude on every channel. One gain is removed, after
  checking that it is a factor of 2 (5.96 dB measured).
- Its band-limiting: Nes_Oscs.h renders the triangle and noise with a medium-quality
  `Blip_Synth`, whose response rises above about 7.5 kHz. Those two channels are compared
  up to 7 kHz, the pulses up to 10 kHz.

`make apu-reference` downloads the reference at a pinned hash into `target/`, builds it
with clang++, and commits only the measured numbers (`tests/reference.json`).

## Analysers

No new analyser was written. The budgets use `nxs_analysis::offgrid`, `stereo`, `clicks`
and `harmonics`, each validated on signals with known answers in Sedere di Gatto's and
Nyan Vocalist's reports. The step buffer's own test measures a stepped square with a
Blackman-Harris DFT (side lobes under −92 dB) and asserts aliases under −90 dB.

## Still short of the chip, or of the brief

Stated plainly:

1. **CPU at block size 1, worst case: 17–18 % against 15 %.** The cost is per call: every
   voice runs its chip, three step buffers and its filter for each one-sample block. The
   default patch is 6.9 %. A way forward: render each voice a control chunk ahead.
2. **The worst case at block 4096 passes with little margin** (9.0–9.8 % against 10 %). A busy
   CI machine could fail it.
3. **Poly 8 is a departure.** One console plays one note; eight consoles are summed
   linearly, so the DAC's compression never acts across notes. Mono is the chip-exact mode.
4. **Chord arp forces one console** (in Poly too), as a one-channel arpeggio does on the chip.
5. **Not modelled:** the DMC; the frame IRQ and $4015 reads; the 3–4-cycle delay of a $4017
   write; the Famicom's RF stage; the triangle's timer phase while it is halted (it restarts
   from a full period, under one step). Periods 0 and 1 of the triangle (ultrasonic) are
   rendered as their mean level; the driver never sets them.
6. **An always-on 5 Hz DC blocker per voice.** The chip's output is unipolar and a halted
   triangle holds a level; the blocker lets a voice settle at exactly zero. Inaudible, but
   it means "every departure off" is the chip plus a 5 Hz high-pass.
7. **Note-on is a DC step.** The chip's output is unipolar, so notes struck together thump
   through the console high-pass. Kept, because the console does it; the headroom budget is
   therefore a four-note chord in one block, not eight.
8. **Driver conventions that are Caticom's own:** the volume rule (⌈a·b/15⌉, never 0 from
   two non-zero volumes), the pitch macro's sign (positive is higher), loop and release
   interplay in the macros, and Arp Speed pacing the arpeggio macro too. FamiTracker's help
   confirms only the `|` and `/` markers, the ranges, and slides in "pitch units per tick".
9. **The Width knob above 100 % trades mono for width by construction** (4.96 dB at 200 %),
   and **Pulse Split keeps 20 % crossfeed** at full, so the mono budget holds.
10. **A 25 % and a 75 % pulse in phase are silent in mono**, on the chip itself; Split makes
    them audible in stereo only. Excluded from the width budget, and said so in the test.
11. **The Shape tabs' dots light while a voice runs the block,** not only when it changes the
    sound (an LFO at depth 0 still lights).
12. **The 50 Hz tick is the PAL frame rate on an NTSC chip** (a departure); a PAL machine
    also has a different clock and noise table.
