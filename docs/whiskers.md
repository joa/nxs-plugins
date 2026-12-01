# Whiskers: design and measurements

Whiskers is an effect. Every hit in its input plucks a "whisker", a modal resonator
tuned to a note of a chord, so that a hat loop turns into an arpeggio that moves with
the beat instead of a drone.

This document records the five design decisions the brief asked to settle first, the
sources the materials come from, and every proof with its threshold. The thresholds
were set before measuring. Where one was missed, it says so.

- **Code:** `crates/dsp/src/modal.rs` (the bank), `plugins/whiskers/src` (the plugin)
  and `crates/analysis/src/{modes,key,pluck}.rs` (the analysers).
- **Budgets:** `plugins/whiskers/tests/budgets.rs` and `plugins/whiskers/test.mjs`.
- **Experiments:** `plugins/whiskers/examples/{drone,calibrate,listen}.rs`.

```text
 exciter ─┬─ LR4 split ─ low/mid/high detectors ─┐ hits ─▶ arp ─▶ pluck ─▶ ┌──────────────┐
 (main or │                                      │                        │ 16 slots ×   │ wet
 sidechain)└──────────── full-band detector ─────┘ held part × Sustain ──▶ │ ≤10 modes    ├─ trim ─ soft ─┐
                         notes (Follow / Chord / Scale) ─▶ slots ────────▶ │ (48 F4 lanes │  (match) limit│
                                                                           │  of 4 modes) │               │
 in ──────────────────────────────────────────── dry ──────────────────── Mix (equal power) ◀────────────┘
```

## The bank

- **What a mode is.** Each mode is a complex one-pole: `z ← r·e^{iω}·z + g·x`, with
  `y = Im z`. This is the "phasor filter" of Mathews and Smith (SMAC 2003).
- **Why it is safe to retune.** Changing ω only changes how far the state turns next.
  It never changes |z|, the mode's amplitude.
  - So a ringing mode can be retuned, re-damped or re-panned without a jump.
  - |z|² is the mode's energy, exact and free. The limiter and the display read it.
- **Lanes.** Four modes share one `F4` lane.
  - A slot has 3 lanes, so 12 places, of which the largest material fills 10.
  - **Maximum:** 16 slots × 10 = 160 sounding modes, in 48 lanes.
  - Silent slots aren't run.
- **Per-mode normalisation.** Each mode gets the input gain `g = a·√(2(1−r²))`. Its
  impulse response then has energy a², whatever its decay: a pluck carries the same
  energy at T60 = 50 ms as at 20 s.
  - The amplitudes a are normalised so that Σa² = 1 for every material and tone.
  - `modal::tests` checks this to 1 %.
- **Silence.** A lane whose energy is under −140 dB is set to exactly zero. That keeps
  denormals out and lets the display stop drawing.

## 1. Excitation

### How a hit plucks

A hit plucks with an **impulse**, not with the hit's own audio. Hats have almost no
energy at a whisker's pitch, so if their audio were the excitation, the whiskers would
barely ring. The impulse rings every mode, as a plectrum does.

- **Strength.** The pluck's strength is the hit's peak, taken over the first 1 ms.
- **Energy.** A pluck carries the energy of 40 ms of that peak's power. This is
  calibrated in `examples/calibrate.rs`, where the loudness trim settles at:
  - about −10 dB on hats;
  - 0 to +6 dB on full kits and vocals;
  - up to +9 dB on a kit that plays one hit a bar.
- **Detection.** A fast envelope (instant rise, 8 ms fall) runs against a slow one
  (25 ms mean).
  - A hit is a rising signal whose fast envelope passes the slow one by a ratio.
    Sensitivity sets the ratio, from 18 dB down to 2.3 dB.
  - The signal must also be above −60 dBFS.
  - After a hit, the detector ignores input for 40 ms.
- **Latency.** None for the dry. A pluck lands 1 ms after its hit.

### Band-split routing

LR4 crossovers at 250 Hz and 3 kHz split the input into low, mid and high bands, each
with its own detector. Each band plucks a group of whiskers:

| Band | Whiskers it plucks |
| --- | --- |
| Low | the lower half |
| High | the upper half |
| Mid | the middle half |

The groups overlap, so a hats-only loop still walks half the whiskers: three of the
default six, in order (see "Arp order" below).

- **The band gate.** A band plucks only if its peak is within −20 dB of the full
  signal's. Without the gate, a hat's leak through the crossover plucked the low
  whiskers quietly at every hat.
- **Merging.** Plucks of one whisker less than 5 ms apart are one pluck. One hit is
  seen by several bands a few samples apart.
- **Routing = All** uses one full-band detector and walks every whisker.

### Transient vs sustain

The detector also splits the sound into its hits and its **held part**:
`x · min(1, slow / (⅔·fast))²`. That factor is about 1 on a sustained tone and near 0
while a hit rises.

- Sustain feeds the held part continuously into the group's whiskers.
- That feed is scaled by √(1 − r) of the pitch mode, so a held tone rings a whisker at
  about the same level whatever the decay.
- Drums give almost no held part. A vowel gives a lot.
- **Measured on a known signal** (`sustain_makes_a_halo…`): a tone on the whisker's
  pitch, gated 0.5 s on and 0.5 s off with ramps too slow to count as hits.
  - Sustain 70 % puts the wet during the tone 28 dB over Sustain 0 (budget 12 dB).
  - At Decay 0.3 s the wet in the gaps is 88.6 dB under the wet during the tone
    (budget 20 dB): a halo that follows the tone.
  - At Decay 3 s they are only 12.1 dB apart: the whisker rings on through the gaps.
    That is a smear, so a halo needs a short Decay, and the Vocal Halo preset uses
    0.6 s.

### The choke

Re-plucking a whisker that still rings goes into a **fresh slot** tuned to the same
note, and the old slot fades with an 8 ms time constant. This is what a plectrum or
mallet does to a string or bar it strikes again.

- A choking slot is freed 60 dB below the energy it had when choked.
- Ring-out gives way to the choke: notes that have left the chord are choked as needed
  to keep two slots free.
- **Rejected first try:** choking in place, −24 dB over 2 ms. It smeared the note
  across its neighbours' pitches, a thump, and it also delayed the pluck by 2 ms.

### The drone problem, measured

The comparison holds everything else fixed:

- the same bank, decay, chord (A minor 7 from A3, six String whiskers) and loop, with
  Mix 100 %;
- **plain filtering** means the whole input feeds every whisker continuously, without
  hits, arp or limiter;
- the design was also run with its two new parts, the choke and the band gate,
  switched off and on.

The metric is the **pluck contrast** (`nxs_analysis::pluck`): the median, over hits,
of how far the note that grew most rose at the hit, in dB. A drone reads about 0 dB.

- **Validated** before use on known signals:
  - a steady tone reads 0.0 dB;
  - a tone struck every Δ seconds with decay T60 reads 60·Δ/T60 dB, under-reading by up
    to 60·0.05/T60 dB (it never over-reads);
  - it names the struck note of a known arpeggio;
  - its leak into silent neighbours is stated.

Contrast in dB, with synthetic hats (`examples/drone.rs`):

| Spacing | Decay | Plain | Neither | Gate | Choke | Both (shipped) |
| --- | --- | --- | --- | --- | --- | --- |
| 8ths | 0.3 s | 41.5 | 47.8 | 47.8 | 47.8 | 47.8 |
| 8ths | 1.2 s | 13.0 | 30.5 | 31.8 | 33.9 | 31.9 |
| 8ths | 4 s | 5.3 | 9.5 | 9.5 | 12.9 | 9.2 |
| 16ths | 0.3 s | 20.0 | 43.9 | 44.4 | 44.1 | 44.4 |
| 16ths | 1.2 s | 7.5 | 14.8 | 15.1 | 17.4 | 15.5 |
| 16ths | 4 s | 3.8 | 4.3 | 4.4 | 7.2 | 5.2 |
| 32nds | 0.3 s | 5.3 | 24.7 | 25.7 | 28.3 | 25.7 |
| 32nds | 1.2 s | 3.1 | 7.3 | 7.2 | 9.0 | 6.9 |
| 32nds | 4 s | 2.3 | 5.6 | 7.7 | 4.4 | 2.4 |

**Plain filtering drones** wherever the hits are denser than the decay: 16ths at
1.2 s give 7.5 dB, 32nds give 2 to 5 dB. Its contrast is high only when every hit
dies away before the next, and then it is a chord swelling, not an arpeggio.

**Plucks move.** Reading the shipped column: the design beats plain filtering in
8 of the 9 cases, most where plain drones (16ths at 1.2 s: 15.5 dB against 7.5 dB).

**Where the fix stops.** At 32nds with a 4 s decay the shipped design reads 2.4 dB,
the same as plain filtering (2.3 dB): it drones too. This is not a law of physics:

- The gate-only build reads 7.7 dB there. Without the choke, a re-pluck lands on a
  whisker that still rings and adds to it with whatever phase it meets, so the level
  jumps or dips at the hit.
- With the choke, a re-pluck replaces the old ringing at about the level the last
  pluck had. A whisker in a group of n, struck every n hits, then rises only by what it
  lost since: about 60·(n·spacing)/T60 dB, here 2.8 dB.
- So the choke costs 5 dB of contrast at the densest, longest setting. Decay is the
  control for it.

**Choke vs gate.**

- With the gate on, as shipped, the choke moves synthetic contrast by no more than
  ±0.8 dB, except at 32nds with a 4 s decay (−5.3 dB, above).
- Its gains show on the local loops: +0.9, +9.2 and +4.7 dB over the gate alone.
- It also caps the energy a re-plucked whisker can hold: what was ringing fades
  instead of piling up.
- The gate costs 2–4 dB next to the choke in the gate-off columns, because without it
  a hat also plucks a mid-group whisker, and two notes rising per hit read as more
  contrast. The gate stays: with it, one hat is one note.

**Arp order.** On 16th hats at 1.2 s, on A3 C4 E4 G4 (no note on another's mode):

| Routing | Plain | Design |
| --- | --- | --- |
| All | 21 % | 100 % |
| Bands | 8 % | 100 % |

A hit counts when its struck note is the next one of the arp's cycle.

**Local loops.** The three drum loops from the local source, high-passed at 3 kHz into
hats only, decay 1.2 s. Contrast in dB:

| Loop | Plain | Shipped |
| --- | --- | --- |
| 102 hits | 7.7 | 17.7 |
| 46 hits | 22.3 | 26.7 |
| 67 hits | 11.6 | 13.5 |

The arp order can't be measured on these: the plugin's detector and the reference
onsets don't agree hit for hit on real loops (flams, open hats).

## 2. Material as physics

Every frequency and damping value comes from a table that was opened and read. None is
tuned by ear. Mode amplitudes are not in the sources: they are a design choice (the
Tone tilt) and are labelled as one in the code.

**The rule for a note.** The pitch mode sits on the note and decays in Decay seconds.
Every other mode keeps its measured frequency ratio and its measured decay relative to
the pitch mode.

| Material | Source and object | Modes | Ratios to the pitch | Decay |
| --- | --- | --- | --- | --- |
| String | Ege & Chaigne, "End conditions of piano strings", ISMA 2007 (arXiv:1101.4511), p. 7 table, "isolated string": a piano string on a rigid frame | 6 | 1 : 2.001 : 3.004 : 4.009 : 5.017 : 6.032 (measured stiffness inharmonicity) | αₙ = 0.43, 1.38, 6.24, 1.12, 1.97, 5.24 s⁻¹; T60 = 3 ln10/α. Not monotonic: that's the rig. |
| Glass | Ablitzer, "Peak-picking method…", Acta Acustica 10 (2026) 18, Table 1, microphone: a struck stemmed wineglass | 10 (5 doublets) | 674.2/678.3, 1756.0/1769.7, 3345.7/3361.2, 5296.2/5305.0, 7377.7/7396.9 Hz; pitch on the first doublet's mean | ξ = 0.025–0.087 %; T60 = 3 ln10/(ξ·2πf) |
| Wood | Frequencies: Murata, Matsumoto & Nakamura, Mokuzai Gakkaishi 69(4) (2023) 147, Table 3: a rectangular rosewood bar, struck at its centre (bending modes 1, 3, 5) | 3 | 925.2 : 4430 : 9169 Hz = 1 : 4.788 : 9.910 | Brancheriau, Kouchade & Brémaud, J. Wood Sci. 56 (2010) 371, p. 378: rosewood, α = 6×10⁻⁶f² − 9×10⁻¹⁴f⁴ (n = 88), "only within the 40–5500 Hz interval" |
| Metal | Carvalho, Debut & Antunes, Heritage Science 9 (2021) 157, Table 1, experimental: an 18th-century bronze carillon bell | 10 (hum, prime, tierce, quint and nominal, each a doublet) | 1487.6/1490.8, 2891.8/2898.1, 3593.8/3594.0, 4854.4/4855.9, 6048.2/6060.8 Hz; pitch on the prime | damping 0.02–0.04 % (one significant figure) |

Notes on the sources:

- **Wood's law is a material property.** It is applied at the frequencies actually
  played, and held at the edge value outside 40–5500 Hz (the law turns negative above
  8.2 kHz).
- **Wood's law:** the 3.8×10⁻³ internal friction quoted in Brancheriau's text and the
  fitted α (through η = α/πf) disagree. We use α as printed.
- **Wood alternatives:** no open source gives both ratios and per-mode decay for one
  wooden bar. Chaigne & Doutaut 1997 is paywalled. Murata gives the decay only as a
  figure, so its values aren't citable.
- **Metal:** three of the table's printed ratios don't reproduce from its own
  frequencies. We use the frequencies.

## 3. Gain

1. **Per mode:** unit-energy normalisation (above).
2. **Per whisker, soft limit for dense input:** each slot's stored energy is measured
   every 32 samples. Its excitation is scaled by `1/√(1 + E/E_cap)`, where E_cap is
   four full-scale plucks.
3. **Loudness match:** the K-weighted power of dry and wet, each averaged over 3 s
   (tails and gaps included), gives a trim.
   - The trim is ±12 dB, moves at most 6 dB/s, and moves only while the dry is above
     −50 dB.
   - Freezing it in gaps is what keeps tails from pumping it.
4. **Wet soft limit:** linear to −9 dBFS, then a tanh knee to −6 dBFS.
   - A pluck starts at full amplitude, so a wet matched to the dry's loudness peaks
     higher than the dry.
   - With a ceiling at 0 dBFS, the host's drum loop (peaks 0.87) came out at 1.24
     (+1.9 dBFS) at Mix 50 %. With this ceiling it comes out at 0.955.
5. **Mix** is equal power. The wet is matched to the dry and the two are uncorrelated,
   so loudness holds across the knob. The ends are exact: at 100 % no dry leaks.

## 4. Retuning

- **Structure:** the complex one-pole (above), so retuning never changes stored energy.
- **Decision: notes ring out, they don't glide.**
  - A gliding mode passes through pitches outside the chord: a smear, and out of key.
  - Ringing out keeps every mode on a chord pitch, which is also what makes the
    pitch-error proof exact.
- **On a chord change, each wanted note takes:**
  1. a slot already ringing that note;
  2. else a silent slot;
  3. else the quietest ringing slot, faded with an 8 ms time constant first. A pluck aimed at it in those
     3 ms is dropped; this only happens when every spare slot is busy.
- **Decay, Tone, Material and Width retune ringing slots in place.** A material change
  moves the modes' frequencies under a continuous amplitude: no click.
- **Pans glide.** A note that stays but changes rank, or a Width or Whiskers change,
  moves a ringing whisker's pan. The bank glides its output gains in a straight line,
  one step per sample, over 30 ms.
  - Stepped at once, that clicked: +9.6 dB over the steady sound (Metal).
  - Stepped every 32 samples it still clicked, +4 dB.
  - Now it reads −23 dB.

## 5. Pitch source

- **Follow:** the held notes, lowest eight. The contract delivers notes at block start
  and releases them all on stop.
  - With none held, nothing is plucked and the whiskers ring out (no latch). A note
    input that goes quiet should mean quiet.
- **Chord:** ten chord types on Root and Octave, stacked an octave at a time up to the
  Whiskers count.
- **Scale:** nine scales, one degree per whisker.
- **Sidechain as exciter: yes.** With Exciter = Sidechain and a sidechain connected, the
  sidechain's hits pluck and its held part feeds the halo, while the main input plays
  as the dry. With nothing connected it falls back to the main input.
- **Shared ADSR: not used, by decision.**
  - AGENTS.md asks for the shared ADSR on anything that starts sounds on notes.
  - Here notes don't start sounds; they only tune the whiskers, and hits start them.
  - A whisker's envelope is its physics: an instant attack and the material's measured
    decay, scaled by Decay.
  - An ADSR would replace the measured decay with a drawn one, which is the opposite of
    the brief. If the user wants one anyway, it would go on the halo feed.

## Proofs

| Proof | Threshold | Measured | Status |
| --- | --- | --- | --- |
| Pitch error of every mode vs note × cited ratio | 0.5 cents | 0.083 cents worst (A2, A4 at 1 s; A5 at 8 s; all materials) | met |
| Fitted T60 vs Decay (String, 0.05–8 s) | 2 % | 0.05 % worst | met |
| T60 of every mode vs Decay × cited relative decay | 2 % | 0.67 % worst | met |
| Mode ratios vs cited table, per material | 0.5 cents | (same fits) | met |
| Clicks at full-chord changes (Min9 on 8 whiskers, Decay 8 s, 32nd hats, Sustain 50 %) | +3 dB over steady | +2.4 dB worst (Metal) | met |
| Clicks when kept notes change rank (Am7 ↔ Cmaj7), and at Width and Whiskers steps; changes between hats | +3 dB over steady | −7.6 dB (String), −23.2 dB (Metal); +9.6 dB with an instant pan step, so the test sees one | met |
| Sustain halo on a gated tone (Decay 0.3 s) | in-tone ≥ 12 dB over Sustain 0; ≥ 20 dB over the gaps | +28.0 dB; 88.6 dB apart (12.1 dB at Decay 3 s, reported) | met |
| Sidechain as exciter (wasm, the host's sidechain region and flag written) | kicks pluck: wet peak > 0.1; unplugged < 0.01 | met | met |
| No NaN/inf: every control alone at min and max, all at min, all at max, 12 random sets × clicks, hats, full-scale sweep, hot noise, silence and held notes; plus all controls swept together | harness throws on any non-finite sample | none | met |
| Key detector names the set key, Chord mode, 24 keys | 24/24 String, Glass, Wood | String 24, Wood 24, **Glass 23** | **Glass missed** (C♯ minor read as major), guarded at 23 |
| Key, Metal | reported | 2/24 | the bell's tierce (+374 cents), quint (+887 cents) and hum outweigh the prime |
| Key, Scale mode | reported | String 17 (+7 relative), Glass 9 (+12), Wood 9 (+7), Metal 2 (+2) | a scale and its relative minor are the same seven notes |
| Wet vs dry loudness (drum loop at −2 dBFS and at full scale, every material, three decays) | ±2 LU | −1.0 to +0.7 LU | met |
| Output peak, the test host's drum loop (peak 0.84), every preset at its own Mix and at 33, 50, 70 and 100 % | under 0 dBFS | 0.978 worst (Bell Tower) | met |
| Trim on a sparse loop (one hit a bar) | spread < 1 dB | 0.53 dB, at +9.1 dB (not pinned) | met |
| Soft limit on dense hot input | wet peak < 1; 8× hits ≪ +18 dB | 0.50; +6.4 dB | met |
| CPU, worst case (8 Metal whiskers, Pattern Chord, Routing All, Sustain 100 %, Decay 8 s; all 16 slots checked to ring: 160 modes) | 5 % at block 4096, 9 % at block 1 | 1.19 %, 4.71 % | met |
| Block size doesn't change the sound | bit-exact vs blocks of 128 | bit-exact (random, 1, 100) | met |
| reset() plays like a fresh instance | bit-exact | bit-exact | met |

**Analysers, each validated on known signals first:**

- **`modes`** fits damped sinusoids per band: heterodyne, CIC low-pass, decimate, then
  Prony with six spare poles and a 10⁻¹⁰ diagonal load. Validated on:
  - one mode;
  - a doublet 4 Hz apart with neighbours;
  - a 20 s decay in 3 s;
  - a 0.07 s mode between slow, loud neighbours;
  - −60 dB noise.

  A doublet that doesn't beat once within its decay can't be resolved by any method:
  it is checked at its mean, within half its spacing.
- **`key`** is Krumhansl–Schmuckler on a chroma with Gómez's HPCP harmonic weighting
  (0.6^(h−1), 4 harmonics). Validated on I–IV–V–I cadences in all 24 keys with 1, 6
  and 12 harmonics. Without the weighting, a C major cadence of harmonic tones read as
  G major.
- **`pluck`**: see "The drone problem, measured".

## Listening note

I can't listen. Everything below is measured, and the renders are for the user's ears.

The three loops come from the local source and are looped to 16 s. Hits are counted
from 4 s on. Renders are in `~/data/whiskers/renders`, design and plain, wet and mix.

| Loop | Preset | Hits | Contrast, design / plain | Hits rising ≥ 6 dB | Note changes at a hit | Halo: wet in voice minus in gaps |
| --- | --- | --- | --- | --- | --- | --- |
| Sparse drums | Init | 22 | 31.3 / 18.4 dB | 91 % / 82 % | 100 % / 62 % | 29.9 / 23.4 dB |
| Dense drums | Init | 68 | 22.7 / 2.6 dB | 84 % / 22 % | 91 % / 79 % | 7.0 / 0.4 dB |
| Vocal | Vocal Halo (Decay 0.6 s) | 25 | 45.1 / 10.0 dB | 100 % / 68 % | 96 % / 88 % | 7.0 / 8.3 dB |

"Halo" uses the gated-tone test's method on real audio: the wet's mean level in 100 ms
frames where the dry is within 20 dB of its loudest, minus where it is more than 45 dB
under.

**Does it move with the beat?**

- **Sparse loop: yes.** Every hit plays the next note. Plain filtering also moves here,
  but as a chord swelling: every note at once.
- **Dense loop: yes, and this is the case the design is for.** Plain filtering is a
  drone (2.6 dB contrast, a fifth of hits audible, its wet as loud in the gaps as in
  the hits). Whiskers keeps 84 % of hits audible as plucks.
- **Vocal: the syllables pluck** (45.1 dB against 10.0). At Decay 0.6 s the wet falls
  7 dB in the gaps, about what plain filtering does (8.3 dB). The vocal's gaps are
  short, so neither smears much at that decay.
  - The halo itself is proven only on the gated tone (above).
  - At the preset's first setting, 3 s, the wet did not follow the voice; that is why
    the preset now uses 0.6 s.
- **Metal will sound about 50 cents sharp and an octave low on its own.** The pitch
  sits on the bell's prime, as the source's table does. But the hum, at 0.514× (47
  cents sharp of an octave below), rings 2.9 times longer at the same amplitude, so it
  is likely what the ear takes as the note. Whether the pitch should sit on the hum is
  the user's call.

## Open

- **Glass key**, 23/24 in Chord mode.
- **Metal key**, 2/24: the measured bell partials don't carry the set key.
- **Halo on real voice:** proven on a gated tone; on the vocal it measures no better
  than plain filtering at Decay 0.6 s.
- **The shared-ADSR exception** is the user's call.
- **Metal's pitch:** prime or hum, also the user's call.
- **Sidechain:** proven in the wasm with the host's sidechain region written. The hits
  in the test host weren't checked by ear.
- **Glide on chord changes** was rejected for ring-out. It could come back as an
  option.
- **The renders need human ears.**
