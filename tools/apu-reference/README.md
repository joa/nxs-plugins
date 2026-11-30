# apu-reference

The reference side of Caticom's differential test (`plugins/caticom/tests/reference.rs`).

`make apu-reference` writes Caticom's register logs, then `run.mjs`:

1. downloads Game_Music_Emu 0.6.4 (pinned by sha256) into `target/apu-reference/`;
2. compiles its NES APU, blargg's `Nes_Apu` (Nes_Snd_Emu 0.1.8, LGPL 2.1), with
   `main.cpp` using `clang++` (`CXX` overrides it);
3. renders every log at 48 kHz, with flat equalisation.

The renders are measured into `plugins/caticom/tests/reference.json`, which is
committed. `make check` only compares against that file, so it needs neither the
download nor a C++ compiler.

Only `main.cpp` and `run.mjs` are ours (Apache-2.0). The reference's source is never
committed or distributed: it lives in `target/`, which git ignores.
