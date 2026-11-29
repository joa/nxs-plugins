# AGENTS.md

Guidance for coding agents (and humans) working in this repository. Read README.md first for
the layout and commands.

## What this is

A monorepo of NXS plugins for Audiotool. A plugin is one `.fmx` file: gzipped, base64-encoded
wasm DSP and HTML UI, plus a param list. The host contract is strict, and mistakes either
fail upload or fault the device at runtime.

**The contract is the authority.** It ships with the `nxs-plugin` agent skill
(`~/.claude/skills/nxs-plugin/references/contract.md`). Read it before changing anything in
`crates/nxs`, `scripts/pack.mjs` or a plugin's exports, and when a bug report touches host
behaviour, find the contract section first.

## Principles

1. **Humans must be able to read the code.** Prefer the obvious version. Name things after
   what they mean in audio terms. Explain *why* in comments, not *what*. Small diagrams in
   doc comments are welcome.
2. **One visual language.** Every plugin uses the UI kit (`ui/nxs-ui.*`). Plugin-specific
   looks go in a theme (`ui/themes/<name>.css`) that only overrides the kit's custom
   properties and adds decoration under `.nxs-theme-<name>`. Don't fork the knob.
   The language is lightly skeuomorphic: panels are faceplates, displays
   (`.nxs-display`) are recessed glass, knobs are lit caps with an LED ring, buttons
   are raised and light an LED when on. Depth comes from static gradients and shadows
   only (no images, nothing animated); themes tune it through `--nxs-cap-*`,
   `--nxs-highlight`, `--nxs-shadow` and `--nxs-glass`.
3. **It runs inside a DAW.** CPU and memory belong to the user's project.

## Rules

### Voices need the shared ADSR

Every plugin that generates voices (instruments, or anything that starts sounds on notes)
must have an ADSR envelope, and it must be the shared one:

- **Params:** add `"envelope": { "base": <first free id>, ...defaults }` to `plugin.json`.
  The packer expands it into eight params: Attack, Decay, Sustain, Release, Sync, and
  Attack/Decay/Release as note lengths (`scripts/envelope.mjs`). Don't declare them by hand.
- **DSP:** read the block with `nxs::EnvelopeParams::at(base).read(host, sample_rate)`, once
  per block, into one shared `nxs_dsp::Adsr`. Give each voice an `nxs_dsp::Envelope`. With
  Sync on, times are note lengths at the song tempo; with Sync off, they are seconds.
- **UI:** put `<div class="nxs-panel" data-nxs-envelope></div>` in `ui.html`. It draws the
  curve, the four knobs and the Sync pill. Don't build a custom one; restyle it in the theme.
- Allow for the block's 8 ids in `NUM_PARAMS` (`base + nxs::envelope::COUNT`).

### DSP (Rust)

- All `unsafe` code lives in `crates/nxs`. Plugins and `crates/dsp` stay safe.
- Allocate in `Plugin::new` only. `process` must not allocate, lock or grow memory.
- Handle any block size from 1 to 4096. Write every output sample. Never output NaN or
  infinity: the host treats that as a fault and disables the device.
- Smooth params that would otherwise step audibly (`nxs_dsp::Smoothed`).
- Param ids in `src/lib.rs` must match `plugin.json`; `NUM_PARAMS` = largest id + 1.
- Never write to host memory (params, transport, sidechain). `nxs::Host` only reads it.
- Instruments clear voices in `reset()`.
- Note lengths (`DIVISIONS`) live in both `crates/nxs/src/envelope.rs` and
  `scripts/envelope.mjs`. Change both; a Rust test fails if they differ.
- Shared, host-independent code goes in `crates/dsp`, with unit tests.
- Custom state is read only in `Plugin::state_changed` (it runs on the audio thread),
  into buffers allocated in `new`. Never allocate there: the harness fails on growth.
- SIMD (`simd128`, Wasm 2.0) is enabled for the wasm build. Use `nxs_dsp::simd::F4`,
  never raw intrinsics in plugins; it falls back to arrays natively.
- Claims about sound need measurements: `crates/analysis` (formants, aliasing, clicks)
  and a test with a stated threshold. Validate any new analyser on signals with known
  answers first.

### Build

- Always build wasm with `--release` (`make`). Debug builds fail upload.
- Don't set `strip = true` or remove the name section; upload uses it to find the stack pointer.
- Keep the linker flags in `.cargo/config.toml` (stack first, data above 131076). They
  implement the NXS memory map.
- Only Wasm 2.0 features are allowed. `pack.mjs` checks the module's `target_features` and
  fails on anything newer (relaxed SIMD, tail calls, atomics, ...). If a toolchain bump
  trips it, disable the feature instead of widening the allowlist.
- Don't use wasm-bindgen or Emscripten. Don't add imports beyond the contract's `env.*`.
- Don't edit `scripts/vendor/validate.mjs`. It is an unmodified copy of the skill's
  validator; to update it, copy the skill's version over it.

### UI

- One self-contained document: no external URLs, fonts or images (use inline SVG, `data:`).
- Layout is 800×600 CSS px, shown at half size in Studio. Design at 2x (24px text reads as 12px).
- Nothing animates while nothing changes. No idle `requestAnimationFrame` loops. Redraw on
  param changes and buffer arrivals only.
- Drags: `begin()` → `set()`… → `end()` (one undo step). Wheel, keys and double-click
  reset are single `set()` calls.
- Kit controls: `data-nxs-knob` (with `data-nxs-invert`, `data-nxs-label`),
  `data-nxs-toggle`, `data-nxs-choice`, `data-nxs-envelope`, `data-nxs-scope`; custom
  state through `NXS.state`.
- Exposed buffers: at most 16, 2048 floats in total per plugin.

## Workflow

1. Change code.
2. `make check`, which runs fmt, clippy (native and wasm), unit tests, pack, validate and
   the end-to-end tests. It must pass.
3. For audible or visual changes, run `make host PLUGIN=<name>` and look at the terminal:
   it reports faults and runtime rule violations with their contract section.
4. Done means: `VALID`, tests green, a clean test-host terminal, and the UI rendering
   without console errors.

## Git

- `main` is fast-forward only. Rebase, never merge. CI fails PRs that contain merge
  commits or aren't rebased on `main`.
- Small, focused commits with imperative subjects ("Add stepped sine to nxs-dsp").
- Don't commit `dist/` or `target/`.
