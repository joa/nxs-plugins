# Schrödinger: raw material

Offline tools for the measurements Schrödinger's design is based on. Data stays in
`~/data/schroedinger` (override with `SCHROEDINGER_DATA`): audio, names, labels and
renders never enter the repo, only numbers derived from them.

## Corpus and labels

```sh
python tools/schroedinger/select.py <tags.json>            # fixes the corpus and its split
<venv>/python tools/schroedinger/grid.py                    # beat grids, decoded audio
node tools/schroedinger/sheet.mjs                           # writes <data>/sheet.html
```

- `select.py` picks 8 tracks with builds and drops and 4 without (plus spares) from
  tags and durations alone. The seeded split, fixed before any audio is read, is
  6 + 2 to tune and 2 + 2 held out. A spare that replaces a track takes its slot and
  its split.
- `grid.py` fits a constant grid to each track's onset envelope. Tracks whose
  local phase drifts by more than 40 ms (90th percentile over 16-beat windows) are
  swapped for a spare of their class. One no-drop track with a live drummer was
  swapped this way.
- `grid.py` also scores the comb at ×2, ÷2, ×3/2 and ×2/3 of each fitted tempo. A
  related tempo that collects at least 90 % of the score shows as a hint in the sheet.
  Faster combs also pick up off-beats, so the hint is for the ears to settle.
- The sheet hides the split, so labels are made blind to it. It also lists the spares
  that fit a constant grid. If a track doesn't belong in its class, untick "belongs"
  and label the first spare of that class (in id order) instead: it takes the
  track's slot and its split.
- Labels are times on the decoded copies in `<data>/audio/`, which is the timeline the
  feature study must read (not the originals, whose decoders may pad differently).

### After labelling: downbeat grids and resolved labels

The producer labelled once and reported that most of the sheet's grids were wrong (the
"one" on the wrong beat, clicks on the off-beat). Labels keep their times, so:

```sh
# madmom from its GitHub master (the PyPI release predates Python 3.12), in a venv
# in the data folder: python -m venv <data>/venv; pip install "numpy<2" scipy cython
# mido "setuptools<81"; pip install --no-build-isolation "madmom @ git+https://github.com/CPJKU/madmom"
<data>/venv/python tools/schroedinger/downbeats.py   # <data>/grid-madmom.json
python tools/schroedinger/resolve.py                 # <data>/labels-resolved.json
```

- `downbeats.py` fits a constant grid to madmom's beats and takes the downbeat from
  its bar positions. On t01, the one grid the producer corrected by hand, it lands
  within 1 ms of that correction.
- `resolve.py` moves every mark to the nearest downbeat of that grid and records
  its uncertainty (half a sheet bar). `labels.json` stays as the producer saved
  it; deletions they asked for are in `corrections.json`.
- Classes come from the labels, not the tags: a tagged "drop" track labelled as
  not fitting, with no marks, is a no-drop track, and the reverse. The tune and
  held-out roles stay as the seeded split fixed them.

### Feature study and detector

```sh
<data>/venv/python tools/schroedinger/features.py   # per-track AUCs, tune set only
<data>/venv/python tools/schroedinger/detect.py     # delay vs false alarms, baselines
```

Held-out tracks are refused until the thresholds in `docs/schroedinger.md` are agreed.
The results are in `docs/schroedinger.md`.

### Labelling (about 3 minutes a track)

Open `~/data/schroedinger/sheet.html` in Chrome.

1. **Grid.** Press Space and listen for a few bars: the high click must land on
   every "one". If it is off by a beat, use `[` or `]`. If the clicks are half or
   double the beat, or feel like triplets against it, use ÷2, ×2, ×3/2 or ×2/3 (the
   page says when one of those also fits). Then tick the box. Judge which beat is
   the one, and the tempo; don't judge milliseconds. The grid's phase comes from the
   analysis, and how the clicks sit depends on your audio output's latency.
2. **Bars.** Click the loudness strip to jump around. Press **B** where a build
   starts, **D** on a drop, **E** where a build ends without a drop, and **G** where
   a hand-made glitch edit starts. For each edit, set its length in beats and its
   kind in the table.
3. Tick "belongs in its class" (or say why not in the note) and "labelled".
4. **Save labels.json** into `~/data/schroedinger`. The sheet also keeps your
   work in the browser as you go.

## Tape physics

Put recordings of real stops and spin-ups in `~/data/schroedinger/tape/`, as WAV
at 44.1 or 48 kHz. Pitch is tracked from them, so a steady, simple tone on the
medium is best (a held note, or better a test tone).

- **Turntable**, at 33 and 45 rpm, 3 takes each:
  - stop by power off (the platter coasts);
  - stop with the brake or the stop button, if it has one;
  - stop by hand on the platter;
  - spin-up from rest with start.
- **Tape** (a cassette deck or reel-to-reel), 3 takes each:
  - stop;
  - pull the power while playing;
  - spin-up.
- Leave 2 s of steady playing before each event and 2 s after it. Name the files
  `turntable-33-poweroff-1.wav` and so on.

## Host probe

A throwaway effect that measures what the contract doesn't fix: the sidechain
offset, whether `process` runs while stopped, where a server render starts, block
sizes, resets and loop jumps. It isn't a plugin; it is packed to `target/`.

```sh
cargo build --release --target wasm32-unknown-unknown -p schroedinger-probe
node tools/schroedinger/probe/pack.mjs          # target/schroedinger-probe.fmx
node --test tools/schroedinger/probe/test.mjs   # checks every number in the harness
```

### In Studio

Load `target/schroedinger-probe.fmx` in dev mode and open its UI. Use a project at
120 BPM, and note the project's sample rate.

**A. Sidechain offset.**

1. Make a source of sparse, sharp hits: a drum device playing one rimshot or clap on
   the first beat of each bar, and nothing else.
2. Feed the same source into the probe's main input and its sidechain input. If one
   output can't feed two inputs, use two identical devices with the same pattern.
3. Play 8 bars.
4. Read off:
   - **offset (side − main)**, in samples;
   - **x-corr lag / match** (the match should be above 0.9);
   - **index in block main / side**.

   Expected per the contract: 0 and 0, with the same index.
5. Disconnect the sidechain and play again. **connected** must read "no".
6. Optional: a full drum loop on both inputs. The impulse offset may stay "–", but
   the x-corr lag still applies.

**B. Process while stopped.**

1. Stop the transport and wait 10 s.
2. Read **blocks stopped** and **… per second now**.
3. Close the UI, wait 10 s, and open it again. Does **blocks stopped** grow while the
   UI is closed?

**C. Resets and jumps.**

1. Play from bar 1 for 2 bars, then stop. Read **resets** (expected +1).
2. Set the playhead to bar 17 and play. Read **first block after: playing** and
   **… at position (q)**. Bar 17 is position 64.
3. Loop bars 17–19 and let it go round 3 times. Read **jumps** and **last: from → to
   (q)**: is "from" exactly 72.0000 (the block cut at the loop end)?
4. Change the tempo while it plays. **jumps** should not grow.

**D. Block sizes.** After a minute of play, read **min / max / last** and
**most common / distinct**.

**E. Transport (UI).** Copy the line under "Transport (UI)" and the line under the
title (`__vstOnState`).

**F. Server render.** A render loads no UI, so the probe sends its numbers as audio.

1. Set **Output** to Data.
2. Solo the probe's track, or mute everything else on the master. The data must reach
   the file, and anything mixed on top of it garbles it.
3. Render (export) the whole project as WAV, and save it as
   `~/data/schroedinger/probe/render-full.wav`.
4. If the export can start at bar 17 (a range or a loop region), render that too,
   as `render-17.wav`.
5. If Studio can record or bounce live playback, record from bar 17 as
   `live-17.wav`.
6. Decode each file:

   ```sh
   node tools/schroedinger/probe/decode.mjs ~/data/schroedinger/probe/render-full.wav
   ```

   "No records found" on a render means the server didn't run the probe, or the
   data didn't survive the mix. Say which project settings you used.

7. Output = Clicks makes a click on every quarter (louder on each bar) from the
   song position. In a bounce, that shows whether the position lines up with the
   audio.

Write down every number. In `docs/schroedinger.md` each host fact is marked
*contract*, *measured* (with this probe) or *assumed*.
