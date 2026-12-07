# Floof: a spectral smear and freeze

> **Status: approved 2026-12-07** (decisions in §16). Every threshold in §14 was set
> here before anything was measured. A threshold that is missed stays in the report
> with its number; none is loosened.

Floof is an effect for the melodic, melting side of electronic music. A melody smears
into a chord. A sound freezes into a pad. A tail shatters into metallic shimmer. The cat
is Floof: a cat so fluffy that its fur dissolves at the edges into soft strands of
light, the way a note dissolves into its smear.

The brief asks for depth, not width. Floof has four effects (Freeze, Smear, Blur and
Shatter), a transient choice, Mix, Output and Bypass. It has no LFO and no extras.

## 1. Sources

Each decision below names the source it rests on. A source is marked **read** when its
text was opened for this design (2026-12-07), with the passage that was checked. It is
marked **recalled** when it could not be opened (paywalled, or the host refused). A
recalled source is never the only support for a decision.

| Key | Source | Status | Checked passage |
|---|---|---|---|
| JOS | J. O. Smith III, *Spectral Audio Signal Processing* (W3K, 2011; online at ccrma.stanford.edu/~jos/sasp) | read | "Choice of WOLA Window": with the same analysis and synthesis window, the condition is Σₘ w²(n − mR) = constant ("power complementary"). "Weighted Overlap-Add": a synthesis window would "pinch off" the ringing of a *linear* filter, so plain FFT convolution leaves it out; WOLA's synthesis window is for "artifacts caused by nonlinear spectral modifications". "Example 2: Time Domain Aliasing": a spectral product is circular convolution, so it aliases in time without enough zero padding. "Simple Sufficient Condition for Peak Resolution": the window must span at least K periods of the difference frequency, with K = 4 for Hann (main lobe 4 bins wide). Hann page: first side lobe −31.5 dB. |
| Harris | F. J. Harris, "On the use of windows for harmonic analysis with the DFT", *Proc. IEEE* 66(1), 1978 | read (scan) | §G, "Minimum Resolution Bandwidth": "it is the 6.0-dB bandwidth which defines the resolution of the windowed DFT". The Hann row of Table I is unreadable in the scan, so the Hann 6-dB bandwidth was **computed** instead: 2.000 bins (3-dB: 1.441). |
| LD97 | J. Laroche, M. Dolson, "Phase-vocoder: about this phasiness business", IEEE WASPAA 1997 | read | §3.3: a peak is "a channel whose amplitude is larger than its 4 nearest neighbors". Regions of influence end midway between peaks, or "the channel of lowest amplitude between the two peaks". Identity locking, eq. (8): a bin's synthesis phase is the peak's synthesis phase plus the analysis phase difference to the peak. Phasiness comes from the loss of "vertical phase-coherence" between channels. §3.2 credits Puckette [4] with the first ("loose") locking. |
| LD99 | J. Laroche, M. Dolson, "Improved phase vocoder time-scale modification of audio", *IEEE TSAP* 7(3), 1999 | recalled (host returned 500) | The journal version of LD97's locking. LD97 is cited for the details. |
| LD99b | J. Laroche, M. Dolson, "New phase-vocoder techniques for pitch-shifting, harmonizing and other exotic effects", WASPAA 1999 | recalled | Moves a whole peak region by Δ bins, with a phase rotation per hop. Used for Shatter (§8). The measurements in §14 check it on its own. |
| Puckette | M. Puckette, "Phase-locked vocoder", IEEE WASPAA 1995 | recalled (the host's certificate was refused); its content is confirmed by LD97 §3.2 | |
| Röbel | A. Röbel, "A new approach to transient processing in the phase vocoder", DAFx-03 | read | Detection works per spectral peak, not per broad band: a band-wide reset "will almost certainly destroy the phase coherence of stationary partials" in polyphonic signals. At a transient, the phases of the transient's bins are reinitialised to the analysis phases, which "exactly reproduces the attack transient", and the reset of all its partials is synchronised. |
| Bello | J. P. Bello et al., "A tutorial on onset detection in music signals", *IEEE TSAP* 13(5), 2005 | read | Spectral difference (rectified magnitude increase) and phase deviation. Phase deviation does well on pitched sounds; the spectral difference "sits in the middle", and does better than phase deviation on percussive sounds and complex mixtures. Moving-median adaptive threshold (eq. 21). |
| Portnoff, Dolson86, A&R, G&L | Portnoff 1976 (*IEEE TASSP* 24(3)); Dolson, "The phase vocoder: a tutorial", *CMJ* 10(4), 1986; Allen & Rabiner 1977 (*Proc. IEEE* 65(11)); Griffin & Lim 1984 (*IEEE TASSP* 32(2)) | recalled (no readable copy) | Background only. The FFT phase vocoder, instantaneous frequency from phase differences, OLA/WOLA reconstruction, and the least-squares synthesis Σ w·IFFT / Σ w². Every claim taken from them is also in JOS or LD97, or is proven numerically in a test. |
| Masking | Wikipedia "Auditory masking", citing B. C. J. Moore, *Cochlear Hearing Loss*, 1998 | read (secondary) | "Onset attenuation lasting approximately 20 ms and the offset attenuation lasting approximately 100 ms", used here as the rough span pre-masking can hide. |
| Wasm | WebAssembly Core Specification, Numerics | read | Float arithmetic "follows the IEEE 754 standard" with round-to-nearest-even. That there is no flush-to-zero mode comes from the skill's `dsp-performance.md`, not from the spec text read. |

## 2. The numbers, and the FFT size

The window is periodic Hann, and so is the synthesis window. The hop is R = N/4.

**What a bin can resolve.** Harris's criterion: two equal partials resolve when they
are farther apart than the 6-dB bandwidth (2.00 bins for Hann). JOS's sufficient
condition: one main-lobe width (4 bins), where each lobe stands clean and its phase
can be locked on its own (§5). The tables give the lowest note whose interval still
resolves, for both criteria.

| | 2048 @ 44.1k | 2048 @ 48k | 4096 @ 44.1k | 4096 @ 48k |
|---|---|---|---|---|
| bin width | 21.5 Hz | 23.4 Hz | 10.8 Hz | 11.7 Hz |
| frame length | 46.4 ms | 42.7 ms | 92.9 ms | 85.3 ms |
| hop R = N/4 | 512: 11.6 ms (86 Hz) | 512: 10.7 ms (93.75 Hz) | 1024: 23.2 ms | 1024: 21.3 ms |
| **latency N + R** (§10) | 2560: **58.0 ms** | 2560: **53.3 ms** | 5120: **116 ms** | 5120: **107 ms** |
| pre-echo span (one frame) | ≤ 46 ms | ≤ 43 ms | ≤ 93 ms | ≤ 85 ms |
| harmonics resolve above f0 (2 bins / 4 bins) | F1 / F2 | F♯1 / F♯2 | F0 / F1 | F♯0 / F♯1 |
| minor second (1 st) resolves above (2 / 4 bins) | F♯5 / F♯6 | G5 / G6 | F♯4 / F♯5 | G4 / G5 |
| minor third (3 st) | A♯3 / A♯4 | B3 / B4 | A♯2 / A♯3 | B2 / B3 |
| major third (4 st) | E3 / E4 | F♯3 / F♯4 | E2 / E3 | F♯2 / F♯3 |

(Arithmetic: bin = fs/N. A note resolves when c·bin ≤ f·(2^(s/12) − 1), for c = 2 or
4 bins and s semitones. The Hann bandwidth was found by evaluating the window's
transform on a fine grid.)

**Recommendation: N = 2048 at 44.1 and 48 kHz.** This is your call. The arguments:

- **Latency is paid in full.** The contract has no way to report latency, so Audiotool
  can't compensate it. Floof's wet and dry paths both arrive late by the latency:
  53 ms at 2048, 107 ms at 4096. Mix doesn't help, because the dry path is delayed too,
  so that the two don't comb. 53 ms is a sixteenth note at 70 BPM; producers can nudge
  the track. 107 ms is a sixteenth at 140 BPM, and it reads as an obvious mistake.
- **Pre-echo.** A changed frame spreads over its whole window. Pre-masking covers about
  20 ms. At 2048 the worst case is 43 ms, half of it under the window's first half. At
  4096 it is 85 ms, which can't be hidden.
- **What 4096 buys.** It resolves low clusters: a minor third down to B2 instead of B3.
  For Floof, an unresolved pair shares a main lobe. Frozen, it becomes one steady
  partial instead of a beating pair (§6, and an accepted failure in §11). On a smeared
  low chord it makes the bass smoother, not wrong.
- **Harmonics resolve at 2048** for every f0 above F♯1 (47 Hz), and above F♯2 with clean
  lobes. That covers the instruments in the brief.

**Other rates.** N scales with the rate, so the time grid stays at about 10.7 ms: 4096
at 88.2/96 kHz and 8192 at 176.4/192 kHz. Every number in the 2048 columns then holds
as it is. Memory at 8192 is about 1.5 MB.

## 3. Window, overlap and the COLA proof

- **Weighted overlap-add (JOS).** Analysis and synthesis both use periodic Hann
  w(n) = ½ − ½cos(2πn/N). The product is Hann², and Σₘ w²(n − mR) at R = N/4 is
  exactly **3/2** for every n. Computed numerically for N = 2048 and 4096, it lies
  between 1.4999999999999996 and 1.5000000000000007. The output gain is **2/3**.
- **Why a synthesis window at all.** Every Floof modification is a nonlinear,
  time-varying gain or phase per bin: exactly the case where JOS says WOLA's synthesis
  window helps. It tapers the time aliasing that per-bin changes cause (a product in
  frequency is circular convolution in time), so wrapped energy can't land as a click at
  the frame edge. Hann² instead of Hann alone also halves how far a change spreads.
- **Why 75 % overlap.** It is the smallest overlap at which Hann² is COLA. The
  instantaneous-frequency estimate stays unambiguous: at R = N/4 a phase increment
  is unambiguous within ±2 bins of the bin centre, which is exactly Hann's main lobe.
  (LD97 shows locking can make 50 % usable. With Hann² it would not reconstruct, so
  that saving doesn't apply here.)
- **The tests** (`crates/dsp`, before any effect): (a) compute Σ w² over a hop and
  *derive* the gain from it; the code uses the derived constant, never a typed 2/3.
  (b) Pass an impulse at each of the 2048 positions in a frame through an unmodified
  STFT; the output is the delayed impulse within 1e-6.

## 4. One wet spectrum per bin

Each frame, for each channel c and bin k, there is the analysis spectrum X_c[k], and the
effect chain computes a **target magnitude** T_c[k]. The output bin is one of two kinds:

Whether a bin is live is decided by **provenance**: how much of the target's power is
this frame's own input in this bin. Each stage carries that share along:

```text
   live power  P_live[k] = (1 − x)·(1 − a)·min(|X_ref|², B_ref²)
                 x = freeze crossfade (0…1), a = Shatter, B = Blur's output
                 (a Smear hold or a Shatter copy adds to T² but never to P_live)

        live?  P_live[k] ≥ ½·T_ref[k]²   (the input owns most of the target here)
          │
   yes ───┴──► Y_c = X_c · T_c/|X_c|        keeps the analysis phase: the bin passes
   no  ──────► Y_c = T_c · e^{jΨ_c[k]}      synthesised phase (§5): tails, freeze, Shatter
```

- **Fully frozen sound can't take on the input's phase.** At x = 1, P_live = 0, so new
  input played over a frozen pad can't stamp its phase onto the pad. Its energy isn't
  in the wet at all (§6), which is what §14 F7 tests. A Shatter copy that lands on
  another partial's bin raises T² there without raising P_live. Where copies dominate,
  that bin is synthesised and stays a shifted partial.
- **Null by construction.** With every effect at zero (Smear 0 means g = 0, no hold;
  Blur 0 is an identity; Shatter 0; the trim is exactly 0 dB), T = |X| and
  P_live = T². Every bin is live with gain 1, so Y = X, and WOLA is an identity (§3).
  The plugin never takes a separate path for the null.
- **Blur's attack can pull a bin below |X|.** The bin stays live and is only scaled.
  **Freeze** replaces the source spectrum, so at full freeze no bin is live. At
  **Shatter** 100 %, nothing of the original bin is left (§8). The **Smear** option of
  the transient choice is the chain applied to everything (§9).
- **The reference channel** is the louder one in each bin: |L| ≥ |R| picks L. Both
  channels make the same live/synthesised decision (§10).
- **Guards.** If |X| < 1e-12 the bin is synthesised (no division by a tiny |X|). DC and
  Nyquist bins are real: they keep their sign and never get a synthesised phase.

## 5. The phase scheme

**Instantaneous frequency** (Portnoff and Dolson86, recalled; JOS, read): per bin and
channel,
ω[k] = 2πk/N + princarg(φ_t[k] − φ_{t−1}[k] − 2πkR/N) / R, in radians per sample.
princarg wraps to (−π, π].

**What each bin stores** (per bin, shared by both channels unless noted):

| State | Meaning | Refreshed when |
|---|---|---|
| ω[k] | the frequency to advance at | the bin is live, from the louder channel; at a freeze capture, the circular mean of the capture frames' phase increments |
| Δ[k] | phase offset to the bin's own region peak, φ[k] − φ[p(k)] | with ω |
| δ_c[k] | channel c's phase minus the reference channel's (0 for the louder one) | with ω |
| Φ[k] | the output phase used last frame (of the reference) | every frame |

**Synthesised bins.** Each frame, peaks are found on the target power T_L² + T_R²: a
bin larger than its 4 nearest neighbours (LD97). Each region runs to the lowest bin
between two peaks (LD97's second choice; it follows the spectrum's own valleys). Then:

1. A synthesised peak p advances: Ψ[p] = princarg(Φ[p] + R·ω[p]).
   A live peak keeps its analysis phase.
2. Every synthesised bin k in p's region is locked: Ψ[k] = Ψ[p] + Δ[k] − Δ[p], LD97's
   identity locking with stored offsets in place of a current analysis frame.
3. Each channel gets Ψ_c[k] = Ψ[k] + δ_c[k].

**Why stored offsets work.** For a steady sinusoid, the phase relations across its main
lobe are the same in every frame. Offsets stored when the bin was last live are
therefore still correct while it is held. That is what keeps a frozen or held partial a
clean sinusoid instead of four main-lobe bins beating against each other (phasiness).

**No drift over minutes.** Ψ is wrapped every frame, and ω is fixed while a bin is
held. In f32, R·ω for 440 Hz is off by about 6e-8 relative, far below a cent. §14 F1
measures a frozen sine over 60 s.

**Seams.** A bin moves from live to synthesised continuously, because Φ is its last
output phase. From synthesised back to live it jumps to the analysis phase. That
happens when the input becomes louder than the held energy, usually a new note. §14 Z
measures clicks on legato melodies under Smear.

## 6. Freeze

- **Capture from the past, with no wait.** Floof keeps the last 12 frames of
  magnitudes (128 ms), per channel, with their onset flags. When Freeze turns on, the
  frozen magnitude per bin is the power mean of the newest **6 frames that carry no
  transient flag** (§9). If fewer than 2 such frames exist, it uses all 12. ω is the circular mean of the clean frames' phase increments (§5); Δ and δ
  come from the newest clean frame. A transient just before the press is left out of
  the capture instead of being frozen as a burst of noise.
- **Crossfade in and out over 150 ms.** The source power is
  (1 − x)·|X|² + x·F², with x ramping per frame. Turning Freeze off ramps back.
- **Phase: advance at the measured frequency, with locking (not random phase).**
  - A random phase per frame turns every partial into a band of noise as wide as the
    hop rate (±94 Hz). A frozen 440 Hz sine would wander by hundreds of cents, so the
    held note loses its pitch. That fails §14 F1 by design.
  - A random phase per frame also has a weak point that is easy to miss: incoherent
    Hann² frames add to constant *power*. So random phase would *not* show
    amplitude modulation (AM) at the hop rate, and AM isn't the argument against it.
  - Measured-frequency advance keeps partials as partials, with no hop-rate line: the
    frames stay consistent.
  - **Its risk is repetition.** Frozen noise turns into a dense set of fixed sinusoids.
    At exact bin centres that would repeat every N samples (a 23 Hz buzz). The
    *measured* frequencies of noise bins scatter by up to ±2 bins, so the sum doesn't
    repeat. §14 F4 measures it with an autocorrelation.
  - This choice goes to a listening pair (§15): freezing a held vocal and a pad, the
    measured scheme against random phase.

## 7. Smear, Tilt, Blur and the level

**Blur** comes first: a one-pole on power per bin, with attack = release = the Blur
time (0–2 s). At 0 it is an identity.

**Smear** is a *decaying maximum* per bin and channel:

```text
H[k] ← max( S[k], g[k]·H[k] )        S = the blurred source magnitude
g[k] = 10^(−3·R / (fs·T60[k]))       per-frame gain for a 60 dB fall in T60[k]
```

- **A melody becomes a chord.** Each note's partials ring on at their own level and
  fall away over T60, while new notes enter instantly. This is not a leaky sum, so it
  doesn't blur attacks; that is Blur's job.
- **Stable by construction.** H never exceeds the largest S seen in that bin, and g < 1
  always: T60 is capped at 30 s, and sync lengths are capped at the same 30 s. No input
  can build up energy.
- **Smear 0 means g = 0**: no hold, H = S. The lower clamp below applies only for
  Smear > 0.
- **Tilt is the damping.** It sets the decay time across frequency, around 1 kHz:
  T60[k] = T60 · (f/1 kHz)^(tilt·0.75), clamped to [0.05 s, 30 s]. At −100 %, 8 kHz
  rings for 0.21× the time and 125 Hz for 4.8×: tails darken as they fall. At +100 %,
  highs ring longer. A separate Damping control would be a second per-bin decay-time
  factor, the same mechanism under another name. So the proposal merges the two, with
  Tilt's default at −30 % (dark tails) (**your decision**, §16).
- **Sync.** Smear's time is a note length at the song tempo, from the shared
  `DIVISIONS`: the packer gains `"choices": "divisions"`, and `nxs` exposes the helper
  that the envelope already uses internally (`note_seconds(index, host)`). No list is
  copied.

**The level.** A chord is louder than a note, so Smear raises the loudness unless
something compensates.
- Floof reuses `LevelMatch`'s tracker: τ = 2 s, down at 240 dB/s, up at 6 dB/s, a −60 dB
  gate, the constants from Nine Lives' lab. It is fed per frame with **K-weighted
  spectral powers**: Σ|K(f_k)|²·S² before Smear and Σ|K(f_k)|²·H² after it, using a
  per-bin K-weighting table built in `new`.
- The trim only reduces, by at most 12 dB, and applies to H. Freeze and Shatter don't
  enter it, so it compensates Smear and nothing else. While the input is silent the
  trim holds, so tails ring out at their own level.

## 8. Shatter

- **The unit is a peak region, not a bin.** Moving single bins tears a sinusoid's main
  lobe apart into noise. Moving a whole region (peak plus lobe) keeps it a sinusoid at a
  new frequency: a metallic, inharmonic partial. This is shimmer.
- **Shuffle and spread.** Each region (after Smear) is split into the original and
  **K = 3 copies**:
  - Each copy's destination is a seeded offset dⱼ ∈ [−D, +D] semitones, with
    D = Shatter · D_max and D_max = 2 semitones (a design constant, chosen over 5
    by a listening pair, §15). The offset becomes an integer bin shift
    Δb = round(f_p·(2^(d/12) − 1)/bin).
  - The original keeps (1 − a) of the power and each copy gets a/K, where a = Shatter.
    At 100 % the original is gone.
  - **Collisions add in power, not amplitude.** Copies and originals accumulate |·|² in
    a destination buffer. Each bin's magnitude is the root of that sum, and its phase
    comes from the largest contributor. A copy whose shift rounds to 0 bins goes back
    into the original. Shatter therefore keeps each frame's total power exactly.
    (Adding amplitudes coherently would reach √(1−a) + √(3a) = 2, +6 dB, at a = 0.75.)
  - A copy's phase is the region's phase plus a rotation that advances 2π·Δb·R/N per
    hop (LD99b, recalled). This is the phase a rigid shift by Δb bins needs to stay
    coherent across frames. Here R/N = ¼, so it advances by Δb·π/2.
- **Why flatness can rise.** A pure permutation leaves the set of magnitudes unchanged,
  so its spectral flatness hardly moves. Copies spread one partial into four. More
  amount means more copies' power and more spread distance, so flatness rises with the
  amount. §14 S1 tests that it rises at every step.
- **Seeded and repeatable.** Offsets come from a hash of (fixed seed, peak bin, copy).
  The same input gives the same output, bit for bit. A peak that moves to another bin
  (vibrato) draws new offsets, so it glitters. That is accepted as part of the sound.
- **Time aliasing.** An integer-bin shift is a modulation by an exact harmonic of the
  frame. The shifted lobe is the same windowed sinusoid, so the shift itself doesn't
  wrap. Copies that land on each other sum like any other per-bin change, and the
  synthesis window tapers the result (§3). §14 T measures pre-echo with Shatter at full.

## 9. Transients

**Detection** is the rectified spectral difference (Bello), which does better than phase
deviation on percussion and mixtures, the material where the choice matters:
- Frame flux = Σ_k max(0, |X_ref|² − |X_ref,prev|²) on the reference spectrum.
- An onset is a flux above the moving median of the last 8 frames × 1.5 plus a floor
  (Bello eq. 21, causal).
- In an onset frame, a bin is flagged when its power rose by 6 dB or more. The flag is
  per bin, following Röbel: a broad-band flag would break the held partials passing
  through. It holds for 4 frames (N/R), every frame whose window contains the onset.

**The choice** is a param:
- **Keep** (proposed default): flagged bins pass. T = |X| with the analysis phase,
  which is Röbel's reinitialisation and here comes for free, since live bins keep
  their phase (§4). Flagged energy is never written into Blur, Smear or the freeze
  history. Drums stay crisp while the pad behind them melts, and a kick doesn't leave
  a hiss of smeared tails.
- **Smear**: no exceptions. Hits melt into the wash, on purpose.

A third option, **Reset** (an onset clears the held tails), was dropped before
measuring. On a drum and melody bus, every kick would cut the chord, which is the
opposite of the plugin's idea. If the corpus disagrees, it comes back for your decision.

The default was provisional until two things were in: the pre-echo measurements on
the corpus (§14 T), and one listening pair on the drum loop and the plucked melody (§15).
Both are in, and the default is **Keep**.

## 10. Stereo, latency and the real-time plan

**Stereo: magnitudes per channel, one phase, stored channel offsets.**
- Each channel keeps its own target T_c, from its own blur, hold and capture. The level
  difference between channels stays as the input had it.
- One phase Ψ is synthesised per bin (§5), and each channel adds its stored offset δ_c.
  The phase difference between channels is therefore the input's, from when the bin was
  last live.
- **Why not phase from the mid.** Mid cancels in anti-phase material, and its phase is
  then noise. Taking the louder channel per bin never cancels.
- **Why not M/S processing.** Tails of M and S with independent phases leak a hard-left
  source into the right channel.
- **What it accepts.** A frozen wide sound keeps the phase differences of its capture
  frame. Its mono fold-down is the input's mono at that moment, held: static notches
  instead of moving ones. §14 W measures it.

**Latency: N + R** (2560 samples at 48 kHz, 53.3 ms). Spreading a frame's work over the
following hop costs one extra hop. The dry path (Mix and Bypass) uses a delay line of
the same length.

**Scheduling: jobs by sample count.** A frame's work is split into 8 jobs. Job j runs
when the hop counter passes j·R/8, every 64 samples at R = 512:

| Job | Work |
|---|---|
| 1 | windowing and forward real FFT, L |
| 2 | windowing and forward real FFT, R |
| 3 | magnitudes, phases, ω, both channels |
| 4 | onsets, freeze history, Blur, Smear |
| 5 | peaks, regions, Shatter, the display bands |
| 6 | phase synthesis, polar to rectangular |
| 7 | inverse FFT and windowed overlap-add, L |
| 8 | the same for R |

- The counter runs across calls, so a block of 1 and a block of 4096 run the same jobs
  at the same samples. The output is bit-identical for any block size (§14 D).
- A block of 1 sample does at most one job. A block of 4096 does every job of 8 frames,
  which is inherent to its length.
- **"Worst-case block"** means the most expensive host call at block 128 and at block
  4096, as a share of that block's duration. At block 1, a single call isn't a
  meaningful window (the host judges 500 ms windows), so the largest job is reported in
  µs, along with the worst sum over 128 consecutive calls.
- The real FFT is a complex FFT of N/2 plus a split, iterative radix-2. Twiddles,
  bit-reversal and windows are tables built in `new`. Butterflies run four at a time in
  `nxs_dsp::simd::F4` on separate re/im arrays. atan2, sin and cos are scalar (F4 has
  no compare or select), using cheap approximations checked against `libm` in tests.

**Params, smoothing, zipper.**
- Params are read once per frame, at job 4, and smoothed per frame with a one-pole at
  about 50 ms.
- The 4× overlap also interpolates each change across 4 frames. Smear time, Tilt, Blur
  and Shatter therefore never step at the frame rate.
- Mix, Output and Bypass are smoothed per sample (`Smoothed`, ~20 ms).

**Denormals.**
- Every recursive state is flushed below 1e-10 relative to full-scale magnitude
  (−200 dB): Blur, H, the freeze crossfade, the level tracker and the smoothers. A 30 s
  tail from −6 dBFS reaches it after about 3.3 × T60.
- The overlap-add buffer is flushed when it is written as f32.
- A test times silent blocks 10, 30 and 90 s into a 30-second tail (§14 R3).

**`reset()`** clears the input and overlap-add buffers, the holds, the blur, the freeze
history, the onset median, the level tracker and the job counter. Afterwards the
instance equals a fresh one bit for bit (§14 D).

**Freeze across a reset.** The host calls `reset()` when the transport stops, and the
Freeze param stays on.
- **The trap:** if a capture after a reset read the empty history, it would freeze
  silence. Stop, then play, with Freeze on, would give a silent wet track.
- **Proposal (your decision, §16):** while Freeze is on and nothing has been captured,
  Floof captures from the first 6 clean frames above −60 dBFS. Until then, the wet
  output is silent.
- This depends only on the audio, so it is deterministic and offline renders match
  live play.

**Allocation:** everything in `new`. Memory at 48 kHz is under 1 MB.

## 11. Failure modes

| Failure | Cause | How Floof avoids or accepts it | Measured by |
|---|---|---|---|
| Phasiness | Bins of one partial get unrelated phases (no vertical coherence) | Live bins keep their analysis phase. Synthesised bins are identity-locked to their region's peak with stored offsets (§5). | F1, F2, W; listening §15 |
| Pre-echo before transients | A changed frame spreads over its window | N = 2048 (43 ms span). Keep passes flagged bins exactly and keeps them out of all state (§9). | T |
| Stereo collapse, mono combing | Independent phases per channel, or phase taken from a cancelling mid | Per-channel magnitudes, one phase from the louder channel, stored inter-channel offsets (§10) | W |
| Hop-rate line in frozen sound | Inconsistent frames, or random phase that changes per frame | Measured-frequency advance with locking (§6) | F2, F3 |
| Frozen noise repeating | Fixed sinusoids at exact bin centres repeat every N | Advance at each bin's *measured* frequency, which scatters ±2 bins | F4 |
| Freeze capturing a transient | The capture frames contain a hit | Flagged frames left out of the capture (§6) | F5 |
| Energy build-up under feedback | A recursive spectral sum with gain ≥ 1 | Smear is a decaying maximum, bounded by its input, with g < 1. Blur is a normalised one-pole. Shatter's copies split power. The trim only reduces. | R1, R2 |
| Time aliasing | Per-bin gains and moves are circular convolution | Hann² synthesis window, integer-bin region moves (§3, §8) | T (Shatter at full), Z |
| Zipper at the frame rate | Params stepping each hop | Per-frame smoothing plus 4× overlap; per-sample smoothing for Mix, Output and Bypass | Z |
| Clicks at live/synthesised seams | Phase jump when a bin goes back to live | Happens only when the input takes over, usually at a new note | Z |
| Denormals in wasm | No flush-to-zero mode | Explicit flushes in every recursive state (§10) | R3 |
| CPU spikes on FFT blocks | A whole frame in one call | 8 jobs by sample count (§10) | C |
| Latency (no host compensation) | Buffering frames | 2048, not 4096. Stated in the description so producers can nudge. | measured in Studio, C |
| Unresolved partials frozen | Two partials closer than 2 bins share one lobe | **Accepted**: frozen, they become one steady partial (the beat stops). See the table in §2. | F6 (documents it) |
| Non-finite output | atan2(0,0), division by a tiny \|X\|, log 0 | Guards (§4), and a NaN check on state that resets the bin | R1, R2 |

## 12. Params

| Id | Name | Range | Default | Notes |
|---|---|---|---|---|
| 0 | Bypass | Off/On | Off | header toggle; presets skip it |
| 1 | Freeze | Off/On | Off | automatable; capture as in §6 |
| 2 | Smear | 0–30 s, `squared` | 2 s | T60 at 1 kHz; 0 = off |
| 3 | Smear Sync | Off/On | Off | |
| 4 | Smear (sync) | `DIVISIONS` | 1/1 | `"choices": "divisions"` (§7) |
| 5 | Tilt | −100…+100 % | −30 % | the damping (§7) |
| 6 | Blur | 0–2 s, `squared` | 0 s | |
| 7 | Shatter | 0–100 % | 0 % | |
| 8 | Transients | Keep / Smear | Keep | provisional (§9) |
| 9 | Mix | 0–100 % | 100 % | the dry path is delayed by the latency |
| 10 | Output | −24…+12 dB | 0 dB | |
| 11 | Preset | 0–5, the six below | Melting Keys | not automatable, like Nine Lives |

`NUM_PARAMS` = 12.

**Factory presets** (named for the sound; values are tuned once the DSP exists, then
loudness-matched per §14 Pr):

| Preset | Idea |
|---|---|
| Melting Keys | Smear 4 s, Tilt −40 %, a little Blur: chords out of a piano line |
| Glass Choir | Smear 6 s, Shatter 35 %, Tilt +20 %: bright, ringing chords |
| Endless Breath | Freeze, Blur 0.5 s, Mix 70 %: a held vocal becomes a pad |
| Snow Globe | Smear 1/1 synced, Shatter 80 %: metallic glitter on tails |
| Slow Bloom | Blur 1.5 s, Smear 2 s: sounds swell in instead of striking |
| Velvet Tail | Smear 10 s, Tilt −80 %: long, dark washes under a mix |

## 13. UI, theme and icon

The page is 800×600 CSS px, designed at 2×:

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ [Floof icon] Floof                              [Preset ▾]   [Bypass ●]  │ 56 px
├──────────────────────────────────────────────────────────────────────────┤
│ ╔══════════════════════════ .nxs-display ════════════════════════════╗  │
│ ║  wet spectrum: soft filled glow, faint, behind                      ║  │
│ ║  live spectrum: bright line; 192 log bands, 20 Hz – 20 kHz          ║  │ ~250 px
│ ║  grid (octaves, dB) drawn once into its own canvas                  ║  │
│ ╚═════════════════════════════════════════════════════════════════════╝  │
├────────────────┬──────────────────────────┬────────────────┬──────────────┤
│  FREEZE        │  SMEAR                   │  TEXTURE       │  OUT         │
│  [ ❄ big lit ] │  (Smear)  (Tilt)         │ (Blur)(Shatter)│ (Mix)(Output)│
│  Transients    │  [Sync] free/synced knob │                │              │
│  [Keep|Smear]  │  stacked in one cell     │                │              │
└────────────────┴──────────────────────────┴────────────────┴──────────────┘
```

- **Kit only:** `data-nxs-knob`, `data-nxs-toggle`, `data-nxs-choice`, `data-nxs-menu`
  for presets. The free and synced Smear knobs share one `.nxs-sync-slot`, so nothing
  jumps. The display is a canvas inside `.nxs-display`.
- **Buffers:** `live` (192), `wet` (192, the target before the trim, in dB), `state` (4:
  freeze amount, trim, onset hold, a frame counter so the UI can tell when a buffer
  is new). 388 floats in 3 buffers, against 2048 and 16.
- **Drawing:** values are stored in `onBuffer`, and drawing happens in `NXS.frame`.
  Paths are reused. The grid is drawn once and copied. Nothing animates while the input
  is silent and the params rest.
- **Theme `floof`:**
  - A midnight faceplate, with fur-soft gradients in lavender and candy pink on dark
    glass. This is the neon line-art style the user liked in Sedere di Gatto.
  - Freeze lights an ice-cyan LED.
  - The theme only overrides the kit's custom properties, and adds decoration under
    `.nxs-theme-floof`.
- **Icon:** Floof's face fills the square edge to edge: a huge round fluff of fur drawn
  in glowing strokes, two calm eyes and a tiny nose. Near the bottom edge the fur breaks
  into vertical strands that read as spectrum bars, melting away. It has one big
  subject and strong contrast, so it reads at 44×44. `icon.svg` → `icon.png`
  (260×260), inlined into the header via `<!-- @nxs-icon -->`.

## 14. Proof: every measurement and its threshold

The measurements are new analysers or existing ones from `crates/analysis`. **New
analysers are validated first on signals with known answers** (listed with each).
Native tests use `nxs-analysis`, and CPU runs in `test.mjs` with
`cpuLimit`/`reportCpu`.

**Corpus.**
- **Synthetic generators, committed:** sine (on and off bin centre), two sines 1 Hz
  apart (inside one bin), two sines a minor third apart, chirp 50 Hz → 15 kHz, impulse,
  click train (8 Hz), seeded white noise, silence, a synthetic melody (8 notes of a
  harmonic tone), a harmonic pad, and for stereo: a hard-left sine, an anti-phase sine,
  and decorrelated noise.
- **Local stems (6), used only locally:** piano chords, a plucked melody, a held vocal,
  a pad, a drum loop and a wide stereo synth, from your local source. The audio and
  every path stay in the data folder outside the repo. Only measurements reach the repo.

| # | Claim | Threshold | Validated on first |
|---|---|---|---|
| U1 | Real FFT against a naive f64 DFT, N = 2048 and 4096, random input | relative RMS error ≤ 1e-6 (−120 dB) | – |
| U2 | Hann² sum and derived gain; impulse at every frame position | Σw² = 1.5 ± 1e-9; impulse back within 1e-6 | – |
| P1a | Fast path against a plain scalar f64 STFT path with `libm` trig (same algorithm, naive loops), **stage by stage**: both fed the same state and frame, every stage's output compared, whole corpus, settings: null, Freeze, Smear max, Shatter 100 %, Blur max | per frame ≤ −80 dB re that frame's power. Live/synthesised decision flips are counted and reported. | – |
| P1b | The same, **end to end** over 10 s, for settings without held phase (null, Blur max, Transients Smear with Smear 0) | residual ≤ −80 dB re signal RMS | – |
| P1c | Held phase (Freeze, Smear max): the fast path's approximate atan2 gives an ω error, so phase drifts linearly with hold time and end-to-end residuals don't apply. Instead: held partials' frequency, fast against reference, over 60 s | ≤ 0.01 cent apart; atan2 approximation max error ≤ 1e-5 rad (unit test) | – |
| N | **Null**: Freeze off, Smear, Shatter and Blur at 0, Mix 100 % | output − input delayed by 2560: ≤ −100 dB re input RMS, peak ≤ −90 dBFS, whole corpus | – |
| B | **Bypass**: output equals the input delayed by the latency; switching is click-free | bit-exact once the crossfade ends; click analyser ≤ 3 dB on the sustained chord and on noise | `clicks` (validated already) |
| R1 | **Stability**: Smear 30 s, Blur 2 s, Shatter 100 %, Freeze toggled every 2 s; 5 min of white noise at −6 dBFS RMS | no NaN/inf; output sample peak ≤ input peak + 6 dB | – |
| R2 | The same settings, 5 min of silence after the noise | no NaN/inf; output below −120 dBFS within 2 × T60 + 2 s (62 s), exactly 0 within 4 × T60 + 2 s (122 s) | – |
| R3 | **Denormals**: CPU of silent blocks 10, 30 and 90 s into the tail | within 10 % of a fresh instance's silence | – |
| F1 | **Freeze pitch**: frozen sines at 110, 440 (off bin centre) and 1760 Hz, 60 s; **the input stops (silence) right after the capture**, here and in F2–F4 | within ±1 cent of the input over the whole minute | cents analyser: sines at known offsets (±0.5, ±2 cents) |
| F2 | **Freeze AM** on those sines | envelope ≤ 0.2 dB peak to peak | AM analyser: a sine with known 0.1 / 1 dB AM |
| F3 | **No hop-rate line**: sidebands at ±93.75 Hz (and multiples) around a frozen sine | ≤ −60 dBc | sine with known −50 / −70 dBc sidebands |
| F4 | **No repetition**: frozen white noise, 10 s, normalised autocorrelation of the output over lags 20 ms – 2 s | max ≤ 0.3 | noise looped at a known 0.5 s period (reads ~1), fresh noise (reads ~0) |
| F5 | **Transient left out of the capture**: pad plus a click 30 ms before Freeze | frozen power above 4 kHz within +1 dB of the pad-only freeze | – |
| F7 | **No leak**: freeze 440 Hz, then the input changes to 660 Hz and to white noise at Mix 100 % (after the 150 ms crossfade) | 660 Hz and noise in the output ≤ −60 dB re the frozen tone; F1–F3 still hold | – |
| F6 | Two sines 1 Hz apart, frozen | reported: becomes one steady partial (the accepted failure in §11), no threshold | – |
| T | **Pre-echo**: the pad, with and without an impulse at t₀; energy of the difference in [t₀ − 43 ms, t₀) re the impulse's energy. Smear 4 s, Blur 0.3 s, Shatter 100 %, per Transients setting | Keep ≤ −30 dB; Smear ≤ −10 dB (both reported with numbers) | difference method: an added copy at a known −20 dB reads −20 ± 0.5 |
| W1 | **Hard-left sine** under Freeze, Smear max and Shatter 50 % | right channel ≤ −60 dB re left | `stereo` (validated) |
| W2 | **Anti-phase sine**, same settings | mono fold-down ≤ −60 dB re one channel | – |
| W3 | **Decorrelated noise**, and the **wide stem** | wet correlation within ±0.1 (noise) and ±0.15 (stem) of dry | `stereo::correlation` (validated) |
| W4 | **Mono fold-down** of the wide stem, frozen and smeared | `band_mono_loss` per third-octave 100 Hz–10 kHz ≤ dry's + 1.5 dB | `stereo::band_mono_loss` (validated) |
| S1 | **Shatter flatness** at 0, 25, 50, 75, 100 % on a sine chord, piano chords and the pad | strictly rises at each step | flatness: white noise reads e^{−γ} ≈ 0.561 ± 0.02, a sine < 0.01 |
| S2 | **Shimmer, not noise**: piano chords at 100 % | flatness ≤ 0.5 × white noise's | as S1 |
| S3 | **Same seed, same output** | bit-exact across runs and block sizes | – |
| L | **Smear level**: Smear 0 → 30 s (5 steps), Freeze off, Shatter 0, on the synthetic melody, plucked melody and piano chords | loudness within ±1.5 LU of Smear 0 | `loudness` (validated, EBU 3341) |
| Pr | **Presets loudness-matched** on piano, pluck and pad | all presets within a 2 LU span of each other | `loudness` |
| Z | **Zipper and seams**: Smear, Tilt, Blur, Shatter and Mix each swept end to end in 1 s on a sustained chord; Smear 2 s on the legato melody | click analyser ≤ 3 dB; hop-rate line in a smeared sine's envelope ≤ −50 dBc | `clicks`; F3's analyser |
| D | **Determinism**: `reset()` against a fresh instance; random block sizes against fixed blocks | bit-exact | – |
| C | **CPU** at 48 kHz on the development machine, worst setting (Freeze + Smear + Shatter 100 %), as a share of real time | average ≤ 4 % at block 4096, ≤ 8 % at block 1. Worst call at block 128 ≤ 15 % of its duration and ≤ 2× the average call. Block 1: largest job and worst 128-call window reported. Init ≤ 200 ms. Memory ≤ 8 MiB. Then confirmed in Audiotool Studio in the browser (CPU meter, no dropouts, an impulse measures the 2560-sample latency). | `cpuLimit`/`reportCpu` |

Plus the standard gates: `make check` green, `VALID`, and a clean `make host PLUGIN=floof`
terminal with no console errors.

## 15. Listening checks (few pairs, short clips)

Each check runs only where the measurements can't decide. The clips are about 4 s.

1. **Freeze phase scheme**: the held vocal frozen with the measured scheme, against
   random phase. One pair, one preference. (F1 rules out random phase for pitch. This
   pair asks whether random phase's diffuseness is wanted anyway, on noisy material.)
2. **Transient default**: the drum loop with the plucked melody, Keep against Smear.
   One pair.
3. **Shatter distance D_max**: piano chords at 100 %, 2 against 5 semitones. One pair.

Three pairs in total. A skipped pair is recorded as your decision, not as a null result.

**Results (2026-12-07),** blind, in a seeded A/B order:

1. The measured scheme, preferred over random phase. Freeze stays as designed.
2. Keep, preferred over Smear. Keep is the default.
3. 2 semitones, preferred over 5. D_max is 2 (§8, §17).

## 16. Decisions (approved 2026-12-07)

1. **FFT size:** 2048 at 44.1/48 kHz (§2), scaled with the rate.
2. **Damping:** merged into Tilt (§7).
3. **Transients:** Keep and Smear, Reset dropped, default provisional (§9).
4. **Freeze after a transport stop:** Freeze stays frozen. While Freeze is on and
   nothing is captured, Floof captures from the first clean frames above −60 dBFS
   (§10).
5. **Stems:** picked from the local source into a data folder outside the repo.
6. **Thresholds:** §14 accepted as set.

## 17. After approval: changes and misses

Every number below is measured by the tests named in §14. They write their results to
`target/budgets/floof-*.txt`, and the full report is in `docs/floof/report.md`. No
threshold was changed.

**Changes to the design, each made because a measurement asked for it.**

1. **Onsets in dB** (§9). Linear spectral flux fired on every frame of a steady pad,
   and F5 read +1.09 dB. Flux is now the mean dB rise per bin, against 1.5 × its
   moving median + 1 dB. F5 now reads −0.00 dB.
2. **The frame before an onset is unclean too** (§6). Its window already holds the
   start of the hit.
3. **Noisy bins are dithered within their bin** (§6). Under Freeze, a bin whose
   neighbours disagree on ω (it holds noise, not a partial) gets a seeded phase offset.
   F4 went from 0.38 to 0.22.
4. **Freeze offsets come from the newest chosen frame**, not averaged over the capture.
   Averaging mixed offsets measured against different reference channels, and W3 read
   0.48.
5. **Transients: Keep keeps whole frames out of the recursion** (§9). On an onset
   frame, nothing is written into Blur or the hold. The bins the onset raised pass
   whole, and through Shatter too. With per-bin flags alone, T read −8 dB.
6. **Shatter rotations run every hop** (§8). Each (peak, copy) accumulates its quarter
   turns every hop, sounding or not. Before, a copy's phase jumped when its shift
   changed: Z read 5.9 dB on the Shatter sweep, now 0.29.
7. **The `state` buffer has 3 floats** (freeze amount, trim, transient), with no frame
   counter. The kit already drops a buffer equal to the last one.
8. **Endless Breath does not turn Freeze on.** A preset that froze whatever happened
   to be playing would be a trap, so its description says to press Freeze.
9. **Shatter's distance is 2 semitones** (§8), chosen by ear over 5 (§15, pair 3).
   Every reading with Shatter in its settings was measured again: S1 gets worse (see
   the misses), R1 rises (+3.27 dB Gaussian, +8.12 uniform), W4 Shatter improves
   (+1.87 → +1.61 dB), and the presets' span shrinks (1.39 → 0.74 LU).
10. **Added readings**, next to the design's (whose thresholds are unchanged):
   - T above 8 kHz.
   - B's clicks, which were missing.
   - A subnormal census of the whole state for R3.
   - Blur max added to P1c.
   - C's literal slowest call, next to the per-kind reading.

**Misses** (each test keeps a guard that only stops it getting worse):

| # | Threshold | Measured | Why |
|---|---|---|---|
| F3 | ≤ −60 dBc | 110 Hz: **−56.9 dBc** (440 and 1760 Hz: −138, −148) | A single 16.3 Hz line, four bins below the tone: the negative-frequency image near DC, locked to the peak, comes out a hop's phase away |
| R1 | peak ≤ +6 dB | Gaussian noise +3.27 dB; **uniform noise +8.12 dB** (+7.80 at 5 semitones) | Uniform noise's low crest factor: the synthesised phases give the output a Gaussian crest |
| T | Keep ≤ −30 dB | Full band **−11.1 dB**; above 8 kHz −38.0 dB | Once phases are synthesised, the hit changes the held pad's phase for good, so `with − without` differs everywhere (−35 dB 0.5 s after the hit too). Above the pad's top, only the hit's own early energy counts |
| P1b | ≤ −80 dB | Blur max **−37.2 dB** (magnitudes −140.9) | Blurred bins are synthesised, so their phase is held: §14 had Blur among the settings without held phase. P1c on Blur max: 0.00000 cents |
| R3 | ≤ 1.1× | 10 s **1.45×**, 30 s **1.46×**; 90 s 1.02× | At 10 and 30 s a 30 s tail still sounds (−20, −60 dB), and synthesising it is real work. The state holds no subnormal value at any frame of the tail |
| S1 | strictly rises | **Sine chord:** flat 0 → 25 %, dips 50 → 75 %. **Pad:** 75 → 100 % falls (1.22e-7 → 7.70e-8). **Piano:** peaks at 25 %, ends at **0.76 ×** its dry flatness (0.86 × at 5 semitones) | At 2 semitones, 25 % shifts the chord's partials by less than half a bin, so nothing moves. At 100 % the original keeps nothing. Where no copy lands, a bin is left empty, and short shifts leave more holes, which weigh more in the flatness than the copies' lines. Guards: 100 % ≥ 1.3 × 0 % (chord 1.39, pad 1.66); piano ≥ 0.7 × |
| W4 | ≤ dry + 1.5 dB | Freeze **+4.33 dB** (500 Hz); Shatter 50 % **+1.61 dB** | A frozen wide sound keeps its capture frame's channel phase differences, so its fold-down holds those notches still (§10, "What it accepts"). A copy carries its source's offsets to another bin |
| C | worst call at block 128 ≤ 2× the average | Per call kind (median): 1.70×. **The single slowest call: 1.9–4.5× from run to run** (137–325 µs, against 72 µs); 99th percentile 1.8× | A call runs two of a frame's eight jobs; the slowest single call is the clock's and the OS's worst moment. Reported, not guarded: a guard would fail at random |
| L | ±1.5 LU | Pluck at 30 s **−1.60 LU** (piano −0.81, melody −0.93) | The level tracker only turns down (§7), so a tail quieter than the dry plucks is not brought up |

**Still to confirm, by hand:** C in Audiotool Studio (the CPU meter, no dropouts, and
an impulse to measure the 2560-sample latency). The listening pairs are done (§15).
