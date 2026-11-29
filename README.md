# nxs-plugins

Audio plugins for [Audiotool](https://audiotool.com), written in Rust and shipped as NXS
`.fmx` files: WebAssembly DSP plus an HTML interface in one file.

Every plugin shares one DSP library and one UI kit, so they all sound careful and look like
siblings: minimal, a little playful, light on the CPU. Each plugin brings its own theme.

| Plugin | Type | What it does |
| --- | --- | --- |
| [Sine](plugins/sine) | instrument | The hello world of DSP. An 8-voice sine with a **Level** knob, an **Alias** knob that fades into a stepped, aliased chip-style sine, and the shared ADSR (free or tempo-synced). A live scope shows the waveform. |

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
crates/dsp/        nxs-dsp: shared DSP (oscillators, ADSR, smoothing). Pure, safe Rust.
crates/nxs/        nxs: the host bridge (memory map, exports, UI buffers, envelope params). All unsafe code lives here.
ui/nxs-ui.css      the UI kit: layout, control styles, design tokens
ui/nxs-ui.js       the UI kit: params, host messages, knob, toggle, scope and envelope controls
ui/themes/         one theme per plugin, as CSS custom properties
plugins/<name>/    one plugin: Rust crate, plugin.json (params), ui.html, test.mjs
templates/         what `make new` copies
scripts/           pack.mjs, envelope.mjs, harness.mjs (Node host for tests), new-plugin.mjs, vendor/validate.mjs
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
   block, which gives them the shared ADSR (see AGENTS.md).
2. **DSP** goes in `src/lib.rs`: implement `nxs::Plugin` (and `nxs::Instrument` for notes).
   Reusable pieces belong in `crates/dsp`.
3. **UI** goes in `ui.html`: mostly markup with `data-nxs-knob="<id>"` and
   `data-nxs-scope="<buffer>"`; the kit does the rest.
4. **Theme** goes in `ui/themes/<name>.css`.
5. **Tests** go in `test.mjs`, using `scripts/harness.mjs`.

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
