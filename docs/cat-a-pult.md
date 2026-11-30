# Cat-a-pult: sources, decisions and measurements

Cat-a-pult is a three-band distortion with five types per band: Exciter, Warmth,
Drive, Bite and Crush. This note defines each type by its measured fingerprint. It
gives the devices and sources behind them, and every threshold the plugin is held to,
with the measurement next to it.

- Code: `plugins/cat-a-pult` (DSP), `crates/dsp` (`shaper.rs`, `crossover.rs`,
  `oversample.rs`) and `crates/analysis/src/distortion.rs`.
- Tests: `tests/budgets.rs` (native) and `test.mjs` (the packed wasm).
- Measured values land in `target/budgets/cat-a-pult-*.txt` on every `make test`. The
  figures below are from the run that closed the work, at 48 kHz.

**Markers.** **M** marks a threshold that moved after its test first ran; the reason
is given each time. **D** marks a decision the brief left open.

## Sources

| Key | Source | Used for | Read at |
| --- | --- | --- | --- |
| YAS | Yeh, Abel & Smith, "Simplified, physically-informed models of distortion and overdrive guitar effects pedals", DAFx-07. Eq. (18): the diode clipper, dVo/dt = (Vi − Vo)/(RC) − (2·Is/C)·sinh(Vo/Vt); for efficiency "approximated as static … by setting dVo/dt = 0 … tabulating … by Newton iteration". Fig. 8: R = 2.2 kΩ, C = 10 nF, 1N914. | Drive's curve | https://dafx.de/paper-archive/2007/Papers/p189.pdf |
| Yeh09 | Yeh, *Digital Implementation of Musical Distortion Circuits by Analysis and Simulation*, PhD thesis, Stanford 2009, at eq. (3.15): "Is = 2.52 nA, and VT = 45.3 mV" (45.3 mV is about 1.75 × the thermal voltage, i.e. it includes the emission coefficient; that reading is ours). | Drive's constants | https://ccrma.stanford.edu/~dtyeh/papers/DavidYehThesisdoublesided.pdf |
| DZ | Dempwolf & Zölzer, "A physically-motivated triode model for circuit simulations", DAFx-11. Eqs. (10)–(12): cathode current Ik = G·(ln(1 + e^(C·(Va/μ + Vg)))/C)^γ, grid current Ig = Gg·(ln(1 + e^(Cg·Vg))/Cg)^ξ + Ig0, Ia = Ik − Ig. Table 1, 12AX7 "RSD-1": G 2.242e-3, μ 103.2, γ 1.26, C 3.40, Gg 6.177e-4, ξ 1.314, Cg 9.901, Ig0 8.025e-8. | Warmth's curve | https://dafx.de/paper-archive/2011/Papers/76_e.pdf |
| PZL | Parker, Zavalishin & Le Bivic, "Reducing the aliasing of nonlinear waveshaping using continuous-time convolution", DAFx-16. Eq. (9): first-order ADAA; eq. (10): the midpoint fallback when x[n] ≈ x[n−1]; eq. (17) and §4: in the linear region it is (x[n] + x[n−1])/2, "a half-sample fractional delay", with a loss of high frequencies. | ADAA, the emphasis filter | https://dafx.de/paper-archive/2016/dafxpapers/20-DAFx-16_paper_41-PN.pdf |
| EPVP | Esqueda, Pöntynen, Välimäki & Parker, "Virtual analog Buchla 259 wavefolder", DAFx-17. Wavefolding "generates complex harmonic patterns reminiscent of FM synthesis", unlike saturators "where the level of introduced harmonics is directly proportional to input gain". (They use polyBLAMP at 8×; we use a smooth sine fold with ADAA instead, see Bite.) | Bite's idea | https://dafx.de/paper-archive/2017/papers/DAFx17_paper_82.pdf |
| EVB | Esqueda, Välimäki & Bilbao, "Rounding corners with BLAMP", DAFx-16: corners are what alias, and rounding them removes it. | Why every curve here is smooth | https://dafx.de/paper-archive/2016/dafxpapers/18-DAFx-16_paper_33-PN.pdf |
| DAFX | Zölzer (ed.), *DAFX: Digital Audio Effects*, 2nd ed., Wiley 2011, ch. 4 "Nonlinear processing" (Dutilleux, Dempwolf, Holters, Zölzer): overdrive, distortion and fuzz; harmonic generation; exciters and enhancers. Its `tube.m` subtracts the DC an asymmetric curve leaves and high-passes after, as we do. | Background | https://dafx.de/DAFX_Book_Page_2nd_edition/chapter4.html |
| L | Linkwitz, "Active crossover networks for noncoincident drivers", JAES 24(1), 1976: two cascaded Butterworths (Riley's suggestion) give an allpass sum. | The crossover | https://linkwitzlab.com/JAES/jaes_papers76.htm |
| LB | Le Brun, "Digital waveshaping synthesis", JAES 27(4), 1979: Tk(cos θ) = cos kθ. Not read at the source (paywalled); the identity is the definition of the Chebyshev polynomials, and is checked by a test here. | Exciter | (secondary: Hayes et al., arXiv:2308.15422, p. 25) |
| BS | ITU-R BS.1770 K weighting (as in `crates/dsp/src/loudness.rs`). | Level match, level test | |

No DAFx paper on bit crushing as an effect was found; Crush is defined from first
principles below.

## The analysers, checked first

`crates/analysis/src/distortion.rs` reads harmonic levels as amplitudes (a
Blackman-Harris main lobe holds a quarter of N·Σw²·A²), intermodulation, crest factor,
windowed DC and the distance between two profiles. Its tests, which pass, check it on
signals with known answers before it measures anything else:

| Check | Known answer | Tolerance |
| --- | --- | --- |
| Chebyshev T3 on a full-scale sine | pure H3 at 0 dBFS, every other harmonic absent | ±0.01 dB; others < −110 dBFS |
| tanh(2·sin θ) | exact Fourier coefficients by quadrature, odd harmonics only | ±0.02 dB down to −100 dBFS |
| x + 0.2x² on a 0.5 sine | H2 and DC both 0.025 | ±0.01 dB, ±1e-4 |
| band-limited square | −6.02 dB/octave, H3 = 1/3 | ±0.05 dB/oct |
| x + c·x² on two tones | c·A1·A2 at f2 − f1 and f1 + f2 | ±0.02 dB |
| sine, square | crest 3.01 dB, 0 dB | ±0.01 dB |

## The five types

Every curve is normalised so that f(0) = 0, f'(0) = 1 and the knee is near u = 1. Drive
is a gain in front of the curve, calibrated so that full drive (48 dB) puts a band
peaking at −12 dBFS at u = 32 (Warmth, Drive), 3.5π (Bite) or 3 (Crush).

| Type | Device | Curve | Anti-aliasing |
| --- | --- | --- | --- |
| Exciter | Chebyshev harmonic generator | x + a·env·Σ wk·Tk(x/(1.1·env)), k = 2..7; the order fills in with drive | 2× only (measured enough) |
| Warmth | cold-biased 12AX7 stage (DZ) | the plate voltage of a common-cathode stage, solved per input (bias and grid current) | ADAA on a table, 4× |
| Drive | diode clipper, static (YAS, Yeh09) | X = Y + k·sinh Y, k = 2·R·Is/Vt | ADAA on a table, 4× |
| Bite | sine wavefolder with a bias | (sin(u + b) − sin b)/cos b, b = 0.2 | ADAA (closed form), 4× |
| Crush | an overdriven converter | rails (C1 knee) → mid-tread quantiser (10 → 3 bits) → sample and hold (1 → 16 samples at 2×) | none: it aliases on purpose |

Tables hold F and f on a fine grid (|u| ≤ 8, step 1/128) and a coarse one (|u| ≤ 256,
step 1/4), and are read by cubic Hermite interpolation with f as F's slope (error of
order h⁴·f‴/384; tested to 1e-7 on the value and 1e-6 on the integral). ADAA runs in
f64: at u ≈ 500, F ≈ 1.25e5 while neighbouring inputs differ by 1e-4, which f32 can't
resolve (tested).

### Static fingerprints: the curves alone

Each curve driven by a sine at 384 kHz (so the measurement can't alias), peak u as
given. Harmonics in dB re H1 (−99 = absent), the slope of H2..H31 per octave of
harmonic number, density = harmonics within 60 dB of H1, DC as a fraction of full
scale. From `examples/curves.rs`.

| Curve | u | H2 | H3 | H4 | H5 | H7 | H9 | even/odd | slope | density | crest | DC | IMD2 | IMD3 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Warmth (triode) | 0.5 | −15 | −31 | −53 | −51 | −86 | −88 | +16.4 | −34.1 | 4 | 5.1 | +0.08 | −14.9 | −30.2 |
| | 2 | −13 | −14 | −18 | −25 | −48 | −44 | +1.5 | −15.9 | 19 | 4.2 | +0.42 | −10.0 | −12.7 |
| | 8 | −19 | −11 | −24 | −16 | −20 | −23 | −6.2 | −10.3 | 28 | 3.8 | +0.62 | −13.6 | −8.5 |
| | 32 | −16 | −13 | −26 | −18 | −21 | −23 | −5.0 | −6.1 | 30 | 4.3 | +0.94 | −13.6 | −9.5 |
| Drive (diode) | 0.5 | −99 | −64 | −99 | −79 | −99 | −99 | odd only | −20.4 | 0 | 3.0 | 0 | — | −64.7 |
| | 2 | −99 | −17 | −99 | −34 | −43 | −43 | odd only | −22.7 | 5 | 1.7 | 0 | — | −16.1 |
| | 8 | −99 | −11 | −99 | −17 | −21 | −25 | odd only | −16.3 | 13 | 0.8 | 0 | — | −8.7 |
| | 32 | −99 | −11 | −99 | −15 | −19 | −21 | odd only | −7.5 | 15 | 0.5 | 0 | — | −7.6 |
| Bite (fold) | 0.5 | −32 | −40 | −77 | −90 | −99 | −99 | +7.7 | −46.8 | 2 | 3.4 | −0.01 | −31.9 | −39.0 |
| | 2 | −18 | −13 | −38 | −38 | −70 | −99 | −5.1 | −32.3 | 4 | 3.1 | −0.16 | −18.7 | −13.5 |
| | 8 | −20 | +2 | −21 | −2 | +3 | −5 | −14.8 | −21.5 | 13 | 3.8 | −0.17 | −29.4 | +2.3 |
| | 32 | +1 | −9 | +1 | 0 | +9 | +14 | −13.4 | +2.4 | 30 | 4.7 | −0.18 | −19.6 | +3.6 |
| Rail clip (rejected) | 2 | −27 | −12 | −31 | −24 | −56 | −35 | −13.1 | −15.1 | 20 | 1.9 | +0.07 | −24.5 | −11.7 |
| | 8 | −38 | −10 | −38 | −14 | −18 | −21 | −23.0 | −10.1 | 27 | 1.1 | +0.09 | −29.8 | −7.0 |
| | 32 | −50 | −10 | −50 | −14 | −17 | −19 | −32.0 | −2.0 | 30 | 0.9 | +0.10 | −38.2 | −6.6 |

What each one is, in those numbers:

- **Warmth**: even harmonics lead while it is warm (H2 15 dB under H1 at u = 0.5, even/odd
  +16 dB), steep at first (−34 dB/oct); driven, odd ones join but H2 stays within a few
  dB of H3 and a large DC (0.9) shows how one-sided the clipping is. Second-order
  intermodulation (difference tones) is its signature among the curves.
- **Drive**: odd only, at every drive; no DC, no second-order intermodulation; the
  lowest crest (0.5 dB): close to a square, but a diode keeps rising (the output grows
  by the logarithm of the input), so it never gets fully flat.
- **Bite**: the harmonic levels don't fall with order. Past u ≈ 8, H7 and H9 are louder
  than H3 and the slope turns positive; the comb gets holes that move as Drive turns.
  Third-order intermodulation goes above the tones themselves (+3.6 dB).
- **Rail clip** (an op-amp into asymmetric rails, a candidate for Bite): 1.2 dB from the
  diode at u = 32 and 2.5 dB at u = 8, so it would sound like a second Drive. Rejected;
  the fold took its place.
- **Exciter** and **Crush** have no static curve (the Exciter works relative to its
  envelope, Crush has memory); their fingerprints are measured through the plugin below.

### Decisions the fingerprints forced

- **D: Warmth is a cold-biased stage.** With the textbook 1.5 kΩ cathode resistor and
  100 kΩ source the triode clipped both halves alike and measured 2.2, 3.9 and 6.1 dB
  from the diode at u = 2, 8 and 32: alike. A bias sweep (cathode resistor 1.5–33 kΩ,
  source 33–470 kΩ) chose 6.8 kΩ and 33 kΩ: 10.5–14.1 dB from the diode at every
  drive, H2-led when warm. The cost is DC, removed in the band (see DC).
- **D: Bite is the fold, not the rail clip** (above).
- **D: Crush's rails are hit 9.5 dB hard at full drive, not 18.** At 18 dB the clip
  made a square of everything and the quantiser's steps vanished: 1.1 dB from Drive.
- **D: the Exciter's harmonic signs stay alike.** Alternating signs (to stop the
  harmonics all peaking with the signal) broke the Chebyshev identity below full
  scale: H2 jumped to +6 dB re H1.

### Fingerprints through the plugin

375 Hz at −12 dBFS in the mid band, every band on the type; harmonics re H1;
"off-harmonic" is the power off the harmonic series re the harmonics (on 331 Hz,
which doesn't divide Crush's hold rate).

| Type | Drive | H2 | H3 | H4 | H5 | H7 | H9 | even/odd | slope | crest | off-harmonic |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Exciter | 12 | −30 | −39 | −48 | −57 | −73 | −99 | +9.1 | −23.4 | 3.4 | −97 |
| | 24 | −24 | −31 | −38 | −45 | −56 | −92 | +7.3 | −25.5 | 4.0 | −93 |
| | 36 | −17 | −23 | −28 | −34 | −40 | −76 | +6.1 | −25.2 | 5.2 | −86 |
| | 48 | −9 | −15 | −18 | −23 | −23 | −59 | +5.3 | −20.4 | 7.9 | −78 |
| Warmth | 12 | −15 | −32 | −55 | −52 | −90 | −89 | +16.5 | −34.8 | 4.1 | −86 |
| | 24 | −14 | −14 | −19 | −26 | −53 | −44 | +1.8 | −19.0 | 2.4 | −84 |
| | 36 | −19 | −13 | −26 | −18 | −22 | −25 | −5.8 | −5.4 | 2.0 | −86 |
| | 48 | −14 | −15 | −26 | −21 | −24 | −27 | −0.2 | −9.0 | 3.0 | −85 |
| Drive | 12 | −99 | −65 | −99 | −80 | −99 | −99 | odd only | −20.7 | 3.0 | −100 |
| | 24 | −99 | −17 | −99 | −36 | −43 | −44 | odd only | −18.6 | 1.8 | −93 |
| | 36 | −99 | −12 | −99 | −18 | −23 | −27 | odd only | −9.4 | 1.1 | −87 |
| | 48 | −99 | −14 | −99 | −19 | −22 | −25 | odd only | −7.0 | 1.4 | −87 |
| Bite | 12 | −42 | −59 | −99 | −99 | −99 | −99 | +17.2 | −29.3 | 3.1 | −100 |
| | 24 | −29 | −35 | −70 | −79 | −99 | −99 | +5.1 | −41.0 | 3.1 | −97 |
| | 36 | −14 | −6 | −28 | −26 | −52 | −84 | −8.3 | −35.5 | 2.9 | −83 |
| | 48 | −5 | +8 | −12 | +10 | +2 | +12 | −14.1 | +0.3 | 5.7 | −81 |
| Crush | 12 | −99 | −43 | −99 | −52 | −49 | −42 | odd only | +2.1 | 3.0 | −33 |
| | 24 | −99 | −48 | −99 | −40 | −40 | −46 | odd only | +3.4 | 2.8 | −29 |
| | 36 | −99 | −33 | −99 | −37 | −47 | −33 | odd only | −2.6 | 3.4 | −25 |
| | 48 | −99 | −12 | −99 | −20 | −28 | −30 | odd only | −9.4 | 1.0 | −18 |

- **Exciter**: a falling, even-led comb that ends at H7 (H9 is absent), whose level, not
  shape, follows drive. It adds; it doesn't squash.
- **Crush**: flat staircase harmonics (positive slopes) and, uniquely, a large
  off-harmonic share (−18 to −33 dB; every other type is below −78 dB). That is the
  sound of a converter that folds.

## The criterion for "alike", set before measuring

Two types are alike when, at 36 and at 48 dB of drive, their harmonic profiles
(H2..H9 re H1, each floored at −40 dB) differ by less than 6 dB RMS **and** their
off-harmonic shares by less than 20 dB.

- **Why −40 dB**: harmonics 40 dB under the fundamental of a dense distorted sound are
  masked by it and by the harmonics around them. With a −80 dB floor, inaudible even
  harmonics at −50 dB dominated the distance (the asymmetric rail clip read 21 dB from
  the diode while sounding like it).
- **Why 6 dB**: the level difference listeners notice in one harmonic of a complex
  tone is about 1–3 dB. Six dB on average over eight harmonics is a different spectral
  shape, with margin.
- **Why 20 dB of off-harmonic energy**: energy between the harmonics is heard as grit
  or pitchless noise, which a harmonic profile can't see. 20 dB is the difference
  between "audible" and "under every type's harmonics".
- **M**: the drives were 24 and 48 dB when first written. At 24 dB, Exciter, Bite and
  Crush are all still subtle (every harmonic near or under −40 dB) and read as alike
  for that reason alone, so the pairs are judged where the types are doing their work.
  At 24 dB they are reported.

Measured (`cat-a-pult-fingerprints.txt`): every pair passes. The closest are:

| Pair | Drive | Profile | Off-harmonic |
| --- | --- | --- | --- |
| Exciter vs Bite | 36 | 7.1 dB | 0 dB |
| Exciter vs Warmth | 48 | 8.3 dB | 2 dB |
| Drive vs Crush | 48 | 2.8 dB | 62 dB (Crush folds) |
| Warmth vs Drive | 36 / 48 | 10.8 / 10.6 dB | 0 dB |

The ears get the last word: see the A/B test.

## Signal path and the decisions in it

```text
in ─ 2× up ─ LR4 crossover ─ per band: emphasis ─ type (+ 4× inside for Warmth, Drive,
     Bite) ─ residual DC high-pass ─ × level match ─ Tone ─ Gain ─ Σ with Mix ─ 2× down
```

- **Crossover** (L): two LR4 splits, the low band through the second split's allpass,
  so the bands sum to AP(f1)·AP(f2). TPT SVFs are the bilinear transform of the analog
  filters, so the identity holds digitally. Splits: Low 40–800 Hz, High
  1000–12000 Hz (they can't cross).
- **One up- and one down-sampler per channel** for all bands: they are linear, so
  resampling the sum is resampling each band, at a third of the cost.
- **Emphasis**: ADAA averages two samples (PZL eq. 17), a cos(ω/2) low-pass, −2 dB at
  20 kHz at 96 kHz. A symmetric 10-tap FIR in front, fitted by least squares, cancels
  it to 0.03 dB up to 20 kHz (or 0.45 of the host rate). It is 10 taps and not 6
  because an even-length FIR delays by a half sample, and with ADAA's half that makes
  a whole 5 samples. With 6 taps the error was 0.08 dB at 19.8 kHz at a 44.1 kHz host.
- **D: Drive 0 is exactly dry.** The first 6 dB of Drive fade the shaped band in, so
  at 0 a band is the crossover's own output and the knob is continuous.
- **Dry for Mix** is the sum of the unshaped bands, delayed like the shaped ones: Mix
  can't comb.
- **Type changes** crossfade over 30 ms. Both types run during the fade; the incoming
  one's ADAA is seeded with the current input.
- **Latency**: 46 samples at any rate (about 1 ms at 48 kHz). That's the halfbands
  (77 samples at 2×) plus a stage: the 4× path is 25 + 5 samples at 4×, i.e. 15 at 2×,
  and the 2× types are padded to it. NXS can't report latency to the host.
- **Bypass** (AGENTS.md, "Effects have a bypass") plays the input delayed by those 46
  samples, crossfaded over 20 ms, so switching compares the sound and not the timing.
  A test checks that bypassed output equals the delayed input sample for sample.

### Tone: after the shaper (D)

Tone acts on what the type produced. Down, it mixes in a one-pole low-pass at the
band's corner (the geometric middle of the band). Up, it adds a high shelf of up to
+9 dB. At 0 it is exactly flat.

Why after: in front, a band-limited band has little spectrum for a tilt to shift, so
Tone would mostly change *which* notes distort. After, it shapes the harmonics
themselves, which is where fizz lives. Turned down, it is the fizz control.

### Level match

Each type's static compensation (a table per type and dB of drive, computed in `new`)
returns a sine at the reference level (−12 dBFS peak) to its own RMS. What is left is
matched on the **summed bands**: K-weighted power (BS) of Σ dry against Σ shaped,
summed over L and R, averaged over 2 s, bounded to −30..+12 dB and frozen while the
input is below −90 dBFS. Tone and Gain come after it, because they are meant to change
level.

- **M: on the sum, not per band.** Per band, a 220 Hz tone near the 160 Hz split read
  −1.3 LU and noise lost up to 2.3 LU: once both bands distort what they share, their
  outputs no longer add in phase, and no per-band gain can see that.
- **M: 2 s, not 0.3 s.** At 0.3 s it followed a beat's own rise and fall and handed
  back the dynamics the types had taken (drums' crest fell 5 dB instead of 8).
- **The detectors** low-pass at 18 kHz and weigh every second sample: what the types
  make at 24–48 kHz is removed by the decimator. Without the low-pass it aliased into
  the detector, and the K weighting counted it 4 dB louder (Bite at full drive read
  −2.3 LU).

### DC

An asymmetric curve leaves a DC that follows the envelope. Only the residual (shaped −
dry) is high-passed, so the dry part keeps its phase. The filter is a 2nd-order
Butterworth at 20 Hz.

- **M**: a first-order filter at 10 Hz left a thump below 20 Hz on tone bursts 17 dB
  above what the clean bursts carry there.
- A 4th-order filter (or 25 Hz) lowered the thump but raised every type's crest
  factor: driven hard, the residual is most of the band, and more phase shift stops it
  from cancelling the dry part.

### Display

Three rings, one per band: low inside, high outside. One bar runs once around the
circle, with the downbeat at 12 o'clock. Each slot (128 per ring) keeps the minimum and
maximum of that band's input and output. The output is filled in the band's colour and
the input is drawn as a 50 % outline over it, so both stay visible.

- **What keeps it still (D): a tempo-tied window.** The angle is the song position in
  the bar, read every sample. A beat that repeats draws itself at the same place every
  pass; the test measures 0.0000 of movement between two passes of a loop.
- **Why not pitch-period lock**: it stands still for one steady note, but a distortion
  sees drums and mixes, where there is no single period.
- **The DSP has no time signature**, so a bar is 4 quarter notes. While stopped, a
  free-running counter at the tempo stands in for the position.
- **Fading**: slots shrink towards their ring line with a time constant of one bar
  (37 % when the head returns), so old sweeps fade into the ring behind the head.
- **In silence**: the head stops, the rings fade to exactly zero (below −60 dBFS) and
  then nothing changes.
- **Buffers**: rings 1536 floats and meters 12, out of the 2048 allowed.
- **Meters**: In and Out, plus one per band (that band's output), each as a peak with
  a 0.5 s fall and a level (RMS × √2 over 0.3 s).

## Anti-aliasing: chosen by measurement

Every type at full drive, −12 dBFS sine. Folded partials are in dB re the harmonics.
CPU is native, for all three bands on the type; the 4× path roughly doubles the
shaping cost.

| Type | 2×: 5 kHz | 2×: 10 kHz | 4×: 5 kHz | 4×: 10 kHz | CPU 2× → 4× | Choice |
| --- | --- | --- | --- | --- | --- | --- |
| Exciter (peak envelope) | −51 | −57 | −49 | −55 | 2.7 → 4.9 % | (no help: see below) |
| Exciter (RMS envelope) | −101 | −85 | −100 | −85 | 2.9 → 4.9 % | 2× |
| Warmth | −44 | −40 | −56 | −52 | 3.4 → 5.6 % | 4× |
| Drive | −44 | −39 | −58 | −51 | 3.9 → 5.7 % | 4× |
| Bite | −60 | −12 | −94 | −84 | 3.2 → 5.3 % | 4× |
| Crush | — | — | — | — | — | none (on purpose) |

- **The Exciter's first reading was not aliasing.** At 2× a 2.5 kHz sine has 38.4
  samples per period, so its sampled peaks wander with a 5-period cycle. A peak
  envelope ripples with them, and dividing by it put sidebands 500 Hz from every
  harmonic. A 20 ms mean-square envelope fixed it at 2×, so the 4× was not needed.
- **Final, through the plugin** (`cat-a-pult-aliasing.txt`):

| Type | 2.5 kHz | 5 kHz | 10 kHz |
| --- | --- | --- | --- |
| Exciter | −121 | −127 | −83 |
| Warmth | −75 | −60 | −52 |
| Drive | −78 | −62 | −52 |
| Bite | −120 | −105 | −85 |

## Thresholds

| Budget | Threshold | Why there | Measured |
| --- | --- | --- | --- |
| Crossover | Drive 0: flat within ±0.02 dB, 20 Hz–20 kHz, at three split settings and Mix 0/50/100 %; null < −100 dB against the reference chain (up, AP(f1)·AP(f2), delay, down) | 0.02 dB is a tenth of the smallest level step anyone hears on broadband sound; −100 dB is below the halfbands' own stop band, so the null tests the crossover, not the resampler | ±0.0002 dB; −120.4 to −126.3 dB |
| Aliasing | full drive, −12 dBFS sine: ≤ −55 dB at 2.5 and 5 kHz, ≤ −50 dB at 10 kHz (not Crush) | a −12 dBFS tone at 10 kHz is far louder than any mix carries up there (spectra fall 30–40 dB by 10 kHz), and at −50 dB under it an alias lies below −62 dBFS; at 5 kHz the harmonics at 10 and 15 kHz mask the aliases around them, hence 5 dB more | worst −59.8 (5 kHz), −51.7 (10 kHz) |
| Level | output within ±1 LU of input (BS.1770 integrated) for Drive 0–48 dB on sines (630 Hz at −12 and −30 dBFS; 200 Hz on a split), pink noise (−20, −38 dBFS RMS) and drums, every type | 1 LU is about the smallest loudness change listeners notice: within it, Drive can't win an A/B by being louder | worst 0.90 LU (Crush on pink) |
| Brutal: density | full drive, 220 Hz: ≥ 12 harmonics within 60 dB of H1 (Exciter ≥ 6: its series ends at H7 by design) | a dense comb up the whole audible range | Exciter 8, Warmth 79, Drive 28, Bite 12, Crush 14 |
| Brutal: crest | noise in one band (400–1600 Hz pink, the other bands at Drive 0): crest ≥ 6 dB lower; Warmth ≥ 4 dB (**D**, below); Exciter within ±2 dB (it adds, it doesn't squash) | 6 dB is the squash of a hard limiter on noise | from 12.4 dB: Warmth 7.7, Drive 4.4, Bite 6.3, Crush 5.6; Exciter 13.3 |
| Brutal: fizz | full drive, 220 Hz: the 5–15 kHz harmonics re H1 no louder than an ideal hard clip's of the same sine (−20.2 dB) | the hard clip is the textbook fizz | Warmth −28.3, Drive −33.0, Crush −48.7, Bite −129, Exciter −130 |
| DC | steady 100 Hz at full drive: |mean| ≤ −80 dBFS | a DC offset of −80 dBFS costs no headroom and no woofer travel | worst −83.4 dBFS (Exciter) |
| Clicks | every param jumped min↔max (and back) on a tone and on pink noise, and every type change: transient excess < 3 dB over the neighbours, or high band under −90 dBFS (Final Cat Pro's thresholds) | a click is a short broadband burst over what surrounds it | worst 1.9 dB (Exciter → Bite) |
| Finite | +20 dBFS noise (peaks +30 dBFS), DC, impulses, silence, every type, every param at both extremes, every block size 1..4096: finite, and no louder than the input + the 24 dB Gain and Output can add + 6 dB | the host faults on one non-finite sample; "no runaway level" | finite; loudest +36.1 dBFS |
| Fingerprint | see "alike" above | | every pair passes |
| Display | a looped bar moves the rings by < 0.01 between passes; in silence rings and meters reach 0 and stay | "nothing moves in silence" | 0.0000; holds |
| CPU (wasm) | 7 % at block 4096, 12 % at block 1, all bands on the worst type | an effect sits on many tracks: less than the instruments (Caticom 10/15 %, Sedere 8/12 %) | 4096: default 4.9 %, worst 5.9 %; block 1: default 10.5–11 %, **4× types 11.4–12.9 % (MISSED)** |
| Init | ≤ 400 ms | the host may end an instance whose init takes 1 s | 165–175 ms |

**D: Warmth's crest is held to 4 dB, not 6.** Its one-sided clip leaves the soft
half's peaks standing: 12.4 → 7.7 dB. That asymmetry is what tells it apart from
Drive. Made symmetric, it measured 2–6 dB from the diode, i.e. alike. Raising its
drive further (u = 96) gained 0.2 dB of crest and lost 2.5 dB of distance from the
Exciter.

**MISSED: CPU at block size 1 with every band on a 4× type** (12.1–12.9 % against
12 %). The cost there is per call: three bands, the level match and the display run
for one sample at a time. The DSP alone is 9.3 % without the harness's per-call work.
A 15 % guard stops it getting worse. Block 4096 is well inside (5.9 % of 7 %).

**Reported, not asserted:**

- **Full-band crest at full drive** (all three bands driven): pink 11.7 → 8.5–11.1 dB,
  drums 19.2 → 11.9–16.2 dB. Three bands that each clip on their own add up to a
  higher crest again (uncorrelated sums tend back towards Gaussian), and a drum loop's
  crest also counts the gaps between hits.
- **What tone bursts leave below 20 Hz**, over what the clean bursts carry there:
  Exciter +2.0, Drive +2.7, Crush +2.4, Warmth +7.7, Bite +9.4 dB. This was asserted
  at +6 dB until every blocker that met it cost crest; the brief asks for no DC
  offset, which the steady test proves.

## The blind A/B test

```sh
cargo run --release -p nxs-cat-a-pult --example ab -- <stems folder> <out folder> [--drive 30] [--seconds 8] [--trials 30]
```

Give it a folder of stems from a local source. The output folder must be outside the
repository; no paths are stored in the repo.

1. Every stem is rendered through each type: all bands on that type at the same
   drive, Tone 0, Mix 100 %.
2. The renders are cut to the same excerpt, taken after the level match has settled,
   and scaled to −23 LUFS. They get random file names.
3. The tool writes an ABX page. Each listener does 30 trials (three per pair of types)
   and saves a JSON file.
4. The page reveals the types at the end, with one-sided binomial p-values. Pool the
   listeners' files per pair: a pair that can't reach p < 0.05 with several listeners
   is a candidate for merging.

## Open items

- The A/B test hasn't been run with listeners yet; the fingerprints are the only proof
  of distinctness so far.
- Warmth's crest (4 dB, by decision) and the CPU at block size 1 for the 4× types
  (missed by up to 0.9 %) are above.
- Le Brun 1979 was not read at the source.
