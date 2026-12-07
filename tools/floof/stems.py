"""Picks Floof's six local test excerpts (design §14) from a local music collection.

    python tools/floof/stems.py --tags <scan.json> --out <data dir>

`--tags` is a tag scan of the collection (a JSON list of {path, title, genre,
duration}, as tools/final-cat-pro writes it). For each role, candidates are found by
keyword in title, genre and file name. Each candidate is decoded with ffmpeg, and its
10-second windows are measured. The best window by the role's criterion is kept, as
48 kHz stereo f32 (interleaved) in <out>/<role>.f32, with a local manifest.json.

Nothing this writes goes into the repo: only measurements made on it do (see
plugins/floof/tests/stems.rs). There are no default paths.

The excerpts are cut from finished tracks, so they are excerpts where one part
dominates, not true stems.
"""

import argparse
import json
import os
import re
import subprocess

import numpy as np

RATE = 48000
SECONDS = 10.0
N, HOP = 2048, 512
MAX_CANDIDATES = 12

# role: (keywords, criterion). Each criterion takes a window's features and gives a
# score (higher is better), or None when the window doesn't qualify.
ROLES = {
    "piano": (
        r"piano|nocturne|sonata|prelude|klavier",
        lambda f: -f["flatness"] - 0.5 * f["hits"] if f["onsets"] >= 4 and f["rms_db"] > -35 else None,
    ),
    "pluck": (
        r"music box|harp|kalimba|pluck|marimba|glocken|guitar",
        lambda f: -f["flatness"] + 0.02 * min(f["onsets"], 30) - 0.5 * f["hits"] if f["onsets"] >= 8 and f["rms_db"] > -35 else None,
    ),
    "vocal": (
        r"a ?cap+el+a|acapella",
        lambda f: -f["flatness"] - 0.02 * f["onsets"] - f["silence"] if f["rms_db"] > -35 else None,
    ),
    "pad": (
        r"ambient|drone",
        lambda f: -f["flatness"] - 0.05 * f["onsets"] - f["silence"] if f["rms_db"] > -35 else None,
    ),
    "drums": (
        r"drum|break",
        lambda f: f["hits"] + 0.2 * f["flatness"] if f["rms_db"] > -30 else None,
    ),
    "wide": (
        r"synth|idm|electronica|techno|trance",
        lambda f: -f["correlation"] - f["flatness"] - 0.5 * f["hits"] if f["correlation"] < 0.6 and f["rms_db"] > -35 else None,
    ),
}


def decode(path):
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-f", "f32le", "-ac", "2", "-ar", str(RATE), "-"],
        capture_output=True,
        check=True,
    ).stdout
    return np.frombuffer(raw, dtype=np.float32).reshape(-1, 2)


def features(x):
    """A window's measures: spectral flatness (100 Hz–8 kHz, median over frames),
    onsets (log-flux peaks), broadband hits (onsets wide enough to be drums), L/R
    correlation, RMS and the share of near-silent frames."""
    mono = x.mean(axis=1)
    w = np.hanning(N)
    frames = np.lib.stride_tricks.sliding_window_view(mono, N)[::HOP] * w
    p = np.abs(np.fft.rfft(frames, axis=1)) ** 2 + 1e-12
    k = np.fft.rfftfreq(N, 1 / RATE)
    band = (k >= 100) & (k <= 8000)
    pb = p[:, band]
    flat = np.exp(np.log(pb).mean(axis=1)) / pb.mean(axis=1)
    level = 10 * np.log10(p.sum(axis=1))
    loud = level > level.max() - 40
    db = 10 * np.log10(pb)
    rise = np.maximum(np.diff(db, axis=0), 0)
    flux = rise.mean(axis=1)
    wide = (rise > 6).mean(axis=1)
    thr = np.median(flux) * 1.5 + 1.0
    peaks = (flux[1:-1] > thr) & (flux[1:-1] >= flux[:-2]) & (flux[1:-1] >= flux[2:])
    hits = peaks & (wide[1:-1] > 0.3)
    l, r = x[:, 0].astype(np.float64), x[:, 1].astype(np.float64)
    corr = float((l * r).sum() / np.sqrt((l * l).sum() * (r * r).sum() + 1e-30))
    return {
        "flatness": float(np.median(flat[loud])) if loud.any() else 1.0,
        "onsets": int(peaks.sum()),
        "hits": float(hits.sum()) / SECONDS,
        "correlation": corr,
        "rms_db": float(10 * np.log10((x.astype(np.float64) ** 2).mean() + 1e-30)),
        "silence": float(1 - loud.mean()),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tags", required=True)
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    with open(args.tags, encoding="utf-8") as f:
        tracks = json.load(f)
    os.makedirs(args.out, exist_ok=True)
    manifest = {}
    used = set()
    for role, (keywords, score) in ROLES.items():
        pattern = re.compile(keywords, re.I)
        candidates = [
            t
            for t in tracks
            if t.get("duration", 0) > 30
            and pattern.search(" ".join([t.get("title") or "", t.get("genre") or "", os.path.basename(t["path"])]))
            and t["path"] not in used
        ][:MAX_CANDIDATES]
        best = None
        for t in candidates:
            try:
                x = decode(t["path"])
            except subprocess.CalledProcessError:
                continue
            size, step = int(SECONDS * RATE), int(2.5 * RATE)
            for start in range(0, len(x) - size, step):
                f = features(x[start : start + size])
                s = score(f)
                if s is not None and (best is None or s > best[0]):
                    best = (s, t["path"], start, f, x[start : start + size])
        if best is None:
            print(f"{role}: nothing qualified")
            continue
        s, path, start, f, x = best
        used.add(path)
        x = x / max(1e-9, np.abs(x).max()) * 10 ** (-1 / 20)
        np.ascontiguousarray(x, dtype=np.float32).tofile(os.path.join(args.out, f"{role}.f32"))
        manifest[role] = {"path": path, "start_s": start / RATE, "features": f}
        print(f"{role}: score {s:.3f}, {json.dumps({k: round(v, 3) for k, v in f.items()})}")
    with open(os.path.join(args.out, "manifest.json"), "w", encoding="utf-8") as fh:
        json.dump(manifest, fh, indent=1)


if __name__ == "__main__":
    main()
