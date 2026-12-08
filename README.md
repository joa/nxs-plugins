# nxs-plugins

Audio plugins for [Audiotool](https://audiotool.com), written in Rust and shipped as NXS
`.fmx` files: WebAssembly DSP plus an HTML interface in one file.

Every plugin shares one DSP library and one UI kit, so they all sound careful and look like
siblings: minimal, a little playful, light on the CPU. Each plugin brings its own theme.

| Plugin | Type | What it does |
| --- | --- | --- |
| [Sine](plugins/sine) | instrument | The hello world of DSP. An 8-voice sine with a **Level** knob, an **Alias** knob that fades into a stepped, aliased chip-style sine, and the shared ADSR (free or tempo-synced). A live scope shows the waveform. |
| [Sedere di Gatto](plugins/sedere-di-gatto) | instrument | A 6-voice polysynth for Italo-disco stabs and prog pads: a unison stack of 1–16 PolyBLEP saws or PWM pulses with a sub, or a JP-8000 supersaw on Szabo's measured curves (exact at Unison 7); a 24 dB ladder; the shared ADSR on filter and amp; Crema (anti-aliased tanh); a Juno-60-style BBD chorus. Runs at 2×. Every budget (aliasing, mono sum, clicks, CPU, Szabo accuracy) is measured: see its [report](plugins/sedere-di-gatto/docs/report.md). A cat at a saucer of espresso ripples with the output. |
| [Nyan Vocalist](plugins/nyan-vocalist) | instrument | A singing voice: an LF glottal source (Tenseness is Rd) through a Klatt cascade tract, with 11 phonemes (vowels, diphthongs with trajectories, nasals with a pole–zero pair, voiced fricatives), F1 tuning, legato/retrigger/4-voice poly, and phrases that step on every note. Measured, not tuned by ear: see its [Phase 0 report](plugins/nyan-vocalist/docs/phase0-report.md) and [design note](plugins/nyan-vocalist/docs/design.md). A pixel space cat sings it, with the live waveform as its rainbow. |
| [Final Cat Pro](plugins/final-cat-pro) | effect | A master-bus matcher: it learns the mix's mid/side spectrum and moves it towards a genre's, using statistics from about 5,000 released tracks (23 genres) instead of a reference file. Four readable filters (matched, uncramped), a linked glue compressor, 2× oversampled ADAA warmth, mono bass, and a lookahead true-peak limiter (3.1 ms latency). Loudness-matched bypass; LUFS and true-peak meters validated against EBU Tech 3341/3342. Every claim is measured: see its [report](plugins/final-cat-pro/docs/report.md). A noodle cat stretches with the EQ. |
| [Caticom](plugins/caticom) | instrument | Modern, dirty, wide chiptune on a register-level Ricoh 2A03 (the Famicom's APU): two pulses, the triangle, the 15-bit noise LFSR, the sweep and the non-linear DAC, cycle-exact and band-limited, played by a FamiTracker-style driver with volume, arpeggio, pitch and duty macros. Everything modern (8 voices, growl drive, crush, width, a resonant filter, the shared envelopes and LFOs) is a labelled departure that switches off. Checked against a reference APU: see its [design note](plugins/caticom/DESIGN.md) and [report](plugins/caticom/docs/report.md). A lavender cat looks out with game-pad eyes. |
| [Cat-a-pult](plugins/cat-a-pult) | effect | A three-band distortion (LR4 crossovers that sum flat) with five types per band, each a device with a measured fingerprint: Exciter (Chebyshev harmonics), Warmth (a cold-biased 12AX7 stage), Drive (a diode clipper), Bite (a wavefolder) and Crush (an overdriven converter). ADAA in f64 at 4× where measured aliasing asked for it. Drive changes character, not loudness (a K-weighted match on the summed bands). Each band is drawn on its own ring, one bar per turn, tied to the song position. Every threshold, from the crossover null to aliasing, level and crest, is measured: see its [docs](docs/cat-a-pult.md). An evil cat loads its catapult. |
| [Cathulhu](plugins/cathulhu) | instrument | Learns any sound up to 10 s, in the UI on the producer's machine, and plays it as a synth: a parametric model (harmonics, free partials or tracked sinusoids, plus 20 ERB noise bands on sparse breakpoints) of at most 48 KB in the custom state. The file never leaves the page. Five tiers (note, bell, chord, hit, texture), analysis-by-synthesis refinement, formants that partly stay put, hold without loop points, scan and blur. Gated on NSynth against a resampling sampler: see its [design](docs/cathulhu/design.md) and [report](docs/cathulhu/report.md). A cat from the deep, tentacles and all. |
| [Boots & Cats Machine](plugins/boots-and-cats-machine) | instrument | A drum machine that is also a beatboxer: BOOTS (kick), AND (hat) and CATS (snare) each morph from a synthesised mouth (lip burst, "ts", "k-sh", built from beatbox and phonetics measurements) to an analog-style machine (swept-sine kick, six-square metallic hat band-limited by MinBLEP, tuned-body snare). A 3×16 step sequencer stored as params, sample-exact to the song position across loops and tempo changes; swing, length, eight patterns; a ducked Rumble send and an FDN room; cubic master saturation. Sources and measurements: [docs](docs/boots-and-cats-machine.md). A techno cat in pixel shades stomps on the kick. |
| [Astrocat](plugins/astrocat) | instrument | A particle synth: every note fires up to 48 particles from one emitter into a small 3D solar system, and every particle is an oscillator (a soft square whose bandwidth follows from its formula, so it needs no oversampling). Newtonian gravity with softening, leapfrog at 750 Hz; five planets that orbit with the song and bend the sound of what passes them (level, tune, wave, pulse, detune, grit, the voice's filter cutoff or resonance, or a black hole that holds particles at its horizon until note-off). The camera is the listener: pan, distance and Doppler come from where a particle is seen. A per-voice filter with drive, the shared envelopes and LFO, 33 presets measured to differ, strong on pads and basslines. Drawn in WebGL2 with bloom, only while something changes. See its [design](docs/astrocat/design.md). Its icon: a cat in a space helmet, with star-glazed eyes. |
| [Nine Lives](plugins/nine-lives) | effect | A delay where every echo is reborn: nine taps on one line, each through its own life (clean, a level-following bitcrush, a vowel sung through Nyan Vocalist's tract, a Whiskers string, a telephone band, a soft clip at twice the rate, a ladder low-pass, the BBD chorus, an FDN ghost), chosen per echo or as one of seven journeys. An adaptive K-weighted loudness match keeps every echo on the curve Feedback sets (within 1.5 LU on drums and voice); Rebirth blends clean and reborn; Restart starts the journey over on each new hit. Tempo and life changes crossfade over 50 ms; no latency. The lives' code moved into `nxs-dsp`, proven bit-exact against the plugins it came from. See its [plan and evidence](docs/nine-lives.md). Its icon: a black cat with moon eyes and its echoes behind it. |
| [Whiskers](plugins/whiskers) | effect | Drums pluck a tuned resonator bank: every hit in the input plucks a whisker (a modal resonator on a chord, scale or the notes you hold), so a hat loop becomes an arpeggio that moves with the beat instead of a drone. Four materials from published measurements (a piano string, a wineglass, a rosewood bar, a bronze bell), every mode within 0.1 cent of its cited ratio; Mathews–Smith phasor modes that retune without clicks; band-split hits, a choke on re-plucks, a loudness-matched wet; Follow, Chord or Scale, and the sidechain as exciter. See its [design](docs/whiskers.md). A night cat whose neon whiskers vibrate with each mode. |
| [Schrödinger](plugins/schroedinger) | effect | Glitch that runs on energy instead of dice: a causal detector hears each beat (K-weighted, framed power against the last 4, 8 or 16 bars), and a jump of Appetite dB after a calm stretch lands a burst on the next downbeat (stutters with correlation-chosen seams, tape stops and spin-ups read through a windowed sinc, a sprint panned within a 1 dB mono-sum loss, a crusher, a flanger, a chorus, a gate, and a crushed flanger; all read the capture, so none keeps state). A burst changes effect on every beat; Uncertainty sets how far it strays from the order and from each effect's own controls (one tab per effect). A stateless nap after every trigger, shortened by sidechain hits; every choice hashed from (Seed, beat, controls), so the state is a function of the last bars and renders repeat. No dice (the professor cat sticks his tongue out) overrides the cat: on, it bursts from the next beat until switched off. Zero latency. Placement was measured against a producer's labels with a held-out set. See its [plan and evidence](docs/schroedinger.md). Its icon: the cat in its box, one eye open. |
| [Floof](plugins/floof) | effect | Spectral smear, freeze and shatter, on an STFT (N = 2048, 4× overlap, 2560 samples of latency) with its own real FFT in `nxs-dsp`. Freeze holds a moment from an averaged, transient-free capture with identity-locked phases (±0.004 cent, 0.07 dB AM over a minute); Smear holds each bin as a decaying maximum, darker or brighter by Tilt, kept level by a turn-down-only loudness tracker; Blur swells sounds in; Shatter sends seeded copies of each peak region up to ±5 semitones; Transients: Keep lets onsets pass whole. One synthesised phase per bin plus each channel's stored offset keeps stereo images without combing. A frame's work is spread over eight jobs, so a block of 128 costs at most 4.6 % of its time. See its [design](docs/floof/design.md) and [results, misses included](docs/floof/report.md). Its icon: a fluff of a cat, eyes closed, melting into spectrum strands. |
| [Marjaryasana](plugins/marjaryasana) | effect | A delay that does nothing else, for lining tracks up by hand: Audiotool doesn't compensate plugin latency, so a dry copy beside a track through Floof, Final Cat Pro or Cat-a-pult plays early. Type the delay (`54 ms`, `2 s`, `2400 smp`; kept as time or as samples, the other unit shown live) or pick **Match**, which computes each plugin's latency at the current rate from the same code the plugin runs (`nxs_dsp::latency`). Whole samples, bit-exact (null for every block size 1–4096 at three rates); changes crossfade over 20 ms. See its [facts, design and proof](docs/marjaryasana.md). Its icon: a cat arching its back against the sunrise. |
| [Hot Tin Roof](plugins/hot-tin-roof) | instrument | A self-playing rhythm machine for hard, metallic, ever-changing beats: four lanes (kick, snare, a modal metal and a MinBLEP blip), each a Euclidean or drawn loop of its own length and rate, with swing and push. Rolls in closed form that end exactly on their step (accelerating or slowing, synced or in ms, bending pitch into the hit), ranged on rolls measured in music. Mutate, Chance and Roll are hashed from (Seed, bar, lane, step), so the song position alone decides every block: bit-identical at any block size, on rerender and after a jump; Lock freezes a bar. Vary makes every metal hit a different strike within a measured "same sound" bound. Onsets within 1 sample of an independent model, 2,064 hits. See its [facts, design and proof](docs/hot-tin-roof.md). Its icon: a riveted tin cat glowing over a red-hot roof. |

## Quick start

You need Rust (the pinned toolchain in `rust-toolchain.toml` installs itself), Node 18+
and GNU make.

```sh
make            # build, pack and validate every plugin into dist/
make test       # Rust unit tests + end-to-end tests of the packed plugins
make host       # play dist/sine.fmx in the local test host (PLUGIN=name for others)
make help       # everything else
```

Load a `dist/*.fmx` file in Audiotool Studio's dev mode to try it in a real project.

`make host` uses the test host from the `nxs-plugin` agent skill
(`~/.claude/skills/nxs-plugin`; override with `NXS_SKILL=...`).

## Layout

```text
crates/dsp/        nxs-dsp: shared DSP (oscillators, PolyBLEP, MinBLEP, FDN reverb, ADSR, smoothing, SVF, ladder, halfband and short 2× stages, delay, tanh ADAA, f64 ADAA curves (diode, triode, fold) with tables, LR4 crossover, LF glottal tables, SIMD, matched biquads, BS.1770 loudness, true peak, lookahead limiter, glue compressor, 1/3-octave spectrum, every plugin's latency). Pure, safe Rust.
crates/nxs/        nxs: the host bridge (memory map, exports, custom state, UI buffers, envelope params). All unsafe code lives here.
crates/analysis/   nxs-analysis: offline measurements for tests (distortion fingerprints: harmonics, intermodulation, crest, DC; spectral centroid and peak, formants, aliasing, off-grid products, mono sum, clicks, loudness and true peak, lag by cross-correlation, WAV). Never in a plugin's wasm.
ui/nxs-ui.css      the UI kit: layout, control styles, design tokens
ui/nxs-ui.js       the UI kit: params, host messages, custom state, knob, toggle, choice, scope and envelope controls
ui/themes/         one theme per plugin, as CSS custom properties
plugins/<name>/    one plugin: Rust crate, plugin.json (params), ui.html, test.mjs
templates/         what `make new` copies
scripts/           pack.mjs, envelope.mjs, harness.mjs (Node host for tests), new-plugin.mjs, vendor/validate.mjs
tools/             offline tools that need data outside the repo (genre-tables: the corpus statistics; final-cat-pro: measurements)
```

## A new plugin

```sh
make new NAME=noodle-cat     # plugins/noodle-cat + ui/themes/noodle-cat.css
make host PLUGIN=noodle-cat
```

It starts as a working gain effect. From there:

1. **Params** go in `plugin.json`, the single source of truth: the packer writes them into
   the `.fmx` metadata and into the UI. Mirror the ids in `src/lib.rs` (`mod params`) and keep
   `NUM_PARAMS` at the largest id + 1. Plugins that make voices also add an `"envelope"`
   block (or several under `"envelopes"`), which gives them the shared ADSR (see AGENTS.md).
2. **DSP** goes in `src/lib.rs`: implement `nxs::Plugin` (and `nxs::Instrument` for notes).
   Reusable pieces belong in `crates/dsp`.
3. **UI** goes in `ui.html`: mostly markup with `data-nxs-knob="<id>"` and
   `data-nxs-scope="<buffer>"`; the kit does the rest.
4. **Theme** goes in `ui/themes/<name>.css`.
5. **Tests** go in `test.mjs`, using `scripts/harness.mjs`, and natively in `tests/` (see
   `plugins/nyan-vocalist/tests` for measurement-based tests with `nxs-analysis`).
6. **Custom state** (phrases, anything that isn't a param): the UI saves with
   `NXS.state.set(value)`; the DSP reads it in `Plugin::state_changed`, into memory it
   already owns.
7. **Presets** are param sets: list them under `"presets"` in `plugin.json` and apply
   them from the UI (see `plugins/sedere-di-gatto`). The `.fmx` format has no preset
   field.

## How a plugin gets built

```text
plugins/x/src/lib.rs ── cargo (wasm32, release) ──► x.wasm ─┐
plugins/x/plugin.json ──────────────────────────────────────┤
plugins/x/ui.html + ui/nxs-ui.* + ui/themes/x.css ──────────┼─ scripts/pack.mjs ─► dist/x.fmx
                                                            │
                          scripts/vendor/validate.mjs ◄─────┘  (make validate)
```

## Contributing

`main` only moves by fast-forward. Rebase your branch onto `main` and avoid merge commits;
CI rejects pull requests that aren't rebased or that contain merges. In the repository
settings, allow **rebase merging** only.

Run `make check` before pushing; it is what CI runs.

## License

[Apache License 2.0](LICENSE).
