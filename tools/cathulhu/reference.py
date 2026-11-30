"""E4, step 2: compare Cathulhu's analysis with independent references.

f0: librosa.pyin (Mauch & Dixon 2014), frame-centred, 5 ms hop, over frames both call
voiced. Harmonics: sms-tools harmonicModelAnal (Serra), the first 10 harmonics, over
frames where both found the harmonic (sms reports peak magnitudes of a window
normalised to sum 1, i.e. A/2 for a sinusoid of amplitude A: +6.02 dB to compare).

    python tools/cathulhu/reference.py   (after reference-export.mjs; reads ~/data)
"""

import json
import os

import librosa
import numpy as np
from scipy.signal import get_window
from smstools.models import harmonicModel

HOME = os.path.expanduser("~")
DATA = os.path.join(HOME, "data", "cathulhu")
AUDIO = os.path.join(DATA, "nsynth", "nsynth-test", "audio")


def main():
    with open(os.path.join(DATA, "results", "reference-cathulhu.json")) as f:
        notes = json.load(f)
    f0_errors = []
    harmonic_errors = [[] for _ in range(10)]
    per_note = []
    for note in notes:
        x, rate = librosa.load(os.path.join(AUDIO, note["name"] + ".wav"), sr=None)
        hop = int(round(note["hop"]))
        ours = np.array(note["f0"])
        f0, voiced, _ = librosa.pyin(x, fmin=30, fmax=2500, sr=rate, frame_length=2048, hop_length=hop, center=True)
        n = min(len(ours), len(f0))
        both = (ours[:n] > 0) & voiced[:n] & np.isfinite(f0[:n])
        if both.sum() > 0:
            cents = np.abs(1200 * np.log2(ours[:n][both] / f0[:n][both]))
            f0_errors.append(float(np.median(cents)))
        # sms-tools harmonic model with the note's own f0 range.
        median_f0 = np.median(ours[ours > 0]) if (ours > 0).any() else 0
        if median_f0 <= 0:
            continue
        window_length = int(min(2047, max(401, 6 * rate / median_f0))) | 1
        w = get_window("blackman", window_length)
        fft = 2 ** int(np.ceil(np.log2(window_length)) + 1)
        hfreq, hmag, _ = harmonicModel.harmonicModelAnal(
            x.astype(np.float64), rate, w, fft, hop, -100, 10, max(30, median_f0 * 0.7), min(3000, median_f0 * 1.4), 7, 0.01, 0.02
        )
        # sms frames start at sample 0 with the window centred there: as ours.
        ours_h = np.array(note["harmonics"])
        m = min(len(ours_h), len(hmag))
        for k in range(min(10, ours_h.shape[1], hmag.shape[1])):
            a = ours_h[:m, k]
            b = hmag[:m, k] + 6.02
            found = (a > -100) & (hfreq[:m, k] > 0) & (b > -100)
            if found.sum() > 0:
                harmonic_errors[k].append(float(np.median(np.abs(a[found] - b[found]))))
        per_note.append(note["name"])
    result = {
        "notes": len(notes),
        "f0_median_abs_cents_median_over_notes": float(np.median(f0_errors)),
        "f0_notes": len(f0_errors),
        "f0_share_within_10_cents": float(np.mean(np.array(f0_errors) <= 10)),
        "harmonic_median_abs_db_by_k": [float(np.median(e)) if e else None for e in harmonic_errors],
        "harmonic_notes": len(per_note),
    }
    with open(os.path.join(DATA, "results", "reference.json"), "w") as f:
        json.dump(result, f, indent=2)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
