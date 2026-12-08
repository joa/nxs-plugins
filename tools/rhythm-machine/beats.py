"""Downbeats for the corpus, from madmom's RNN + DBN downbeat tracker (Böck, Krebs &
Widmer, "Joint beat and downbeat tracking with recurrent neural networks", ISMIR 2016),
as Schrödinger's tools use it.

    <venv>/python tools/rhythm-machine/beats.py <data dir>

Reads <data>/corpus.txt (ids) and <data>/audio/<id>.wav; writes <data>/beats/<id>.csv,
one downbeat time (s) per line.

- Bars are taken as 4 beats (4/4). The DSP has no time signature either; the plugin's
  bar is a param.
- The tracker is not forced onto one constant grid: these tracks change tempo, and
  `rhythm::grid_residuals` refits a grid every 4 bars anyway.
- Tempo octave: drill'n'bass sits around 160–200 BPM, and trackers often lock onto
  half of it. A track whose median bar gives under 120 BPM has every bar split in
  two (its "beats" were half notes). The rule is fixed here, before measuring, and
  printed per track.
"""

import sys
from pathlib import Path

import numpy as np
from madmom.audio.signal import Signal
from madmom.features.downbeats import DBNDownBeatTrackingProcessor, RNNDownBeatProcessor


def main():
    data = Path(sys.argv[1])
    out = data / "beats"
    out.mkdir(exist_ok=True)
    rnn = RNNDownBeatProcessor()
    dbn = DBNDownBeatTrackingProcessor(beats_per_bar=[4], fps=100, min_bpm=55, max_bpm=230)
    for track_id in (data / "corpus.txt").read_text().split():
        target = out / f"{track_id}.csv"
        if target.exists():
            continue
        signal = Signal(str(data / "audio" / f"{track_id}.wav"), num_channels=1, sample_rate=44100)
        beats = dbn(rnn(signal))
        downbeats = beats[beats[:, 1] == 1, 0]
        bar = float(np.median(np.diff(downbeats)))
        bpm = 240.0 / bar
        if bpm < 120:
            halves = (downbeats[:-1] + downbeats[1:]) / 2
            downbeats = np.sort(np.concatenate([downbeats, halves]))
            print(f"{track_id}: {bpm:.1f} BPM tracked, doubled to {2 * bpm:.1f}")
        else:
            print(f"{track_id}: {bpm:.1f} BPM")
        target.write_text("".join(f"{t:.4f}\n" for t in downbeats))


if __name__ == "__main__":
    main()
