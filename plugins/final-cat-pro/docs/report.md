# Final Cat Pro: what was measured

Every number here comes from a script or test in this repo. The `make check` budgets
(`tests/budgets.rs`, `test.mjs`) run without any data. The corpus checks need the
corpus, ffmpeg and Matchering, so they live in `tools/` and are listed with the
command that reproduces them.

## Phase 0: what v22 actually does

`python tools/final-cat-pro/baseline.py <fmx> v22|fcp <work-dir>` runs one set of
signals through either build: 30 s of pink, white and brown noise at −18 dBFS RMS, a
stress set and four sines. It measures both builds the same way.

**v22 doesn't match anything.** Its response on pink, white and brown noise differs
by at most 0.05 dB (H1 transfer function over the last 15 s, third-octave bands).
The spectrum of the input doesn't change it. Each genre applies a fixed EQ curve,
plus a little level-dependent gain on brown noise (about 0.2 dB):

| Genre (v22) | 20 Hz | 40 | 80 | 160 | 315 | 630 | 1.3k | 2.5k | 5k | 10k | 20 kHz |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Pop | +2.1 | +2.0 | +0.8 | −0.7 | −1.3 | −0.3 | +0.1 | +1.3 | +0.8 | +1.5 | +3.1 |
| Techno | +3.5 | +3.3 | +1.5 | −0.4 | −0.9 | −0.2 | 0.0 | +0.8 | +0.5 | +1.1 | +2.4 |
| Acoustic | −0.5 | −0.5 | −0.1 | +0.6 | +1.0 | +0.2 | +0.1 | +0.4 | +0.3 | +0.9 | +2.0 |

**Its ceiling is a sample-peak clipper with no oversampling.** Sample peaks land
exactly on the ceiling, and the true peak goes well past it:

| Stress signal (v22) | Ceiling −0.3 dB | Ceiling −1.0 dB |
| --- | ---: | ---: |
| hard-clipped drums | +6.05 dB over | +6.34 dB over |
| 0 dBFS 11 kHz square | +3.62 dB over | +3.68 dB over |
| 0 dBFS white noise | +4.70 dB over | +4.92 dB over |

**Its saturation aliases.** At Warmth 100% with −6 dBFS sines, the loudest folded
partial is −59.6 dB at 5 kHz, −41.6 dB at 9 kHz and −23.6 dB at 15 kHz.

**Its bypass isn't loudness-matched.** On pink noise at the defaults, Bypass is
1.15 LU quieter than the processed signal.

At neutral settings v22 is flat (0.00 dB), it has no latency, and it uses about 0.9%
of one core at 48 kHz.

## What the new build does

The signal path is in `src/lib.rs`. The decisions that shape the numbers:

- **The genre tables** come from 5,577 analysed tracks (`docs/genre-tables.md`).
  23 genres ship. Future Bass (0 tracks), Trap (0) and Trance (20) don't, and are
  left out of the plugin's Genre list rather than padded.
- **One analysis definition, twice.** "ltas-1" (`nxs_dsp::spectrum`) is mirrored in
  `tools/genre-tables/ltas.py`. A fixture test holds the two within 0.01 dB of each
  other in every band.
- **The ceiling is option (b), a lookahead true-peak limiter.** Its latency is 151
  samples at 48 kHz (3.15 ms) and 145 at 44.1 kHz (3.3 ms): 1.5 ms of lookahead, an
  8-sample guard either side of each peak, the detector's 32 samples, and 40 samples
  for the 2× oversampled Warmth. NXS can't report latency to the host. On the master
  bus it shifts the whole mix and nothing else; on a group with parallel paths it
  would comb-filter. The UI shows it.
- **Matched biquads** (Vicanek 2016). Cuts are built as inverted boosts. Against the
  analog prototype, bells up to 6 kHz are within 0.35 dB. Near Nyquist they cramp
  less than half as much as bilinear ones. The fit runs on the digital responses
  themselves, so this error never reaches the correction.
- **Warmth** is tanh with first-order ADAA at 2× oversampling, plus a 5-tap FIR
  that cancels ADAA's cos(ω/2) roll-off (flat within 0.03 dB to 20 kHz). At 0% it
  is a plain delay, so a neutral setting is bit-exact.
- **The EQ coefficients are interpolated per sample.** Stepping them every 32
  samples left a −71 dBFS zipper in the top octave whenever the EQ moved. That was
  found by the click budget and removed: the high band at a switch is now
  −102 dBFS.

## Verification

| Claim | How | Threshold | Measured | |
| --- | --- | --- | --- | --- |
| Loudness analyser | EBU Tech 3341 cases 1–5 and 9–13 (synthesised), `cargo test -p nxs-analysis`. Case 14 isn't run: it needs readings finer than the meter's 100 ms step | ±0.1 LU | I: −23.03, −33.03, −23.01, −23.01, −22.99; case 9 S: −22.99 throughout | pass |
| True-peak analyser | Tech 3341 cases 15–23 | +0.2/−0.4 dB | −6.02 (15–18), +2.98 (19); 20–23 in range | pass |
| Loudness range | Tech 3342 cases 1–4 | ±1 LU | 10.00, 5.00, 20.00, 15.00 | pass |
| Plugin LUFS vs ffmpeg ebur128 | `verify.py loudness`, held-out tracks (2 per genre) through the plugin at defaults | ±0.1 LU | 44 tracks: largest difference 0.054 LU, median 0.025 LU | pass |
| True peak ≤ Ceiling, stress set | `tests/budgets.rs`, 44.1 and 48 kHz, ceilings −0.3 and −1.0, BS.1770 4× meter | +0.01 dB | worst +0.001 dB | pass |
| …same, checked independently | ffmpeg ebur128 (4×) and scipy 16× on the Phase 0 stress renders | none | ffmpeg: 0.0 (drums, square), +0.1 (white noise). 16×: +0.13 (drums), −0.03 (square), +0.41 (white noise) | see below |
| …on music | `verify.py loudness`, ffmpeg and 16× | none | 44 tracks, ceiling −1 dB: ffmpeg 0.0 dB over on every one; 16× at most +0.10 dB | |
| Held-out distance falls | `verify.py matching`, 8 held-out tracks per genre, matching alone | must fall | 175 tracks (1 silent one skipped): the distance fell for 162 (93%); median 5.41 → 4.67 dB (weighted RMS to the median, 20 Hz–16 kHz); the 13 that rose did so by at most 0.19 dB | pass for 93%; see below |
| In-band track ⇒ EQ ≤ 0.5 dB | `budgets.rs`: noise shaped to each genre's median, 40 s | 0.5 dB | 0.000 dB in all 23 genres; control (Techno mix → Acoustic) gets 4.45 dB | pass |
| …held-out tracks already inside the band | `verify.py matching` | 0.5 dB | 3 tracks inside on average: largest EQ 0.82 dB | **fails** |
| Correction vs Matchering | `verify.py matchering`: 24 same-genre pairs (8 genres × 3), Matchering 2.0.6 as the oracle. Theirs: ltas-1 of their output minus their input. Ours: the reference's spectrum as the target, through the plugin's own fit (`examples/fit.rs`, `matching::fit`), without the clamp and dead zone | ±1.5 dB | No pair within ±1.5 dB in every band. 63 Hz–8 kHz: median RMS difference 4.0 dB, 33% of band values within ±1.5 dB (40 Hz–16 kHz: 4.2 dB, 31%) | **fails** |
| Saturation aliasing | `budgets.rs`, Warmth 100%, −6 dBFS sines | −50 dB at 15 kHz, −70 at 9 kHz, −100 at 5 kHz | −53.4, −74.3, −113.1 dB | pass |
| No clicks on genre or Learn changes | `budgets.rs`: 19 switches on a tonal mix with Warmth and Glue off; transient excess over the 3–15 ms neighbours or −90 dBFS of high band | < 3 dB | −12.2 dB (steady control −12.6). A known −40 dBFS step reads 30.7 dB. At the defaults (reported, not asserted): 4.9 dB at the switches against 2.6 dB steady | pass (isolated); see below |
| No NaN, block sizes 1–4096 | `budgets.rs`: every size from 1 to 4096 once, all params at min and at max, overload, DC, silence; `test.mjs`: random sizes on the packed wasm | finite | finite | pass |
| Bypass is loudness-matched | `budgets.rs`, processed +6 dB louder than the input | ±0.3 LU | −0.22 LU | pass |
| Restored state matches the frozen EQ | `budgets.rs` and `test.mjs` | 0.05 dB | 0.007 dB | pass |
| `make check` | fmt, clippy (native and wasm), tests, pack, validate, end-to-end | VALID, green | VALID; 37/37 end-to-end | pass |
| Test host | `make host`, played, genre stepped, Learn off, Bypass on | clean | no faults or rule violations; no plugin console errors | pass |
| UI layout | `scripts/ui-layout-check.js` | `ok` | `{ ok: true }` | pass |

### Against v22 (Phase 0 metrics)

| Metric | v22 | New | |
| --- | ---: | ---: | --- |
| Worst true-peak over, stress set (BS.1770 4× meter) | +6.34 dB | 0.00 dB | better |
| Worst folded partial, Warmth 100% | −23.6 dB | −53.3 dB | better |
| Bypass loudness vs processed | −1.15 LU | −0.15 LU | better |
| Flatness at neutral, 25 Hz–16 kHz | 0.00 dB | 0.00 dB (bit-exact) | equal |
| Responds to the input's spectrum | no | yes | new |
| Latency | 0 samples | 151 samples (3.15 ms) | worse, by choice (b) |
| CPU, 48 kHz, defaults | 0.9% | 4.6% | worse |

## What fell short

- **True peak near Nyquist.** By the BS.1770 4× definition (which the EBU tests,
  ffmpeg and this plugin's meter use), the output never exceeds the ceiling. Two
  stricter readings disagree. ffmpeg's meter shows +0.1 dB on 0 dBFS full-band
  white noise. A 16× measurement shows up to +0.41 dB on that noise and +0.13 dB on
  the clipped drums. Both are signals with energy right at Nyquist, where
  reconstruction kernels disagree about the waveform. On noise band-limited to
  20 kHz, the limiter's precise detector reads within 0.022 dB of exact
  interpolation (`cargo run -p nxs-analysis --example true_peak_error`). Holding a
  16× ceiling on full-band noise would take a band-limiting filter in the limiter.
  That would make neutral settings no longer bit-exact, and it was not done.
- **Held-out matching is modest, and not universal.** The distance to the genre
  median fell for 93% of held-out tracks, by a median 0.74 dB. It can't fall
  further, by design: bands inside the 10–90 band are left alone, corrections stop
  at ±6 dB, and four filters can only approximate the curve. For 13 tracks it rose
  slightly (at most 0.19 dB). A likely cause, not checked: the fit's broad shelves
  pulling bands that were already close to the median.
- **In band, on real music.** On noise at a genre's median the EQ stays at
  0.000 dB. But three held-out tracks that sit inside the band on average got up to
  0.82 dB of EQ. A likely cause, not checked: the plugin judges roughly the last
  8 seconds, and parts of those tracks may step outside the band even when their
  average doesn't. A longer Learn time, or
  freezing after a full pass, would bring this down. Neither was tuned to pass.
- **Matchering's curve, ±1.5 dB.** This criterion fails. Through the plugin's own
  fit, our correction differs from what Matchering did by a median 4.0 dB RMS
  (63 Hz–8 kHz). Two things contribute, and this comparison can't separate them:
  - **Four filters.** Four fixed filters, each limited to ±6 dB, can't draw an
    arbitrary curve; differences between random track pairs are large.
  - **Different spectra.** The two methods measure the spectrum differently.
    Matchering averages magnitude over its loudest pieces and smooths its curve
    with LOWESS. ltas-1 averages power over every audible frame.
  The raw, unfitted correction says nothing more: "ours minus theirs" then equals
  the reference minus Matchering's output, which is Matchering's own residual in
  ltas-1 units (median 1.85 dB RMS, starting from 6.4 dB). That measures
  Matchering, not this plugin.
- **Clicks at the defaults.** The click budget is asserted with Warmth and Glue off,
  where a switch adds nothing measurable. At the defaults, switches read 4.9 dB of
  high-band transient excess against 2.6 dB for steady playing. A likely cause, not
  checked, is the EQ's level change moving Warmth's harmonics and the compressor's
  gain within milliseconds.
- **Thresholds set after measuring.** The aliasing limits (−50/−70/−100 dB) and the
  matched-biquad tolerance (0.4 dB, against a measured 0.35) were written after the
  first measurement. The click test's floor and settings changed after early
  failures. `tests/budgets.rs` says which.
- **Thin genres.** Future Bass, Trap and Trance aren't in the plugin. FMA has none of them,
  and the local collection has 20 Trance tracks, under the 30-track minimum.
- **Source bias.** Most tracks are FMA (independent releases). Where both sources
  are large enough, the commercial masters have 4–5 dB more at 40 Hz and 3–4 dB more
  at 10 kHz (`docs/genre-tables.md`, "Source bias"). The tables lean towards indie
  mastering.
- **Proxies.** Acoustic, Electro, EDM, Hardcore, Lo-Fi and Synthwave map to FMA's
  nearest genres, as noted per genre in `docs/genre-tables.md`.
- **EBU programme material.** Tech 3341 cases 7–8 and Tech 3342 cases 5–6 are
  recordings the EBU distributes. Its site refused automated downloads (HTTP 403),
  so those cases weren't run. The 44-track comparison with ffmpeg stands in for
  them.
- **Latency and CPU** are worse than v22's, as listed above.
- **Freezing only persists when the UI is open.** The UI saves the learned spectrum
  when Learn is switched off. An automated Learn change with the UI closed freezes
  this instance, but a reload or an offline render then starts learning again.
  A stop forgets (below), so the UI keeps the last spectrum it saw learned with some
  confidence and saves that when Learn goes off, before or after a stop.

## Reset, block size and CPU

- **A stop forgets.** `reset()` (every stop, and around offline renders) returns to
  exactly what a fresh instance with the same state builds: the saved spectrum, or
  nothing, and fresh meters and EQ glide. What was learned since the last save is
  gone, so the next play matches the render bit for bit
  (`scripts/determinism.test.mjs`, and `test.mjs` with a saved spectrum, Learn on and
  off). Before, a stop kept the learned spectrum and the play differed from the
  render by −35 to −43 dBFS.
- **Block size.** The 32-sample control grid (EQ glide, rematch, Mono Below) now
  runs through block boundaries. Before, it restarted every call, so at a block size
  of 1 the EQ glided up to 32× faster; random blocks now play bit for bit like blocks
  of 128 (`test.mjs`).
- **Warmth at 0 sleeps.** Faded out, the oversampled stage stops running. Turned up
  again it restarts from silence and fades in 128 samples later; against a stage that
  never slept, the fade-in differs by −59 dB re the signal, and by −112 dB from one
  sample to the next, so it can't click (`warmth.rs`, test "waking").
- **Per-call work.** The loudness readings (a pass over the 4000-bin histogram) are
  worked out only after a new 100 ms step, the display bars only after a new
  analyser frame, and a rematch only when learning changed the spectrum. Bare wasm in
  Node, defaults: block 1 went from 47 % to 8 % of real time; blocks of 128 and 4096
  are unchanged (4.4–4.5 %), and Warmth at 0 costs 3.2 % instead of 4.2 %.
