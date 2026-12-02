"""Beat grids from a downbeat tracker, to replace grid.py's.

    <data>/venv/python tools/schroedinger/downbeats.py     (needs madmom; see README)

The producer reported that most of grid.py's grids were wrong in two ways: the
downbeat on the wrong beat, and clicks on the off-beat (the onset comb locked onto
hi-hats, which in house music are stronger onsets than the kick). madmom's RNN +
DBN downbeat tracker (Böck, Krebs & Widmer, "Joint beat and downbeat tracking with
recurrent neural networks", ISMIR 2016) models both beats and bar position.

Its beats are then fitted with one constant grid, as the plugin will see a DAW's:
period and phase by least squares over the beats, after dropping beats more than
70 ms off a first fit (fills, beatless intros). The downbeat is the bar position
madmom labels 1 most often, after mapping every beat onto the fitted grid.

Writes <data>/grid-madmom.json, the same fields as grid.json.
"""

import json
import os
import subprocess
from pathlib import Path

import numpy as np
from madmom.features.downbeats import DBNDownBeatTrackingProcessor, RNNDownBeatProcessor

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))
RATE = 44100
OUTLIER_S = 0.07


def decode(path):
    raw = subprocess.run(["ffmpeg", "-v", "quiet", "-i", str(path), "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    return np.frombuffer(raw, dtype=np.float32)


def refine(times, k, keep, cuts):
    """Least squares on the kept beats, re-cutting outliers at each width in turn."""
    for cut in cuts:
        slope, intercept = np.polyfit(k[keep], times[keep], 1)
        residual = times - (intercept + k * slope)
        keep = np.abs(residual) < cut
    return slope, intercept, residual, keep


def fit(beats):
    """A constant grid through tracked beats: (period, phase), outliers dropped.

    Two starts, and the line that keeps more beats within `OUTLIER_S` wins (a
    consensus fit): every beat at once, cut at 70 ms (good when most of the track is
    on one grid), and only beats in steady stretches, cut 250 → 70 ms (good when a
    beatless intro would pull the first line away from the real beats)."""
    times = beats[:, 0]
    period = np.median(np.diff(times))
    # Number the beats from one to the next, not from the first: rounding the
    # distance from the first beat by a slightly wrong period miscounts late beats.
    k = np.concatenate([[0], np.cumsum(np.maximum(1, np.round(np.diff(times) / period)))])
    ibi = np.diff(times)
    steady = np.abs(ibi / period - 1) < 0.03
    steady = np.concatenate([[False], steady]) & np.concatenate([steady, [False]])
    candidates = [
        refine(times, k, np.ones(len(times), bool), [OUTLIER_S] * 3),
        refine(times, k, steady, [0.25, 0.15, 0.1, OUTLIER_S, OUTLIER_S]),
    ]
    slope, intercept, residual, keep = max(candidates, key=lambda c: c[3].sum())
    return slope, intercept, k, residual, keep


def main():
    rnn = RNNDownBeatProcessor()
    dbn = DBNDownBeatTrackingProcessor(beats_per_bar=[4], fps=100)
    old = json.loads((DATA / "grid.json").read_text(encoding="utf8"))
    corpus = json.loads((DATA / "corpus.json").read_text(encoding="utf8"))
    used = {t["id"] for t in corpus["tracks"] if t["role"] in ("tune", "held-out")}
    out = {}
    for mp3 in sorted((DATA / "audio").glob("*.mp3")):
        tid = mp3.stem
        if tid not in used:
            continue
        cache = DATA / "beats" / f"{tid}.npy"
        if cache.exists():
            beats = np.load(cache)
            y_len = None
        else:
            y = decode(mp3)
            y_len = len(y)
            beats = dbn(rnn(y))  # rows: time (s), position in bar (1..4)
            cache.parent.mkdir(exist_ok=True)
            np.save(cache, beats)
        period, intercept, k, residual, keep = fit(beats)
        # Bar position of each grid beat index, by madmom's vote.
        votes = np.zeros(4)
        for kk, pos, ok in zip(k, beats[:, 1], keep):
            if ok:
                votes[int((kk - (pos - 1)) % 4)] += 1
        phase = int(np.argmax(votes))  # grid index ≡ phase (mod 4) is a downbeat
        first = intercept + phase * period
        while first - 4 * period >= 0:
            first -= 4 * period
        while first < 0:
            first += 4 * period
        g = {
            "bpm": round(60.0 / period, 3),
            "first_downbeat": round(float(first), 4),
            "inliers": round(float(keep.mean()), 3),
            "residual_p90_ms": round(float(np.percentile(np.abs(residual[keep]), 90) * 1000), 1),
            "downbeat_agreement": round(float(votes.max() / votes.sum()), 3),
            "duration": old[tid]["duration"] if tid in old else round(y_len / RATE, 2),
            "strip": old[tid]["strip"] if tid in old else [],
            "strip_first": old[tid]["first_downbeat"] if tid in old else 0,
            "strip_bpm": old[tid]["bpm"] if tid in old else 0,
        }
        out[tid] = g
        was = old.get(tid, {})
        print(tid, "bpm", g["bpm"], "(was", was.get("bpm"), ") first", g["first_downbeat"], "(was",
              was.get("first_downbeat"), ") inliers", g["inliers"], "p90", g["residual_p90_ms"], "ms, downbeat vote",
              g["downbeat_agreement"])
    (DATA / "grid-madmom.json").write_text(json.dumps(out), encoding="utf8")


if __name__ == "__main__":
    main()
