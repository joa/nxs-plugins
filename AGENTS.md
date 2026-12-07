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
  A second envelope (a filter envelope, say) is another shared block: list them under
  `"envelopes": [{ "base", "title", "prefix", ...defaults }, ...]` instead. The prefix
  keeps param names unique ("Filter Attack"); the title heads the block in the UI.
  `"loop": true` adds a ninth param, Loop (base+8): a held key cycles attack and decay.
  Read it with `EnvelopeParams::at(base).looping()`.
- **DSP:** read the block with `nxs::EnvelopeParams::at(base).read(host, sample_rate)`, once
  per block, into one shared `nxs_dsp::Adsr`. Give each voice an `nxs_dsp::Envelope`. With
  Sync on, times are note lengths at the song tempo; with Sync off, they are seconds.
- **Show where the voices are.** Every envelope shows its stages and the sound moving
  through them: expose an `nxs::EnvelopeView` (buffer `env-<base>`) in `new` and call
  `show(slot, &envelope, &adsr)` for every voice slot once per block or control chunk.
  The kit then lights the stage each voice is in and draws a marker where it is.
- **UI:** put `<div class="nxs-panel" data-nxs-envelope></div>` in `ui.html` (with several
  blocks, `data-nxs-envelope="<base>"`). It draws the curve, the four knobs and the Sync
  (and Loop) pills. Don't build a custom one; restyle it in the theme.
- Allow for each block's 8 (or 9) ids in `NUM_PARAMS`.

### LFOs are shared blocks

Every LFO is the shared block, so each one has Sync and Retrigger:

- **Params:** list it under `"lfos": [{ "base", "title", "prefix", "rate", "min", "max",
  "step", "rateSync", "shape", "delay", "fade", "phase", "smooth", "unipolar" }]`. The
  packer (`scripts/lfo.mjs`) expands it into ten params: Rate (Hz), Sync, Rate (sync)
  as a note length, Retrigger, Shape (triangle, sine, square, saw up, saw down, S&H),
  Delay, Fade In, Phase, Smooth and Polarity.
- **DSP:** read it with `nxs::LfoParams::at(base).read(host)`; run phases with
  `nxs_dsp::lfo::Lfo` (`value(shape, phase_offset)`), and per voice an
  `nxs_dsp::lfo::Onset` for Delay and Fade In; `LfoSettings::smoothing` and `polarise`
  do the rest. Free running and synced, follow `LfoSettings::song_phase` while the
  transport plays. With Retrigger, each voice runs its own phase from 0 at note-on.
  Expose an `nxs::LfoView` (`lfo-<base>`) with each voice's phase and output.
- **UI:** `<div data-nxs-lfo="<base>"></div>` has two tabs. Wave: the wave as it plays,
  with a marker per voice, the shape buttons, Rate and Sync. More: Delay, Fade In,
  Phase, Smooth, Retrig and Uni. Depth knobs are the plugin's own, beside it.
- Nyan Vocalist's vibrato stays a plain vibrato by decision: its 4–7 Hz range comes from
  the singing literature, and sync or other shapes would leave it.

### Show modulation on the knob

A param that an envelope or LFO moves (a cutoff, a pulse width) shows where it is right
now: expose a buffer `modulation` of `[id, plain, id, plain, ...]` for the newest
sounding voice (id −1 for an empty slot, all −1 in silence). The knob draws a thin arc
from its setting to that value, and a dot at the end.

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
- CPU budgets hold on the development machine, in `make check`. Timing on a CI runner
  measures the machine more than the plugin, so wrap a budget in `cpuLimit` and print
  with `reportCpu` (`scripts/harness.mjs`): on CI only 5× the budget fails, and the
  numbers go in the job summary.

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

### Effects have a bypass

Every effect has a Bypass param (`"choices": ["Off", "On"]`, default Off) and a toggle for it
in the header (`<button data-nxs-toggle="<id>"></button>`):

- Bypassed, it plays the input delayed by the plugin's own latency, so switching compares
  sound and never timing, and it crossfades (about 20 ms) so the switch can't click.
- Presets never change it: the preset code skips Bypass, like Preset itself.
- The host's own bypass is no substitute: it isn't in the plugin's UI, and it drops the
  latency, so the comparison jumps in time.

### UI

- One self-contained document: no external URLs, fonts or images (use inline SVG, `data:`).
  A plugin's own script beside `ui.html` (`<script src="name.js"></script>`) is inlined
  by the packer, so node tests can load the same file.
- Files the user picks or drops (Final Cat Pro's reference track) are read in the UI,
  on their machine, and never uploaded; only measurements go into the custom state.
- Layout is 800×600 CSS px, shown at half size in Studio. Design at 2x (24px text reads as 12px).
- The header is the same everywhere: an inline `<svg class="nxs-logo">` and the name
  (`<h1 class="nxs-title" data-nxs-text="name">`), then any controls the plugin puts there.
  One compact row (56 px); no tagline. The packer fails without a logo or with a tagline.
- Every plugin has an icon: `plugins/<name>/icon.png`, 260×260 px, drawn from
  `plugins/<name>/icon.svg`. It is shown as a square, at 260×260 and as small as
  44×44, so:
  - fill the square edge to edge; never draw a circle (or a round badge) inside it;
  - keep it bold enough to read at 44×44: one big subject, few details, strong
    contrast;
  - make it part of the family: every plugin but Sine is a cat plugin, so the icon
    shows that plugin's cat in its theme's colours;
  - make it the best icon in the overview: crafted, not clip art.
  The header logo is the same artwork: put `<!-- @nxs-icon -->` where the logo goes
  in `ui.html` and the packer inlines `icon.svg` as `<svg class="nxs-logo">`, so the
  plugin and its icon look the same everywhere. Re-render `icon.png` from the SVG
  whenever it changes.
- Anything that shows data and takes no input (meters, scopes, spectra, pictures that
  move with the sound) sits in a `.nxs-display`: the kit's glass, with bezel, scanlines
  and reflection, so it never reads as a control.
- Nothing jumps. No control, panel or text may move or change size when a value, a
  mode (Sync, Loop, a tab) or a preset changes. Reserve room for the widest content
  (knob readouts already do), and swap alternatives in place: stack them in one grid
  cell and hide the unused one with `visibility`, never `display: none`, beside other
  controls. The kit's free and synced knobs work this way (`.nxs-sync-slot`).
  `scripts/ui-layout-check.js` reports anything that moves between value extremes and
  Sync states.
- Nothing animates while nothing changes. No idle `requestAnimationFrame` loops. Redraw on
  param changes and buffer arrivals only.
- Draw in frames: store a value when it arrives (`onChange`, `onBuffer`, state), then
  draw with `NXS.frame(draw)`, which runs `draw` once before the next paint however
  often it is queued. A burst of automation or a preset is then one redraw, not one
  per message. The kit already drops buffers equal to the last one of their name.
  Write only what changed, keep elements instead of rebuilding them, and read layout
  (`clientWidth`, `getBoundingClientRect`) in a `ResizeObserver` or when a gesture
  starts, never while drawing. Draw static, expensive pictures once into a canvas of
  their own and copy it (Cathulhu's model).
- Drags: `begin()` → `set()`… → `end()` (one undo step). Wheel, keys and double-click
  reset are single `set()` calls.
- Knob sizes: default for a plugin's main controls, `data-nxs-size="small"` for dense
  sections, and `"mini"` for the shared blocks (envelopes and LFOs use it themselves).
  Those are generic pieces, so they stay compact; give knobs that belong with them (an
  envelope's range, an LFO's depths) `"mini"` too. Nyan Vocalist uses mini for all of
  its knobs by decision: they sit beside its envelope, and its stage needs the room.
  So does Caticom, by decision: the whole chip, its macros, two envelopes and two LFOs
  share the 800×600 page.
- Kit controls: `data-nxs-knob` (with `data-nxs-invert`, `data-nxs-label`),
  `data-nxs-toggle` (with `data-nxs-label`), `data-nxs-choice` (with
  `data-nxs-labels="A|B"` for short button labels), `data-nxs-menu` (many choices: one
  compact face, a grid overlay; `data-nxs-notes="i:why|..."` dims choices),
  `data-nxs-envelope`, `data-nxs-lfo` (both with `data-nxs-layout="row"` to put the
  screen beside the knobs), `data-nxs-scope` (`data-nxs-scale="auto"` scales a quiet
  trace to fill the glass), `data-nxs-tabs` (panes on tabs, stacked in one cell so
  nothing jumps; `data-nxs-live` lights a tab while its block is in use) and
  `data-nxs-sequence` (a tracker macro kept in custom state, `NXS.sequence(key)`);
  `NXS.field(element, { text, commit, step })` (a typed value, Marjaryasana's delay);
  custom state through `NXS.state`.
- Factory presets: the `.fmx` format has none. List them under `"presets"` in
  `plugin.json` (`{ name, about, values: { "<param name>": plain } }`); the packer hands
  them to the UI as `NXS.plugin.presets`, and the UI applies one as one `set()` per
  param.
- Exposed buffers: at most 16, 2048 floats in total per plugin.

### Descriptions

Every plugin has a `plugins/<name>/description.md`. It is written for the people who
make music with the plugin, not for the people who build it.

- **Who reads it.** Music producers: they make tracks at home, some of them
  semi-professionally, and few are trained audio engineers. Many are young. Write for
  them, and don't talk down to them.
- **Start with the idea.** Say what the plugin is for and what it sounds like: the kind
  of music you make with it, and the part it plays in a track (a lead, a pad, the final
  polish on a beat).
- **Use their words.** If a producer wouldn't say a term, explain it in a few plain
  words or leave it out (formant, BBD, true peak, LUFS). Don't name old hardware,
  famous studios, engineers or papers that most readers won't know, such as a vintage
  synth model. Describe the sound instead.
- **No developer content.** Leave out param ids, DSP, measurements, tests and file
  names; those go in `docs/`. Don't promise more than the plugin does.
- **Keep it short.** Use a title, one or two sentences that sell the idea, then short
  sections or bullets on how to use it and what to try first. Update it whenever the
  plugin changes in a way a user would notice.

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
