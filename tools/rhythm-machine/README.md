# Rhythm machine: Phase 0 raw material

Offline tools for the measurements the rhythm machine's design is based on. Data
stays in `~/data/rhythm-machine`: audio, the candidate list, the pool's paths, onsets
and beats never enter the repo, only numbers derived from them. Tracks are known by
neutral ids (`c00`…), artists by `a00`….

## Transport

```sh
node tools/rhythm-machine/transport-probe.mjs dist/sine.fmx
```

Runs the nxs-plugin skill's test-host worklet in Node with the messages its page
sends, and prints what `process` sees per block (position, tempo, samples per
quarter, playing flag, block size, `reset()` calls).

## Corpus

```sh
python tools/rhythm-machine/select.py <tags.json> <data>/candidates.txt <data>
cargo run --release -p nxs-analysis --example rhythm_corpus -- screen <data>
# write <data>/corpus.txt by the screening rule below
<venv>/python tools/rhythm-machine/beats.py <data>
cargo run --release -p nxs-analysis --example rhythm_corpus -- stats <data>
```

- **Pool.** `select.py` takes at most 6 tracks per artist on the private candidate
  list (artists of drill'n'bass, breakcore and IDM in the local source), 90 s to
  10 min long, with a fixed seed. Nothing is heard before the screen.
- **Screening rule** (fixed before the screen ran): rank the pool by rolls per
  minute as `screen` prints them (rolls of `nxs_analysis::rhythm` with every gap
  under 45 ms, before any tempo is known); take the top tracks, at most 2 per
  artist, until 8 are chosen. A track whose onsets are identical to a higher-ranked
  one is the same recording twice in the collection and is skipped (two such pairs).
- **Beats.** madmom's downbeat tracker in 4/4; bars under 120 BPM are split in two
  (`beats.py` explains why).

## Detector validation

```sh
cargo test --release -p nxs-analysis --lib onsets rhythm partials
cargo run --release -p nxs-analysis --example onsets_validate -- <scratch dir>
```
