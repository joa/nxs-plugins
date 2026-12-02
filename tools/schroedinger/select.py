"""Choose Schroedinger's labelling corpus and fix its split, before any audio is read.

    python tools/schroedinger/select.py <tags.json>

<tags.json> is a tag scan of the local collection (tools/genre-tables/scan_local.py
writes one). Candidates are chosen from tags and duration only: genres where builds
and drops are the norm, and genres with a steady beat where they are rare (to count
false alarms). Each class gets spares, so the producer can swap a track they know is
wrong for the class; a spare takes over its slot, and its split.

The split is fixed here, by a seeded shuffle within each class, so that no feature
can influence it: 6 drop + 2 no-drop tracks to tune, 2 + 2 held out.

Writes <data>/corpus.json. Paths and names stay in the data directory.
"""

import json
import os
import random
import sys
from pathlib import Path

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))
SEED = 20261202

# Genre tags (lower case) per class. Drop: dance music built on builds and drops.
# No drop: a steady beat, but songs that rarely build to a drop.
DROP = {"house", "techno", "trance", "dubstep", "drum & bass", "electronica/dance", "bass",
        "club", "dance", "dance & house", "dance/electronic", "dance & dj", "dubstep/grime",
        "electro", "dance/elektronische musik"}
NO_DROP = {"rock", "hip-hop", "rap", "hip hop / rap", "hip-hop/rap", "reggae", "blues", "folk",
           "pop", "indie", "r&b", "singer/songwriter", "trip hop", "trip-hop"}
COUNTS = {"drop": (8, 4), "no-drop": (4, 3)}  # (slots, spares)
HELD_OUT = {"drop": 2, "no-drop": 2}


def main():
    tags = json.loads(Path(sys.argv[1]).read_text(encoding="utf8"))
    rng = random.Random(SEED)
    pools = {"drop": [], "no-drop": []}
    for t in tags:
        genre = (t.get("genre") or "").strip().lower()
        if "error" in t or not 150 <= t.get("duration", 0) <= 420:
            continue
        if genre in DROP:
            pools["drop"].append(t)
        elif genre in NO_DROP:
            pools["no-drop"].append(t)
    corpus = []
    for cls, (slots, spares) in COUNTS.items():
        pool = sorted(pools[cls], key=lambda t: t["path"])
        rng.shuffle(pool)
        # At most one track per artist, so the corpus isn't one producer's habits.
        chosen, artists = [], set()
        for t in pool:
            a = (t.get("artist") or "").lower()
            if a in artists:
                continue
            artists.add(a)
            chosen.append(t)
            if len(chosen) == slots + spares:
                break
        order = list(range(slots))
        rng.shuffle(order)
        held = set(order[: HELD_OUT[cls]])
        for i, t in enumerate(chosen):
            role = ("held-out" if i in held else "tune") if i < slots else "spare"
            corpus.append({"class": cls, "role": role, "path": t["path"], "genre": t.get("genre"),
                           "artist": t.get("artist"), "title": t.get("title"), "duration": t["duration"]})
    for n, t in enumerate(c for c in corpus if c["role"] != "spare"):
        t["id"] = f"t{n + 1:02d}"
    for n, t in enumerate(c for c in corpus if c["role"] == "spare"):
        t["id"] = f"s{n + 1:02d}"
    DATA.mkdir(parents=True, exist_ok=True)
    out = DATA / "corpus.json"
    if out.exists() and "--force" not in sys.argv:
        sys.exit(f"{out} exists: the split is fixed. Pass --force only to start over.")
    out.write_text(json.dumps({"seed": SEED, "tracks": corpus}, indent=1, ensure_ascii=False), encoding="utf8")
    for cls in COUNTS:
        roles = [c["role"] for c in corpus if c["class"] == cls]
        print(cls, {r: roles.count(r) for r in ("tune", "held-out", "spare")}, f"pool {len(pools[cls])}")


if __name__ == "__main__":
    main()
