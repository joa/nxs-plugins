#!/usr/bin/env python3
"""Pick the candidate pool for Phase 0 and decode it.

    python tools/rhythm-machine/select.py <tags.json> <candidates.txt> <data dir>

- tags.json: the local source's tag scan (Final Cat Pro's tools write it).
- candidates.txt: one artist per line, kept in the data dir, never in the repo.
- data dir: where the pool goes: <data>/pool.json (id -> path, private) and
  <data>/audio/<id>.wav (48 kHz mono, 16 bit).

The pool is at most 6 tracks per artist, between 90 s and 10 min long, drawn with a
fixed seed, so it is chosen before any audio is heard or measured. Which of them
enter the corpus is decided later by a measured feature (screen.rs), not by ear.
Nothing that names a track, an artist or a path is printed or written to the repo.
"""

import json
import random
import subprocess
import sys
from pathlib import Path

SEED = 20261208
PER_ARTIST = 6


def main():
    tags_path, candidates_path, data = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    tags = json.load(open(tags_path, encoding="utf-8"))
    wanted = {
        line.strip().casefold()
        for line in open(candidates_path, encoding="utf-8")
        if line.strip()
    }
    by_artist = {}
    for t in tags:
        artist = (t.get("artist") or "").casefold()
        duration = t.get("duration") or 0
        if artist in wanted and 90 <= duration <= 600:
            by_artist.setdefault(artist, []).append(t)

    rng = random.Random(SEED)
    pool = []
    for artist in sorted(by_artist):
        tracks = sorted(by_artist[artist], key=lambda t: t["path"])
        rng.shuffle(tracks)
        pool += [(artist, t) for t in tracks[:PER_ARTIST]]

    (data / "audio").mkdir(parents=True, exist_ok=True)
    artists = sorted({a for a, _ in pool})
    manifest = {}
    for k, (artist, t) in enumerate(pool):
        track_id = f"c{k:02d}"
        manifest[track_id] = {
            "path": t["path"],
            "artist": f"a{artists.index(artist):02d}",
            "duration": t["duration"],
        }
        out = data / "audio" / f"{track_id}.wav"
        if not out.exists():
            subprocess.run(
                ["ffmpeg", "-v", "error", "-y", "-i", t["path"], "-ac", "1",
                 "-ar", "48000", "-c:a", "pcm_s16le", str(out)],
                check=True,
            )
    (data / "pool.json").write_text(json.dumps(manifest, indent=1), encoding="utf-8")
    print(f"{len(manifest)} tracks from {len(artists)} artists in the pool")


if __name__ == "__main__":
    main()
