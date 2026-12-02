"""Beat grids and an overview strip for the labelling sheet.

    <venv>/python tools/schroedinger/grid.py          (needs librosa, numpy; ffmpeg on PATH)

Reads <data>/corpus.json (select.py), decodes every track once into
<data>/audio/<id>.mp3 (neutral names, for the sheet's player) and writes
<data>/grid.json: per track a constant-tempo grid (tempo, first downbeat), how far
the tracked beats drift from it, and a per-beat loudness strip to click through.

Grid. A constant tempo and phase, because the sheet and the plugin both count bars on
a fixed grid: of the periods within 3 % of librosa's tempo estimate, the one whose comb
over the onset envelope collects the most strength. (A line through librosa's tracked
beats was tried first; stray beats in beatless intros pulled it off on 11 of 19
tracks.) Drift is the best local phase per 16 beats against the global grid; a track
whose 90th percentile exceeds `DRIFT_MS` needs a tempo map, which the sheet can't hold,
so swap it for a spare.

Downbeat. librosa has no downbeat tracker. Of the four phases of a 4/4 bar, the one
whose beats carry the most low-band onset strength (the kick) is taken as beat 1. The
sheet lets the producer shift it by a beat if that is wrong.
"""

import json
import os
import subprocess
from pathlib import Path

import librosa
import numpy as np

DATA = Path(os.environ.get("SCHROEDINGER_DATA", Path.home() / "data" / "schroedinger"))
RATE = 22050
HOP = 128
DRIFT_MS = 40.0
# A related tempo whose comb collects this share of the best one is worth a listen.
CLOSE = 0.9


def decode(path):
    raw = subprocess.run(["ffmpeg", "-v", "quiet", "-i", path, "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"],
                         capture_output=True, check=True).stdout
    return np.frombuffer(raw, dtype=np.float32)


def comb(env, period_frames):
    """Onset strength folded by a period: the best phase and its share of the mean."""
    n = np.arange(len(env))
    bins = 64
    phase_bin = np.floor((n % period_frames) / period_frames * bins).astype(int)
    hist = np.bincount(phase_bin, weights=env, minlength=bins) / np.maximum(np.bincount(phase_bin, minlength=bins), 1)
    smooth = hist + 0.5 * (np.roll(hist, 1) + np.roll(hist, -1))
    best = int(np.argmax(smooth))
    return smooth[best], (best + 0.5) / bins * period_frames


def grid(y):
    """A constant grid fitted to the onset envelope itself: the period and phase whose
    comb collects the most onset strength. Robust to beatless intros, which pull a
    line fitted through tracked beats."""
    env = librosa.onset.onset_strength(y=y, sr=RATE, hop_length=HOP)
    env = env - np.convolve(env, np.ones(32) / 32, mode="same")  # local mean removed
    env = np.maximum(env, 0)
    fps = RATE / HOP
    tempo = float(np.atleast_1d(librosa.feature.tempo(onset_envelope=env, sr=RATE, hop_length=HOP))[0])
    best = (-1, None, None)
    for bpm in np.arange(tempo * 0.97, tempo * 1.03, 0.01):
        score, phase = comb(env, fps * 60 / bpm)
        if score > best[0]:
            best = (score, bpm, phase)
    score, bpm, phase = best
    # The comb also rings at related tempos (half, double, and 3:2 for a dotted or
    # triplet feel). Score each, refined within ±0.5 %, so the sheet can show the
    # close ones: the drift check can't tell a wrong ratio from a right one.
    contenders = {}
    for name, ratio in (("x2", 2.0), ("/2", 0.5), ("x3/2", 1.5), ("x2/3", 2 / 3)):
        alt = max(comb(env, fps * 60 / b)[0] for b in np.linspace(bpm * ratio * 0.995, bpm * ratio * 1.005, 21))
        contenders[name] = round(float(alt / score), 3)
    period = fps * 60 / bpm
    # Drift: the best local phase per 16 beats, against the global one (ms).
    offsets = []
    span = int(16 * period)
    for start in range(0, len(env) - span, span):
        seg = env[start:start + span]
        if seg.sum() <= 0:
            continue
        shifts = np.arange(-int(0.1 * fps), int(0.1 * fps) + 1)
        k = np.arange(16)
        scores = [seg[np.clip(np.round((phase - start) % period + k * period + d).astype(int), 0, span - 1)].sum()
                  for d in shifts]
        offsets.append(shifts[int(np.argmax(scores))] / fps * 1000)
    offsets = np.abs(np.array(offsets))
    # Downbeat: of the four phases of a bar, the one whose beats carry most low-band onset (the kick).
    low = librosa.onset.onset_strength(y=y, sr=RATE, hop_length=HOP, fmax=200, n_mels=16)
    beats = phase + np.arange(int((len(env) - phase) / period)) * period
    frames = np.clip(np.round(beats).astype(int), 0, len(low) - 1)
    strength = [float(low[frames[q::4]].mean()) for q in range(4)]
    q = int(np.argmax(strength))
    first = (phase + q * period) / fps
    while first - 4 * period / fps >= 0:
        first -= 4 * period / fps
    ranked = sorted(strength, reverse=True)
    return {
        "bpm": round(float(bpm), 3),
        "first_downbeat": round(float(first), 4),
        "drift_ms": round(float(offsets.max()), 1),
        "drift_p90_ms": round(float(np.percentile(offsets, 90)), 1),
        "downbeat_margin": round(ranked[0] / max(ranked[1], 1e-9), 3),
        "contenders": contenders,
    }


def strip(y, bpm, first):
    """RMS per beat in dB, from the first downbeat, for the sheet's overview."""
    beat = 60.0 / bpm
    out = []
    t = first
    while t + beat <= len(y) / RATE:
        seg = y[int(t * RATE): int((t + beat) * RATE)]
        out.append(round(float(10 * np.log10(np.mean(seg * seg) + 1e-12)), 1))
        t += beat
    return out


def main():
    corpus = json.loads((DATA / "corpus.json").read_text(encoding="utf8"))
    (DATA / "audio").mkdir(exist_ok=True)
    out = {}
    for t in corpus["tracks"]:
        mp3 = DATA / "audio" / f"{t['id']}.mp3"
        if not mp3.exists():
            subprocess.run(["ffmpeg", "-v", "quiet", "-i", t["path"], "-map", "0:a", "-ac", "2", "-b:a", "192k",
                            "-map_metadata", "-1", str(mp3)], check=True)
        y = decode(str(mp3))
        g = grid(y)
        g["strip"] = strip(y, g["bpm"], g["first_downbeat"])
        g["duration"] = round(len(y) / RATE, 2)
        g["drifts"] = g["drift_p90_ms"] > DRIFT_MS
        out[t["id"]] = g
        print(t["id"], g["bpm"], g["first_downbeat"], "drift p90", g["drift_p90_ms"], "max", g["drift_ms"],
              "margin", g["downbeat_margin"], "DRIFTS" if g["drifts"] else "",
              " ".join(f"{k}:{v}" for k, v in g["contenders"].items() if v >= CLOSE))
    (DATA / "grid.json").write_text(json.dumps(out), encoding="utf8")


if __name__ == "__main__":
    main()
