"""Phase 0: measure what a Final Cat Pro build actually does, so versions compare.

    python tools/final-cat-pro/baseline.py <plugin.fmx> <profile> <work-dir>

profile is "v22" (the old AssemblyScript build) or "fcp" (this repo's build): it maps
the same musical settings onto each one's param ids. Signals are synthesised (48 kHz,
fixed seeds) into <work-dir>, rendered with render.mjs, and measured with numpy and
with the validated analysers in crates/analysis (`--example meter`). Prints a JSON
summary and writes it to <work-dir>/<profile>.json.

What it measures:
- Transfer function: H1 = Sxy/Sxx on 30 s of pink, white and brown noise at
  −18 dBFS RMS, over the last 15 s (after any learning has settled), in 1/3-octave
  bands, for each setting. With an adaptive EQ the response depends on the input,
  which is why three noise colours are used.
- Latency: lag of the cross-correlation peak, white noise, neutral settings.
- True-peak overs: output true peak minus the ceiling, on a stress set (hard-clipped
  drums, a 0 dBFS 11 kHz square, 0 dBFS white noise), ceilings −0.3 and −1.0 dB.
- Saturation aliasing: folded partials of 2, 5, 9 and 15 kHz sines at −6 dBFS with
  the saturation at maximum and everything else neutral.
- Bypass loudness: integrated loudness with Bypass on minus off, on pink noise.
"""

import json
import subprocess
import sys
from pathlib import Path

import numpy as np

RATE = 48000
ROOT = Path(__file__).resolve().parents[2]
RENDER = ROOT / "tools" / "final-cat-pro" / "render.mjs"

# Musical settings per build, as {param id: plain value}.
PROFILES = {
    "v22": {
        # 0 InputTrim, 1 MatchProfile, 2 MatchDepth %, 3-6 band offsets dB,
        # 7 CatStereo %, 8 PurrGlue %, 9 Warmth %, 10 Ceiling dB, 11 Bypass
        "neutral": {0: 0, 2: 0, 3: 0, 4: 0, 5: 0, 6: 0, 7: 100, 8: 0, 9: 0, 10: 0, 11: 0},
        "default": {},
        "pop": {1: 18, 2: 100},
        "techno": {1: 23, 2: 100},
        "acoustic": {1: 0, 2: 100},
        "saturate": {2: 0, 8: 0, 9: 100, 10: 0, 7: 100},
        "ceiling": lambda c: {10: c},
        "bypass": {11: 1},
    },
}


def load_fcp_profile():
    """The new build's ids come from its plugin.json, so this can't drift."""
    spec = json.loads((ROOT / "plugins" / "final-cat-pro" / "plugin.json").read_text(encoding="utf8"))
    ids = {p["name"]: p["id"] for p in spec["params"]}
    genre = next(p for p in spec["params"] if p["name"] == "Genre")
    choice = lambda name: genre["choices"].index(name)
    neutral = {
        ids["Match Depth"]: 0, ids["Glue"]: 0, ids["Warmth"]: 0, ids["Width"]: 1,
        ids["Ceiling"]: 0, ids["Bypass"]: 0, ids["Trim"]: 0,
        ids["Sub"]: 0, ids["Body"]: 0, ids["Bite"]: 0, ids["Air"]: 0,
    }
    return {
        "neutral": neutral,
        "default": {},
        "pop": {ids["Genre"]: choice("Pop"), ids["Match Depth"]: 1},
        "techno": {ids["Genre"]: choice("Techno"), ids["Match Depth"]: 1},
        "acoustic": {ids["Genre"]: choice("Acoustic"), ids["Match Depth"]: 1},
        "saturate": {**neutral, ids["Warmth"]: 1},
        "ceiling": lambda c: {ids["Ceiling"]: c},
        "bypass": {ids["Bypass"]: 1},
    }


def write_wav(path, left, right=None):
    right = left if right is None else right
    data = np.stack([left, right], axis=1).astype("<f4").tobytes()
    head = b"RIFF" + (36 + len(data)).to_bytes(4, "little") + b"WAVEfmt "
    head += (16).to_bytes(4, "little") + (3).to_bytes(2, "little") + (2).to_bytes(2, "little")
    head += RATE.to_bytes(4, "little") + (RATE * 8).to_bytes(4, "little") + (8).to_bytes(2, "little")
    head += (32).to_bytes(2, "little") + b"data" + len(data).to_bytes(4, "little")
    path.write_bytes(head + data)


def read_wav(path):
    b = path.read_bytes()
    pos = 12
    while pos + 8 <= len(b):
        cid, n = b[pos:pos + 4], int.from_bytes(b[pos + 4:pos + 8], "little")
        if cid == b"data":
            x = np.frombuffer(b[pos + 8:pos + 8 + n], dtype="<f4").reshape(-1, 2)
            return x[:, 0].astype(np.float64), x[:, 1].astype(np.float64)
        pos += 8 + n + (n & 1)
    raise ValueError("no data")


def coloured_noise(kind, seconds, seed):
    rng = np.random.default_rng(seed)
    n = int(seconds * RATE)
    white = rng.standard_normal(n)
    if kind == "white":
        x = white
    else:
        spec = np.fft.rfft(white)
        f = np.fft.rfftfreq(n, 1 / RATE)
        f[0] = f[1]
        spec *= f ** (-0.5 if kind == "pink" else -1.0)
        x = np.fft.irfft(spec, n)
    return x / np.sqrt(np.mean(x**2)) * 10 ** (-18 / 20)


def third_octaves():
    centres = 1000 * 2.0 ** (np.arange(-17, 14) / 3)
    return centres, centres * 2 ** (-1 / 6), centres * 2 ** (1 / 6)


def transfer_db(x, y, seconds=15):
    """H1 estimate in 1/3-octave bands over the last `seconds`."""
    n = 8192
    tail = int(seconds * RATE)
    x, y = x[-tail:], y[-tail:]
    w = np.hanning(n)
    sxx = np.zeros(n // 2 + 1)
    sxy = np.zeros(n // 2 + 1, complex)
    for start in range(0, len(x) - n, n // 2):
        X = np.fft.rfft(w * x[start:start + n])
        Y = np.fft.rfft(w * y[start:start + n])
        sxx += np.abs(X) ** 2
        sxy += np.conj(X) * Y
    f = np.fft.rfftfreq(n, 1 / RATE)
    centres, lo, hi = third_octaves()
    out = []
    for c, a, b in zip(centres, lo, hi):
        m = (f >= a) & (f < b)
        out.append(20 * np.log10(np.abs(sxy[m].sum()) / max(sxx[m].sum(), 1e-30) + 1e-12))
    return dict(zip([round(c, 1) for c in centres], [round(v, 2) for v in out]))


def latency(x, y):
    n = 1 << 16
    X, Y = np.fft.rfft(x[RATE:RATE + n], 2 * n), np.fft.rfft(y[RATE:RATE + n], 2 * n)
    corr = np.fft.irfft(np.conj(X) * Y)
    lag = int(np.argmax(np.abs(corr)))
    return lag if lag < n else lag - 2 * n


def drums(seconds, seed):
    """A 120 BPM kick/snare/hat loop, pushed 12 dB into hard clipping at 0 dBFS."""
    rng = np.random.default_rng(seed)
    n = int(seconds * RATE)
    x = np.zeros(n)
    beat = RATE // 2
    t = np.arange(int(0.3 * RATE)) / RATE
    kick = np.sin(2 * np.pi * (50 * t + 60 * (1 - np.exp(-t * 30)) / 30)) * np.exp(-t * 12)
    snare = rng.standard_normal(len(t)) * np.exp(-t * 25) * 0.8
    hat = np.diff(rng.standard_normal(len(t) + 1)) * np.exp(-t * 80) * 0.3
    for b in range(0, n - len(t), beat):
        x[b:b + len(t)] += kick if (b // beat) % 2 == 0 else snare
        for h in (0, beat // 2):
            if b + h + len(t) < n:
                x[b + h:b + h + len(t)] += hat
    return np.clip(x * 10 ** (12 / 20) / np.max(np.abs(x)), -1, 1)


def square(seconds, hz):
    t = np.arange(int(seconds * RATE)) / RATE
    return np.where(np.sin(2 * np.pi * hz * t) >= 0, 1.0, -1.0)


def main():
    fmx, profile_name, work = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    work.mkdir(parents=True, exist_ok=True)
    profile = PROFILES[profile_name] if profile_name in PROFILES else load_fcp_profile()

    def render(name, signal_path, values):
        out = work / f"{profile_name}-{name}.wav"
        subprocess.run(["node", str(RENDER), fmx, str(signal_path), str(out), json.dumps({str(k): v for k, v in values.items()})], check=True)
        return out

    def meter(paths, f0=None):
        cmd = ["cargo", "run", "-q", "--release", "-p", "nxs-analysis", "--example", "meter", "--"]
        if f0:
            cmd += ["--aliasing", str(f0)]
        out = subprocess.run(cmd + [str(p) for p in paths], check=True, capture_output=True, text=True, cwd=ROOT).stdout
        return [json.loads(line) for line in out.splitlines()]

    signals = {}
    for kind, seed in (("pink", 1), ("white", 2), ("brown", 3)):
        signals[kind] = work / f"noise-{kind}.wav"
        if not signals[kind].exists():
            write_wav(signals[kind], coloured_noise(kind, 30, seed), coloured_noise(kind, 30, seed + 10))
    stress = {
        "drums": drums(20, 4),
        "square11k": square(20, 11000),
        "white0dB": np.clip(np.random.default_rng(5).uniform(-1, 1, 20 * RATE), -1, 1),
    }
    for name, x in stress.items():
        signals[name] = work / f"stress-{name}.wav"
        if not signals[name].exists():
            write_wav(signals[name], x)
    tones = {}
    for hz in (2000, 5000, 9000, 15000):
        tones[hz] = work / f"tone-{hz}.wav"
        if not tones[hz].exists():
            t = np.arange(4 * RATE) / RATE
            write_wav(tones[hz], 10 ** (-6 / 20) * np.sin(2 * np.pi * hz * t))

    result = {"plugin": fmx, "profile": profile_name, "transfer": {}, "overs": {}, "aliasing": {}}
    # Latency first: the transfer estimate sums the cross-spectrum over each band,
    # which a delay would rotate and partly cancel, so the output is aligned first.
    x = read_wav(signals["white"])
    y = read_wav(render("neutral-white", signals["white"], profile["neutral"]))
    lag = latency(x[0], y[0])
    result["latency_samples"] = lag
    for setting in ("neutral", "default", "pop", "techno", "acoustic"):
        for kind in ("pink", "white", "brown"):
            x = read_wav(signals[kind])
            y = read_wav(render(f"{setting}-{kind}", signals[kind], profile[setting]))
            mid_x, mid_y = (x[0] + x[1]) / 2, (y[0] + y[1]) / 2
            if lag > 0:
                mid_x, mid_y = mid_x[:-lag], mid_y[lag:]
            result["transfer"][f"{setting}/{kind}"] = transfer_db(mid_x, mid_y)
    flat = result["transfer"]["neutral/pink"]
    result["neutral_flatness_db"] = round(max(abs(v) for f, v in flat.items() if 25 <= f <= 16000), 3)

    for ceiling in (-0.3, -1.0):
        paths = [render(f"stress-{name}-{ceiling}", signals[name], profile["ceiling"](ceiling)) for name in stress]
        for name, m in zip(stress, meter(paths)):
            result["overs"][f"{name}@{ceiling}"] = {"true_peak": m["true_peak"], "sample_peak": m["sample_peak"], "over_db": round(m["true_peak"] - ceiling, 3)}
    result["worst_over_db"] = max(v["over_db"] for v in result["overs"].values())

    for hz, path in tones.items():
        (m,) = meter([render(f"saturate-{hz}", path, profile["saturate"])], f0=hz)
        result["aliasing"][hz] = m["aliasing"]
    result["worst_folded_db"] = max(v["folded_worst_db"] for v in result["aliasing"].values())

    on, off = meter([render("bypass-on", signals["pink"], profile["bypass"]), work / f"{profile_name}-default-pink.wav"])
    result["bypass_loudness_delta_lu"] = round(on["integrated"] - off["integrated"], 3)
    result["default_loudness"] = off["integrated"]

    (work / f"{profile_name}.json").write_text(json.dumps(result, indent=1))
    summary = {k: v for k, v in result.items() if k not in ("transfer", "aliasing", "overs")}
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    main()
