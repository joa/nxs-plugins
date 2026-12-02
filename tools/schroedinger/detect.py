"""Schroedinger's drop detector: detection delay against false alarms, on the tune set.

    <data>/venv/python tools/schroedinger/detect.py

Reads the per-beat features features.py cached (<data>/beats-features/) and
<data>/labels-resolved.json. Prints the curve for each candidate score and the
baselines; writes <data>/detect-tune.json.

The detector, as the plugin would run it:

    score(i)  = f(beat i) - mean f(beats i-4W .. i-1)      (W bars, f in dB)
    fire      at the end of beat i when score(i) >= theta, past the warm-up (4W beats)
              and at least R bars after the last burst (the cat naps)
    land      on the next downbeat after beat i (the assumed landing rule)

Scoring, per drop label (known to about 2 beats):

    hit       a landing within -2 .. +N beats of the drop's downbeat; delay = landing - drop
    trample   a landing inside a labelled build (its start + 2 .. its end - 2 beats)
    false     any other landing, per minute, on drop tracks and on no-drop tracks

Baselines: a burst every P bars from bar 1 (P = 8, 16, 32), and bursts at random
downbeats as often as the detector's (mean of 500 seeded draws).
"""

import json
import os
from pathlib import Path

import numpy as np

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))
W = 8  # bars
R = 8  # bars of nap after a burst
HIT_EARLY = 2  # beats
N_BEATS = 16  # the widest hit window reported
THETAS = np.arange(1.0, 12.01, 0.5)


def score(f, w_beats):
    s = np.full(len(f), np.nan)
    c = np.concatenate([[0.0], np.cumsum(f)])
    for i in range(w_beats, len(f)):
        s[i] = f[i] - (c[i] - c[i - w_beats]) / w_beats
    return s


def landings(s, theta, w_beats):
    out, last = [], -10**9
    for i in range(w_beats, len(s)):
        land = (i // 4 + 1) * 4
        if s[i] >= theta and land - last >= 4 * R:
            out.append(land)
            last = land
    return out


def landings_stateless(s, theta, w_beats, nap_bars):
    """The nap as a window function: fire at beat i if score(i) >= theta and no beat in
    the previous `nap_bars` bars reached theta, whether or not it fired. A function of
    the last W + nap bars only, so two runs agree after that many bars (see the doc)."""
    out = []
    for i in range(w_beats + 4 * nap_bars, len(s)):
        if s[i] >= theta and not np.any(s[i - 4 * nap_bars:i] >= theta):
            out.append((i // 4 + 1) * 4)
    return sorted(set(out))


def evaluate(tracks, land_of, n_beats=N_BEATS):
    hits, delays, tramples, false_drop, false_none, minutes_drop, minutes_none, total = 0, [], 0, 0, 0, 0.0, 0.0, 0
    drops = 0
    for tid, t in tracks.items():
        lands = land_of(tid)
        minutes = t["beats"] / t["bpm"]
        total += len(lands)
        marks = sorted(t["marks"], key=lambda m: m["bar"])
        drop_beats = [(m["bar"] - 1) * 4 for m in marks if m["kind"] == "drop"]
        builds = []
        for i, m in enumerate(marks):
            if m["kind"] == "build":
                end = next((x["bar"] for x in marks[i + 1:] if x["kind"] in ("drop", "end")), m["bar"] + 16)
                builds.append(((m["bar"] - 1) * 4 + 2, (end - 1) * 4 - 2))
        used = set()
        for d in drop_beats:
            drops += 1
            near = [x for x in lands if -HIT_EARLY <= x - d <= n_beats]
            if near:
                hits += 1
                delays.append(near[0] - d)
                used.update(near)
        for x in lands:
            if any(a < x < b for a, b in builds):
                tramples += 1
            elif x not in used:
                if t["class"] == "drop":
                    false_drop += 1
                else:
                    false_none += 1
        if t["class"] == "drop":
            minutes_drop += minutes
        else:
            minutes_none += minutes
    return {
        "hit_rate": hits / drops if drops else None,
        "median_delay_beats": float(np.median(delays)) if delays else None,
        "tramples": tramples,
        "false_per_min_drop_tracks": false_drop / minutes_drop,
        "false_per_min_no_drop": false_none / minutes_none,
        "bursts_per_min": total / (minutes_drop + minutes_none),
        "drops": drops,
    }


def main():
    labels = json.loads((DATA / "labels-resolved.json").read_text(encoding="utf8"))
    tracks = {}
    for tid, t in labels.items():
        if t["role"] != "tune":
            continue
        f = dict(np.load(DATA / "beats-features" / f"{tid}.npz"))
        tracks[tid] = {**t, "features": f, "beats": len(f["loudness"])}

    results = {"W_bars": W, "R_bars": R, "curves": {}, "baselines": {}}
    for name in ("high", "loudness"):
        scores = {tid: score(t["features"][name], 4 * W) for tid, t in tracks.items()}
        curve = []
        for theta in THETAS:
            r = evaluate(tracks, lambda tid: landings(scores[tid], theta, 4 * W))
            r["theta_db"] = float(theta)
            curve.append(r)
        results["curves"][name] = curve
        print(f"\n{name}.rel{W}: theta dB | hit rate (within {N_BEATS} beats) | median delay | tramples | false/min drop tracks | false/min no-drop | bursts/min")
        for r in curve:
            print(f"  {r['theta_db']:4.1f} | {r['hit_rate']:.2f} | {r['median_delay_beats']} | {r['tramples']} | "
                  f"{r['false_per_min_drop_tracks']:.2f} | {r['false_per_min_no_drop']:.2f} | {r['bursts_per_min']:.2f}")

    print("\nStateless nap (after any trigger): score, nap bars, theta | hit | delay | tramples | false/min no-drop | drop tracks | bursts/min")
    results["stateless"] = []
    for name in ("loudness", "high"):
        scores = {tid: score(t["features"][name], 4 * W) for tid, t in tracks.items()}
        for nap in (4, 8, 16, 32):
            for theta in (2.0, 3.0, 4.0, 5.0):
                r = evaluate(tracks, lambda tid: landings_stateless(scores[tid], theta, 4 * W, nap))
                r.update(score=name, nap_bars=nap, theta_db=theta)
                results["stateless"].append(r)
                print(f"  {name:8s} {nap:2d} {theta:.0f} | {r['hit_rate']:.2f} | {r['median_delay_beats']} | {r['tramples']} | "
                      f"{r['false_per_min_no_drop']:.2f} | {r['false_per_min_drop_tracks']:.2f} | {r['bursts_per_min']:.2f}")

    for period in (8, 16, 32):
        r = evaluate(tracks, lambda tid: list(range(0, tracks[tid]["beats"], 4 * period)))
        results["baselines"][f"every {period} bars"] = r
        print(f"\nevery {period} bars: {r}")
    rng = np.random.default_rng(1)
    for target in (0.25, 0.5, 1.0):  # bursts per minute
        draws = []
        for _ in range(500):
            def random_lands(tid, target=target):
                t = tracks[tid]
                n = rng.poisson(target * t["beats"] / t["bpm"])
                return sorted(rng.choice(np.arange(0, t["beats"], 4), size=min(n, t["beats"] // 4), replace=False))
            draws.append(evaluate(tracks, random_lands))
        mean = {k: float(np.mean([d[k] for d in draws if d[k] is not None])) for k in draws[0] if k != "median_delay_beats"}
        results["baselines"][f"random {target}/min"] = mean
        print(f"random {target}/min: {mean}")
    (DATA / "detect-tune.json").write_text(json.dumps(results, indent=1), encoding="utf8")


if __name__ == "__main__":
    main()
