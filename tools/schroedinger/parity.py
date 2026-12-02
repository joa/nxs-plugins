"""The plugin's own detector against the study's, and the held-out proof.

    <data>/venv/python tools/schroedinger/parity.py            (tune tracks: parity)
    <data>/venv/python tools/schroedinger/parity.py --held-out --agreed   (proof 1, once)

Runs `cargo run --example landings` (the plugin's code, natively) over each track,
with a transport through the track's grid, and scores its landings with detect.py's
evaluate(). On the tune set it also prints the study's detector (detect.py, the same
operating point) beside it: the plugin must reproduce it before the held-out run.

Writes <data>/parity-<role>.json.
"""

import json
import subprocess
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import detect  # noqa: E402

DATA = detect.DATA
RATE = 48000
REPO = Path(__file__).resolve().parents[2]


def raw(tid):
    path = DATA / "raw" / f"{tid}.f32"
    if not path.exists():
        path.parent.mkdir(exist_ok=True)
        data = subprocess.run(["ffmpeg", "-v", "quiet", "-i", str(DATA / "audio" / f"{tid}.mp3"), "-ac", "2", "-ar",
                               str(RATE), "-f", "f32le", "-"], capture_output=True, check=True).stdout
        path.write_bytes(data)
    return path


def plugin_landings(tid, t, appetite=4.0, memory=1):
    out = subprocess.run(["cargo", "run", "-q", "--release", "-p", "nxs-schroedinger", "--example", "landings", "--",
                          str(raw(tid)), str(RATE), str(t["bpm"]), str(t["first_downbeat"]), str(appetite), str(memory)],
                         capture_output=True, check=True, text=True, cwd=REPO).stdout.split()
    return [int(x) for x in out]


def main():
    held_out = "--held-out" in sys.argv
    if held_out and "--agreed" not in sys.argv:
        sys.exit("The held-out run is proof 1: run it once, with --agreed, after the thresholds are fixed.")
    role = "held-out" if held_out else "tune"
    labels = json.loads((DATA / "labels-resolved.json").read_text(encoding="utf8"))
    tracks = {}
    for tid, t in sorted(labels.items()):
        if t["role"] != role:
            continue
        beats = int((t["duration"] - t["first_downbeat"]) * t["bpm"] / 60)
        tracks[tid] = {**t, "beats": beats}
    landings = {}
    for tid, t in tracks.items():
        landings[tid] = [b for b in plugin_landings(tid, t) if 0 <= b < t["beats"]]
        print(tid, "plugin lands on", landings[tid])
    result = {"role": role, "plugin": detect.evaluate(tracks, lambda tid: landings[tid]), "landings": landings}
    print("\nplugin:", result["plugin"])
    if held_out:
        # Proof 1 as agreed (docs section 8): hits within N = 8 beats, 0 tramples,
        # Y <= 1/min, and at least 3x a random rule at the same burst rate.
        within = detect.evaluate(tracks, lambda tid: landings[tid], n_beats=8)
        rate = within["bursts_per_min"]
        rng = np.random.default_rng(1)
        draws = []
        for _ in range(2000):
            def random_lands(tid):
                t = tracks[tid]
                n = rng.poisson(rate * t["beats"] / t["bpm"])
                return sorted(rng.choice(np.arange(0, t["beats"], 4), size=min(n, t["beats"] // 4), replace=False))
            draws.append(detect.evaluate(tracks, random_lands, n_beats=8)["hit_rate"])
        random_hit = float(np.mean(draws))
        verdicts = {
            "1a tramples == 0": within["tramples"] == 0,
            "1b hit within 8 beats >= 1/3": within["hit_rate"] >= 1 / 3 - 1e-9,
            "1b hit >= 3x random": within["hit_rate"] >= 3 * random_hit,
            "1c false/min no-drop <= 1.0": within["false_per_min_no_drop"] <= 1.0,
        }
        result.update(within8=within, random_hit_rate=random_hit, verdicts=verdicts)
        print("within 8 beats:", within)
        print("random at the same rate: hit", round(random_hit, 3))
        for k, v in verdicts.items():
            print(("PASS " if v else "MISS ") + k)
    if not held_out:
        study = {}
        for tid, t in tracks.items():
            f = dict(np.load(DATA / "beats-features" / f"{tid}.npz"))
            s = detect.score(f["loudness"], 4 * detect.W)
            study[tid] = detect.landings_stateless(s, 4.0, 4 * detect.W, 4)
            print(tid, "study lands on ", study[tid])
        result["study"] = detect.evaluate(tracks, lambda tid: study[tid])
        print("study: ", result["study"])
    (DATA / f"parity-{role}.json").write_text(json.dumps(result, indent=1), encoding="utf8")


if __name__ == "__main__":
    main()
