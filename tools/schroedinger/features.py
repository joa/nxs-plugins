"""Schroedinger's feature study: which causal features separate calm, build and drop.

    <data>/venv/python tools/schroedinger/features.py              (tune tracks only)
    <data>/venv/python tools/schroedinger/features.py --held-out   (only once X, N, Y are agreed)

Reads <data>/labels-resolved.json (resolve.py) and the decoded copies in
<data>/audio/, the timeline the labels were made on. Writes <data>/features-tune.json
and prints per-track AUCs. Only numbers derived from it go into the repo.

What the plugin can compute, and nothing else:

- **Per beat, from that beat's samples only.** Every beat is its own short STFT; no
  filter state crosses a beat line. A plugin computing the same can be restarted at
  any bar and agree after W bars (the determinism property).
- **Level-invariant.** The input gain is unknown, so loudness enters only as a
  difference to the mean of the last W bars. Centroid and band shares are ratios.
- **Below the codec.** The copies are 192k MP3s of sources of mixed bit rates, so
  nothing above 12 kHz is used: "high band" is 4-12 kHz.

Features per beat (then means per bar):

    loudness   K-weighted power (BS.1770 curve, applied per STFT bin), dB
    centroid   power-weighted mean frequency, 50 Hz-12 kHz, in octaves re 1 kHz
    flux       mean positive change of log band energies between frames (40 bands)
    onsets     share of frames whose flux exceeds 1.5x the beat's median flux
    high       4-12 kHz share of 50 Hz-12 kHz power, dB
    low        30-150 Hz share of 50 Hz-12 kHz power, dB  (not in the brief: the kick
               and bass that leave in a build and return on a drop)

Derived, causal at the end of bar b with a window of W bars:

    <f>.rel    f(b) - mean f(b-W .. b-1)          (a jump: drop onsets)
    <f>.slope  least-squares slope of f over b-S+1 .. b, per bar  (S = 4, 8: builds)

Targets (bars), with every bar within 1 bar of a mark left out (marks are only
known to 2-3 beats):

    build      from a build mark up to its drop or end mark
    drop       the bar a drop mark starts (an event, not a state)
    calm       every other bar of a drop track, and every bar of a no-drop track

AUCs are per track (the track is the unit; bars within a track are not
independent): "inside a build" (build vs calm) and "a drop just happened" (drop bar vs
calm). A drop is visible at the earliest at the end of its first bar (per bar), or of
its first beat (per beat): both are reported.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

import numpy as np
from scipy.signal import freqz

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))
RATE = 48000
N_FFT = 1024
HOP = 512
TOP_HZ = 12000.0
WINDOWS = (4, 8, 16)
SLOPES = (4, 8)
BASE = ("loudness", "centroid", "flux", "onsets", "high", "low")


def k_weighting_power(freqs):
    """Power gain of the BS.1770 K filter (its 48 kHz biquads) at each frequency."""
    shelf_b = [1.53512485958697, -2.69169618940638, 1.19839281085285]
    shelf_a = [1.0, -1.69065929318241, 0.73248077421585]
    hp_b = [1.0, -2.0, 1.0]
    hp_a = [1.0, -1.99004745483398, 0.99007225036621]
    w = 2 * np.pi * freqs / RATE
    _, h1 = freqz(shelf_b, shelf_a, worN=w)
    _, h2 = freqz(hp_b, hp_a, worN=w)
    return np.abs(h1 * h2) ** 2


FREQS = np.fft.rfftfreq(N_FFT, 1 / RATE)
K_GAIN = k_weighting_power(FREQS)
IN_BAND = (FREQS >= 50) & (FREQS <= TOP_HZ)
HIGH = (FREQS >= 4000) & (FREQS <= TOP_HZ)
LOW = (FREQS >= 30) & (FREQS <= 150)
EDGES = np.geomspace(50, TOP_HZ, 41)
BAND_OF = np.digitize(FREQS, EDGES) - 1  # -1 or 40 = outside
WINDOW = np.hanning(N_FFT).astype(np.float32)
OCTAVES = np.log2(np.maximum(FREQS, 1) / 1000)


def decode(path):
    raw = subprocess.run(["ffmpeg", "-v", "quiet", "-i", str(path), "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    return np.frombuffer(raw, dtype=np.float32)


def beat_features(x):
    """The six features of one beat, from its samples alone."""
    if len(x) < N_FFT:
        x = np.pad(x, (0, N_FFT - len(x)))
    frames = np.lib.stride_tricks.sliding_window_view(x, N_FFT)[::HOP] * WINDOW
    power = np.abs(np.fft.rfft(frames, axis=1)) ** 2 + 1e-12
    total = power[:, IN_BAND].sum()
    k_power = (power * K_GAIN).sum(axis=1).mean()
    centroid = (power[:, IN_BAND] * OCTAVES[IN_BAND]).sum() / total
    bands = np.stack([power[:, BAND_OF == i].sum(axis=1) for i in range(40)], axis=1)
    log_bands = np.log10(bands + 1e-12)
    rise = np.maximum(np.diff(log_bands, axis=0), 0).mean(axis=1) if len(log_bands) > 1 else np.zeros(1)
    onsets = float((rise > 1.5 * np.median(rise) + 1e-9).mean())
    return {
        "loudness": 10 * np.log10(k_power + 1e-12),
        "centroid": float(centroid),
        "flux": float(rise.mean()),
        "onsets": onsets,
        "high": 10 * np.log10(power[:, HIGH].sum() / total + 1e-12),
        "low": 10 * np.log10(power[:, LOW].sum() / total + 1e-12),
    }


def per_beat(y, bpm, first):
    beat = 60.0 / bpm
    n = int((len(y) / RATE - first) // beat)
    rows = []
    for i in range(n):
        a = int(round((first + i * beat) * RATE))
        b = int(round((first + (i + 1) * beat) * RATE))
        rows.append(beat_features(y[a:b]))
    return {f: np.array([r[f] for r in rows]) for f in BASE}


def derive(series, window, slopes):
    """Causal derived features over a per-step series (bars or beats)."""
    out = {}
    for f, v in series.items():
        rel = np.full(len(v), np.nan)
        for i in range(window, len(v)):
            rel[i] = v[i] - v[i - window:i].mean()
        out[f"{f}.rel{window}"] = rel
        for s in slopes:
            sl = np.full(len(v), np.nan)
            t = np.arange(s) - (s - 1) / 2
            for i in range(s - 1, len(v)):
                sl[i] = (t * v[i - s + 1:i + 1]).sum() / (t * t).sum()
            out[f"{f}.slope{s}"] = sl
    return out


def targets(marks, bars):
    """Per bar: 'build', 'drop', 'calm' or None (within a bar of a mark)."""
    label = np.array(["calm"] * bars, dtype=object)
    marks = sorted(marks, key=lambda m: m["bar"])
    for i, m in enumerate(marks):
        if m["kind"] == "build":
            end = next((x["bar"] for x in marks[i + 1:] if x["kind"] in ("drop", "end")), m["bar"] + 16)
            label[m["bar"] - 1:end - 1] = "build"
    for m in marks:
        lo, hi = max(0, m["bar"] - 2), min(bars, m["bar"] + 1)
        label[lo:hi] = None  # bars m-1, m, m+1 (index bar-1 is the marked bar)
    for m in marks:
        if m["kind"] == "drop" and m["bar"] - 1 < bars:
            label[m["bar"] - 1] = "drop"  # the event itself stays
    return label


def auc(pos, neg):
    """P(score of a positive > score of a negative), ties half."""
    pos, neg = np.asarray(pos), np.asarray(neg)
    pos, neg = pos[np.isfinite(pos)], neg[np.isfinite(neg)]
    if len(pos) == 0 or len(neg) == 0:
        return None
    greater = (pos[:, None] > neg[None, :]).mean()
    ties = (pos[:, None] == neg[None, :]).mean()
    return float(greater + 0.5 * ties)


def main():
    held_out = "--held-out" in sys.argv
    labels = json.loads((DATA / "labels-resolved.json").read_text(encoding="utf8"))
    role = "held-out" if held_out else "tune"
    tracks = {k: v for k, v in labels.items() if v["role"] == role}
    if held_out and "--agreed" not in sys.argv:
        sys.exit("Held-out tracks are read only once X, N and Y are agreed: pass --agreed as well.")

    results = {"role": role, "tracks": {}}
    for tid, t in sorted(tracks.items()):
        cache = DATA / "beats-features" / f"{tid}.npz"
        if cache.exists():
            beats = dict(np.load(cache))
        else:
            beats = per_beat(decode(DATA / "audio" / f"{tid}.mp3"), t["bpm"], t["first_downbeat"])
            cache.parent.mkdir(exist_ok=True)
            np.savez(cache, **beats)
        bars_n = len(beats["loudness"]) // 4
        bars = {f: v[:bars_n * 4].reshape(bars_n, 4).mean(axis=1) for f, v in beats.items()}
        label = targets(t["marks"], bars_n)
        track = {"class": t["class"], "bars": bars_n, "counts": {c: int((label == c).sum()) for c in ("build", "drop", "calm")},
                 "auc": {}}
        for w in WINDOWS:
            derived = {**derive(bars, w, SLOPES), **{f"{f}.raw": v for f, v in bars.items()}}
            # Per beat: the drop jump visible after the drop's first beat (rel over W bars of beats).
            beat_rel = derive(beats, 4 * w, ())
            valid = np.arange(bars_n) >= w  # warm-up bars excluded
            for name, v in derived.items():
                if name.endswith(".raw") and w != WINDOWS[0]:
                    continue
                key = name if name.endswith(".raw") else name
                calm = v[(label == "calm") & valid]
                for target in ("build", "drop"):
                    a = auc(v[(label == target) & valid], calm)
                    if a is not None:
                        track["auc"].setdefault(target, {})[key] = a
            for f in BASE:
                v = beat_rel[f"{f}.rel{4 * w}"]
                first_beats = np.array([v[(m["bar"] - 1) * 4] for m in t["marks"] if m["kind"] == "drop"
                                        and (m["bar"] - 1) * 4 < len(v) and m["bar"] - 1 >= w])
                calm_beats = np.concatenate([v[b * 4:(b + 1) * 4] for b in range(bars_n) if label[b] == "calm" and b >= w]) \
                    if (label == "calm").any() else np.array([])
                a = auc(first_beats, calm_beats)
                if a is not None:
                    track["auc"].setdefault("drop-beat", {})[f"{f}.rel{w}bars"] = a
        results["tracks"][tid] = track
        print(tid, t["class"], track["counts"])

    # Summary: per feature, the per-track AUCs (drop tracks for build/drop).
    summary = {}
    for target in ("build", "drop", "drop-beat"):
        names = sorted({n for tr in results["tracks"].values() for n in tr["auc"].get(target, {})})
        rows = []
        for n in names:
            per = [tr["auc"][target][n] for tr in results["tracks"].values() if n in tr["auc"].get(target, {})]
            # AUC 0.5 is chance; below 0.5 the feature separates with the opposite sign.
            rows.append((n, float(np.median(per)), float(np.min(per)), float(np.max(per)), len(per)))
        rows.sort(key=lambda r: -abs(r[1] - 0.5))
        summary[target] = rows
        print(f"\n{target}: feature, median / min / max AUC over tracks (n)")
        for n, med, lo, hi, k in rows[:14]:
            print(f"  {n:22s} {med:.2f}  {lo:.2f} .. {hi:.2f}  ({k})")
    results["summary"] = summary
    (DATA / f"features-{role}.json").write_text(json.dumps(results, indent=1), encoding="utf8")


if __name__ == "__main__":
    main()
