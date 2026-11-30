"""Choose the tracks for each genre table and split off held-out artists.

    python tools/genre-tables/select_tracks.py

Reads the FMA metadata and the local collection's tag scan (scan_local.py) from
the data directory (never the repo),
writes <data>/manifest.json and prints how many tracks each genre gets per source.

Rules:
- FMA: tracks of at least 256 kbps (MP3 encoders low-pass lower bitrates around
  16 kHz, which would bias the top bands), clips from fma_large (30 s).
- Local: duplicates removed (same artist and title, or a "(1)" copy), at least 128
  kbps and 60 s. Lower bitrates are kept but their top bands are masked per track
  in build.py, where the cut-off is measured.
- At most MAX_PER_ARTIST tracks per artist per genre, so no artist dominates.
- Held out: an artist is held out everywhere or nowhere, chosen by a hash of its
  name, so validation tracks never share an artist with the table.
"""

import csv
import hashlib
import json
import os
import random
import re
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from genres import FMA, GENRES, HELD_OUT_SHARE, MAX_PER_ARTIST, MAX_PER_GENRE, MIN_TRACKS, LOCAL  # noqa: E402

DATA = Path(os.environ.get("FCP_DATA", Path.home() / "data" / "final-cat-pro"))
FMA_META = Path(os.environ.get("FMA_META", Path.home() / "data" / "fma" / "fma_metadata"))
LOCAL_TAGS = Path(os.environ.get("LOCAL_TAGS", DATA / "local" / "tags.json"))


def digest(text):
    return hashlib.sha1(text.encode("utf8")).hexdigest()


def held_out(artist_key):
    """Deterministic: the same artist is always in the same split."""
    return int(digest("held-out:" + artist_key)[:8], 16) / 0xFFFFFFFF < HELD_OUT_SHARE


def fma_tracks():
    reader = csv.reader(open(FMA_META / "tracks.csv", encoding="utf8"))
    header = [next(reader) for _ in range(3)]
    col = {(a, b): i for i, (a, b) in enumerate(zip(header[0], header[1]))}
    for row in reader:
        if row[col[("set", "subset")]] not in ("small", "medium", "large"):
            continue
        bit_rate = int(row[col[("track", "bit_rate")]] or 0)
        if bit_rate < 256000:
            continue
        genres = json.loads(row[col[("track", "genres")]] or "[]")
        yield {
            "source": "fma",
            "id": int(row[0]),
            "artist": "fma:" + row[col[("artist", "id")]],
            "bit_rate": bit_rate,
            "license": row[col[("track", "license")]],
            "genres": genres,
        }


def local_tracks():
    seen = set()
    for t in json.load(open(LOCAL_TAGS, encoding="utf8")):
        if "error" in t or not t.get("genre"):
            continue
        if t["bit_rate"] < 128000 or t["duration"] < 60:
            continue
        artist = (t.get("artist") or "").strip().lower()
        title = (t.get("title") or "").strip().lower()
        name = re.sub(r"\(\d+\)(?=\.\w+$)", "", Path(t["path"]).name.lower())
        key = (artist, title) if artist and title else ("", name)
        if key in seen:
            continue
        seen.add(key)
        yield {
            "source": "local",
            # Paths stay in the data directory; nothing from here reaches the repo.
            "path": t["path"],
            "id": digest(t["path"])[:12],
            "artist": "local:" + (artist or name),
            "bit_rate": t["bit_rate"],
            "tag": t["genre"].strip().lower(),
        }


def main():
    rng = random.Random(1770)
    by_genre = {g: {"fma": [], "local": []} for g in GENRES}
    fma_index = defaultdict(list)
    for g, ids in FMA.items():
        for i in ids:
            fma_index[i].append(g)
    for t in fma_tracks():
        for g in {g for i in t["genres"] for g in fma_index.get(i, [])}:
            by_genre[g]["fma"].append(t)
    local_index = {tag: g for g, tags in LOCAL.items() for tag in tags}
    for t in local_tracks():
        g = local_index.get(t["tag"])
        if g:
            by_genre[g]["local"].append(t)

    manifest = {}
    print(f"{'genre':14} {'fma':>5} {'local':>5} {'table':>6} {'held':>5}  status")
    for g in GENRES:
        chosen = []
        for source, cap in (("fma", MAX_PER_GENRE), ("local", 10**9)):
            pool = by_genre[g][source]
            rng.shuffle(pool)
            per_artist = defaultdict(int)
            kept = []
            for t in pool:
                if per_artist[t["artist"]] >= MAX_PER_ARTIST:
                    continue
                per_artist[t["artist"]] += 1
                kept.append(t)
                if len(kept) >= cap:
                    break
            chosen += kept
        entries = [{**t, "held_out": held_out(t["artist"])} for t in chosen]
        table = [e for e in entries if not e["held_out"]]
        held = [e for e in entries if e["held_out"]]
        n_fma = sum(e["source"] == "fma" for e in table)
        n_local = sum(e["source"] == "local" for e in table)
        status = "ok" if len(table) >= MIN_TRACKS else ("pooled" if g == "Other" else "THIN")
        print(f"{g:14} {n_fma:5} {n_local:5} {len(table):6} {len(held):5}  {status}")
        manifest[g] = entries
    DATA.mkdir(parents=True, exist_ok=True)
    json.dump(manifest, open(DATA / "manifest.json", "w", encoding="utf8"), indent=1)
    fma_ids = sorted({e["id"] for es in manifest.values() for e in es if e["source"] == "fma"})
    local_ids = {e["id"] for es in manifest.values() for e in es if e["source"] == "local"}
    print(f"unique tracks: {len(fma_ids)} FMA clips to fetch, {len(local_ids)} local files")


if __name__ == "__main__":
    main()
