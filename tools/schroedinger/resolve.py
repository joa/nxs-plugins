"""Labels as the feature study reads them: on the downbeat grids, with corrections.

    python tools/schroedinger/resolve.py

Reads <data>/labels.json (as the producer saved it, never edited),
<data>/corrections.json, <data>/corpus.json and <data>/grid-madmom.json; writes
<data>/labels-resolved.json and prints how far each mark moved.

A mark was made on the sheet's grid (its bpm and first downbeat are saved with the
labels) and snapped to that grid's nearest bar line. Its time is therefore
`first + beat · 60/bpm` on the sheet's grid. Here it is moved to the nearest
downbeat of the madmom grid. The sheet's grids were often a beat (or half a beat)
off, so a mark is only known to about ±2 beats: the move can't recover more than
that, and the study must allow for it (a tolerance of one bar on every label).
Each mark carries its uncertainty: half a sheet bar, in beats of the new grid (2
beats where the sheet's tempo was right, 3 on t08, where it was at 2/3 tempo).
"""

import json
import os
from pathlib import Path

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))


def main():
    raw = json.loads((DATA / "labels.json").read_text(encoding="utf8"))["labels"]
    corrections = json.loads((DATA / "corrections.json").read_text(encoding="utf8"))
    corpus = json.loads((DATA / "corpus.json").read_text(encoding="utf8"))
    grids = json.loads((DATA / "grid-madmom.json").read_text(encoding="utf8"))
    deleted = {(d["track"], d["kind"], d["beat"]) for d in corrections["delete_marks"]}

    out = {}
    for t in corpus["tracks"]:
        if t["role"] not in ("tune", "held-out"):
            continue
        tid = t["id"]
        label = raw[tid]
        grid = grids[tid]
        beat = 60.0 / grid["bpm"]
        marks = []
        for m in label["marks"]:
            if (tid, m["kind"], m["beat"]) in deleted:
                continue
            seconds = label["first"] + m["beat"] * 60.0 / label["bpm"]
            bar = round((seconds - grid["first_downbeat"]) / (4 * beat))
            snapped = grid["first_downbeat"] + bar * 4 * beat
            # The mark sat on the sheet's nearest bar line, so where it was meant is known
            # to half a sheet bar, counted in beats of the new grid.
            uncertainty = 2 * grid["bpm"] / label["bpm"]
            mark = {"kind": m["kind"], "bar": bar + 1, "seconds": round(snapped, 3),
                    "moved_beats": round((snapped - seconds) / beat, 2), "uncertainty_beats": round(uncertainty, 2)}
            # The same mark twice (a double press) counts once.
            if not any(x["kind"] == mark["kind"] and x["bar"] == mark["bar"] for x in marks):
                marks.append(mark)
        out[tid] = {"class": t["class"], "role": t["role"], "bpm": grid["bpm"],
                    "first_downbeat": grid["first_downbeat"], "duration": grid["duration"], "marks": marks}
        print(tid, t["class"], t["role"], [(m["kind"], m["bar"], m["moved_beats"]) for m in marks])
    (DATA / "labels-resolved.json").write_text(json.dumps(out, indent=1), encoding="utf8")


if __name__ == "__main__":
    main()
