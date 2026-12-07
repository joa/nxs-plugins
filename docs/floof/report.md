# Floof: results

Every §14 measurement in `design.md`, with its number. The tests print to
`target/budgets/floof-*.txt` (`make test` shows them). Misses are **bold**, and
`design.md` §17 explains each one. No threshold was changed.

Measured on the development machine, 2026-12-07, at 48 kHz (N = 2048, R = 512,
latency 2560), with Shatter's copies up to 2 semitones (chosen by ear, see
"Listening" below).

## Arithmetic and the STFT

| # | Threshold | Measured | Test |
|---|---|---|---|
| U1 | real FFT vs f64 DFT ≤ 1e-6 | 1.3e-7 – 1.4e-7 | `nxs-dsp` rfft |
| U2 | Σw² = 1.5 ± 1e-9; impulse ≤ 1e-6 | 1.5 exactly (f32 window 1.49999991–1.50000009); 2.4e-7 | `nxs-dsp` stft |
| P1a | every stage ≤ −80 dB | worst −127.1 dB (measure), over 153 750 stage runs (every frame of every signal and setting); 0 decision flips | `tests/kernels.rs` |
| P1b | ≤ −80 dB re RMS | null −137.9, Transients Smear −137.9; **Blur max −37.2** (magnitudes −140.9) | `tests/kernels.rs` |
| P1c | ≤ 0.01 cent; atan2 ≤ 1e-5 rad | 0.00015 cent (Smear max, 110 Hz); atan2 5.1e-7 rad | `tests/kernels.rs`, `nxs-dsp` phase |

## Null, Bypass, determinism

| # | Threshold | Measured |
|---|---|---|
| N | ≤ −100 dB, peak ≤ −90 dBFS | worst −138.4 dB, peak −135.0 dBFS, over the 14 corpus signals |
| B | bit-exact; clicks ≤ 3 dB | bit-exact (native and packed); clicks 2.55 dB (pad), 0.08 dB (noise) |
| D | bit-exact | `reset()` and random block sizes, native and packed (1, 100, 128, 4096, random) |
| S3 | bit-exact | same seed, same output, any block size |

## Stability and denormals

| # | Threshold | Measured |
|---|---|---|
| R1 | peak ≤ +6 dB | +3.27 dB (Gaussian noise); **+8.12 dB with uniform noise** |
| R2 | < −120 dBFS by 62 s; 0 by 122 s | 57.0 s; exactly zero at 85.7 s |
| R3 | ≤ 1.1× fresh silence | **10 s 1.46×, 30 s 1.46×** (the tail still sounds); 90 s 1.02×. Subnormal values in the state: 0 at every frame, for four settings |

## Freeze

| # | Threshold | Measured |
|---|---|---|
| F1 | ±1 cent over 60 s | ±0.0039 cent (110 Hz), ±0.0001 (440), ±0.0000 (1760) |
| F2 | ≤ 0.2 dB p-p | 0.065 dB (110 Hz), 0.0005, 0.0000 |
| F3 | ≤ −60 dBc | **−56.9 dBc at 110 Hz**; −138.3 (440), −148.3 (1760) |
| F4 | autocorrelation ≤ 0.3 | 0.219 |
| F5 | ≤ +1 dB | −0.00 dB |
| F6 | reported | two sines 1 Hz apart freeze into one steady partial at 440.50 Hz, AM 0.00 dB |
| F7 | leak ≤ −60 dB | −94.2 dB (660 Hz), −95.8 dB (noise); F1–F3 hold through it |

## Smear, Shatter, transients, level

| # | Threshold | Measured |
|---|---|---|
| T | Keep ≤ −30, Smear ≤ −10 dB | above 8 kHz: Keep −38.0, Smear −19.9. Full band: **Keep −11.1**, Smear −15.7 |
| S1 | strictly rises | **sine chord** flat at 25 %, dips at 75 % (4.06e-10, 4.06e-10, 4.62e-10, 4.25e-10, 5.63e-10); **pad falls at 75 → 100 %** (1.22e-7 → 7.70e-8); **piano peaks at 25 %** and ends at 0.76 × dry (1.72e-4, 1.78e-4, 1.75e-4, 1.57e-4, 1.31e-4) |
| S2 | ≤ 0.5 × noise | piano at 100 %: 0.0002 × noise |
| L | ±1.5 LU | melody −0.93, piano −0.81, **pluck −1.60** (at 30 s) |
| Pr | span ≤ 2 LU | piano 0.68, pluck 0.40, pad 0.74 |
| Z | clicks ≤ 3 dB; hop line ≤ −50 dBc | sweeps: Smear 1.32, Tilt 1.28, Blur 1.13, Shatter 0.43, Mix 1.00; legato 1.09; hop line −126.2 dBc |

## Stereo

| # | Threshold | Measured |
|---|---|---|
| W1 | ≤ −60 dB | −590.9 dB or less (Freeze, Smear 30 s, Shatter 50 %) |
| W2 | ≤ −60 dB | −140.6 dB or less |
| W3 | ±0.1 (noise), ±0.15 (stem) | noise: 0.057 worst (Freeze −0.053 vs dry +0.004); wide synth: 0.143 |
| W4 | ≤ dry + 1.5 dB | **Freeze +4.33 dB** (500 Hz), **Shatter 50 % +1.61**; Smear 30 s +1.39, Smear 4 s +1.21 |

## CPU and memory (wasm in Node's V8, Freeze + Smear 30 s + Shatter 100 %)

| # | Threshold | Measured |
|---|---|---|
| C | 4 % at block 4096 | 2.65 % |
| C | 8 % at block 1 | 6.04 % |
| C | worst call at 128 ≤ 15 %, ≤ 2× average | per call kind: 4.6 %, 1.70× (81, 54, 123, 31 µs). **The single slowest call: 1.9–4.5× the average** from run to run (137–325 µs, at most 12 % of the block); 99th percentile 1.8× |
| C | block 1, reported | largest job 111 µs (synthesis); worst 128 calls 435 µs (16.3 % of their duration) |
| C | init ≤ 200 ms; memory ≤ 8 MiB | 0.3 ms; 1.00 MiB at 48 kHz (2.75 MiB at 192 kHz) |

## Observations

- **The frozen vocal** (listening pair 1) has a periodic line at the hop rate in its
  power envelope: −43.5 dB re the envelope's mean, about 0.03 dB of AM, far below
  F2's 0.2 dB. Random phase on the same magnitudes reads −38 dB, spread over all
  modulation rates.
- **Live/synthesised flips** between the fast and the reference arithmetic, end to
  end: 4 754 at the null settings (bins at the decision's edge, where both outputs
  are the input) and 455 913 at Blur max (whose magnitudes still agree to −140 dB).

## Corpus

- **Synthetic** (committed generators): sines on and off a bin centre, two sines 1 Hz
  apart, a minor third, a chirp, an impulse, a click train, white and Gaussian noise,
  silence, an 8-note melody, a harmonic pad, a hard-left sine, an anti-phase sine,
  and decorrelated noise.
- **Local excerpts:** six 10-second excerpts from finished tracks in a local
  collection, picked by `tools/floof/stems.py` by keyword and measured features:
  piano chords, a plucked melody, a held vocal, a pad, a drum loop, and a wide
  stereo synth (dry correlation −0.24). They are excerpts from finished mixes, not
  true stems, and nobody has listened to them: that the named part dominates each
  one is the picker's guess from its features, not a verified fact. They never enter
  the repo, and `tests/stems.rs` skips without them.

## Listening (§15)

Three blind pairs, about 4 s each, loudness-matched, in a seeded A/B order:

1. A held vocal, frozen: **the measured phases** preferred over random phase.
2. Drums and a plucked melody, smeared: **Transients: Keep** preferred over Smear.
3. Piano chords at Shatter 100 %: **copies up to 2 semitones** preferred over 5. The
   plugin now uses 2, and every number above was measured with it.

## Not yet done

- C in Audiotool Studio: the CPU meter, no dropouts, and an impulse to measure the
  2560-sample latency.
