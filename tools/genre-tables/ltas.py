"""The "ltas-1" analysis, mirrored from crates/dsp/src/spectrum.rs.

Both sides must compute the same numbers, or a genre table and the plugin's input
measurement aren't comparable. `make_fixture()` writes a fixture that the Rust test
`spectrum::tests::matches_the_python_fixture` checks, so a change on one side
without the other fails `make check`.

Also here: BS.1770-4 integrated loudness (gated, time domain), used to report how
far the ltas-1 normalisation (ungated K-weighted mean power) sits from it.
"""

import json
import subprocess
from pathlib import Path

import numpy as np
from scipy.signal import lfilter

BANDS = 31
CENTRES = 1000.0 * 2.0 ** ((np.arange(BANDS) - 17) / 3.0)


def frame_size(rate):
    return 8192 if rate <= 50000 else 16384 if rate <= 100000 else 32768


def k_coefficients(rate):
    """The two K-weighting biquads, as in crates/dsp/src/loudness.rs."""
    f0, g, q = 1681.974450955533, 3.999843853973347, 0.7071752369554196
    k = np.tan(np.pi * f0 / rate)
    vh, vb = 10 ** (g / 20), (10 ** (g / 20)) ** 0.4996667741545416
    a0 = 1 + k / q + k * k
    shelf = ([(vh + vb * k / q + k * k) / a0, 2 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
             [1.0, 2 * (k * k - 1) / a0, (1 - k / q + k * k) / a0])
    f0, q = 38.13547087602444, 0.5003270373238773
    k = np.tan(np.pi * f0 / rate)
    a0 = 1 + k / q + k * k
    high = ([1.0, -2.0, 1.0], [1.0, 2 * (k * k - 1) / a0, (1 - k / q + k * k) / a0])
    return shelf, high


def k_power_gain(freqs, rate):
    w = 2 * np.pi * freqs / rate
    z = np.exp(-1j * w)
    gain = np.ones_like(freqs)
    for b, a in k_coefficients(rate):
        h = (b[0] + b[1] * z + b[2] * z * z) / (a[0] + a[1] * z + a[2] * z * z)
        gain = gain * np.abs(h) ** 2
    return gain


def band_weights(n, rate):
    """(bins × bands) matrix of each bin's overlap with each band."""
    bin_hz = rate / n
    k = np.arange(n // 2 + 1)
    weights = np.zeros((n // 2 + 1, BANDS))
    for b, c in enumerate(CENTRES):
        lo, hi = c * 2 ** (-1 / 6), min(c * 2 ** (1 / 6), rate / 2)
        first = int(max(np.floor(lo / bin_hz - 0.5), 1))
        last = min(int(np.ceil(hi / bin_hz + 0.5)), n // 2 - 1)
        for j in range(first, last + 1):
            a, z = (j - 0.5) * bin_hz, (j + 0.5) * bin_hz
            weights[j, b] = max((min(z, hi) - max(a, lo)) / bin_hz, 0.0)
    return weights


def frames(left, right, rate):
    """Per-frame band powers: (mid [F×31], side [F×31], k_power [F])."""
    n = frame_size(rate)
    window = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(n) / n)
    norm = 2.0 / (n * np.sum(window**2))
    mid = 0.5 * (left + right)
    side = 0.5 * (left - right)
    starts = range(0, len(mid) - n + 1, n // 2)
    weights = band_weights(n, rate)
    kgain = k_power_gain(np.arange(n // 2 + 1) * rate / n, rate)
    kgain[0] = 0.0
    kgain[n // 2] = 0.0
    out_m, out_s, out_k = [], [], []
    for s in starts:
        pm = np.abs(np.fft.rfft(window * mid[s:s + n])) ** 2 * norm
        ps = np.abs(np.fft.rfft(window * side[s:s + n])) ** 2 * norm
        out_m.append(pm @ weights)
        out_s.append(ps @ weights)
        out_k.append(2.0 * np.sum(kgain * (pm + ps)))
    return np.array(out_m), np.array(out_s), np.array(out_k)


AUDIBLE = 10 ** ((-70.0 + 0.691) / 10)


def ltas(left, right, rate):
    """Mean over audible frames, in dB re K-weighted power: (mid[31], side[31], info)."""
    m, s, k = frames(left, right, rate)
    keep = k > AUDIBLE
    if not keep.any():
        return None
    km = k[keep].mean()
    mid = 10 * np.log10(np.maximum(m[keep].mean(axis=0) / km, 1e-10))
    side = 10 * np.log10(np.maximum(s[keep].mean(axis=0) / km, 1e-10))
    return mid, side, {"frames": int(keep.sum()), "k_power_lufs": float(-0.691 + 10 * np.log10(km))}


def integrated_lufs(left, right, rate):
    """BS.1770-4 gated integrated loudness, LUFS."""
    sig = []
    for x in (left, right):
        for b, a in k_coefficients(rate):
            x = lfilter(b, a, x)
        sig.append(x)
    power = sig[0] ** 2 + sig[1] ** 2
    step = int(round(0.1 * rate))
    steps = np.add.reduceat(power, np.arange(0, len(power) - step + 1, step))[: len(power) // step] / step
    blocks = np.convolve(steps, np.ones(4) / 4, mode="valid")
    blocks = blocks[blocks > 10 ** ((-70 + 0.691) / 10)]
    if len(blocks) == 0:
        return float("-inf")
    rel = -0.691 + 10 * np.log10(blocks.mean()) - 10
    kept = blocks[-0.691 + 10 * np.log10(blocks) > rel]
    return float(-0.691 + 10 * np.log10(kept.mean()))


def decode(path):
    """Any file ffmpeg reads, as float stereo at its own rate."""
    probe = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "a:0", "-show_entries", "stream=sample_rate",
                            "-of", "csv=p=0", str(path)], capture_output=True, text=True)
    rate = int(probe.stdout.strip().splitlines()[0].strip(" ,"))
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", str(path), "-f", "f32le", "-ac", "2", "-"],
                         capture_output=True, check=True).stdout
    x = np.frombuffer(raw, dtype="<f4").reshape(-1, 2).astype(np.float64)
    return x[:, 0], x[:, 1], rate


def lcg_noise(seed, length):
    """nxs_analysis::noise_signal, bit for bit."""
    state = (seed * 2654435761 + 1) & 0xFFFFFFFF
    out = np.empty(length)
    for i in range(length):
        state = (state * 1664525 + 1013904223) & 0xFFFFFFFF
        out[i] = (state >> 8) / (1 << 24) - 0.5
    return out


def fixture_signal(rate=48000, seconds=6):
    n = rate * seconds
    t = np.arange(n) / rate
    left = lcg_noise(1, n) + 0.3 * np.sin(2 * np.pi * 997 * t)
    right = 0.5 * lcg_noise(2, n) + 0.3 * np.sin(2 * np.pi * 997 * t) + 0.2 * np.sin(2 * np.pi * 60 * t)
    return left.astype(np.float32).astype(np.float64), right.astype(np.float32).astype(np.float64)


def make_fixture(path):
    left, right = fixture_signal()
    mid, side, _ = ltas(left, right, 48000)
    text = "# ltas-1 of tools/genre-tables/ltas.py fixture_signal(): 48 kHz, 6 s. Generated; do not edit.\n"
    text += "mid " + " ".join(f"{v:.4f}" for v in mid) + "\n"
    text += "side " + " ".join(f"{v:.4f}" for v in side) + "\n"
    Path(path).write_text(text)


if __name__ == "__main__":
    out = Path(__file__).resolve().parents[2] / "crates" / "dsp" / "src" / "ltas-1.fixture"
    make_fixture(out)
    print("wrote", out)
