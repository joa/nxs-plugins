"""Corpus checks for Final Cat Pro that need the corpus, ffmpeg or Matchering, so they
live outside `make check`. Each prints its numbers and writes them to
<data>/verify/<check>.json; only aggregates are printed, never local file names.

    python tools/final-cat-pro/verify.py loudness    # plugin LUFS and true peak vs ffmpeg
    python tools/final-cat-pro/verify.py matching    # held-out tracks: distance to the genre median
    python tools/final-cat-pro/verify.py matchering  # correction vs Matchering's on the same pairs

`matchering` runs Matchering (GPL) from its own virtualenv as an external oracle
(<data>/venv-matchering); none of its code is part of this repository.
"""

import json
import os
import random
import re
import subprocess
import sys
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "genre-tables"))
import ltas  # noqa: E402
from genres import GENRES  # noqa: E402

DATA = Path(os.environ.get("FCP_DATA", Path.home() / "data" / "final-cat-pro"))
WORK = DATA / "verify"
FMX = ROOT / "dist" / "final-cat-pro.fmx"
RENDER = ROOT / "tools" / "final-cat-pro" / "render.mjs"
SPEC = json.loads((ROOT / "plugins" / "final-cat-pro" / "plugin.json").read_text(encoding="utf8"))
IDS = {p["name"]: p["id"] for p in SPEC["params"]}
CHOICES = next(p for p in SPEC["params"] if p["name"] == "Genre")["choices"]
PROVENANCE = json.loads((ROOT / "plugins" / "final-cat-pro" / "docs" / "genre-provenance.json").read_text(encoding="utf8"))
# The fit's band weights (plugins/final-cat-pro/src/matching.rs: fit_weights).
WEIGHTS = np.ones(ltas.BANDS)
WEIGHTS[[0, 1, 29, 30]] = [0.3, 0.6, 0.5, 0.0]


def write_wav(path, left, right, rate):
    data = np.stack([left, right], axis=1).astype("<f4").tobytes()
    head = b"RIFF" + (36 + len(data)).to_bytes(4, "little") + b"WAVEfmt " + (16).to_bytes(4, "little")
    head += (3).to_bytes(2, "little") + (2).to_bytes(2, "little") + rate.to_bytes(4, "little")
    head += (rate * 8).to_bytes(4, "little") + (8).to_bytes(2, "little") + (32).to_bytes(2, "little")
    path.write_bytes(head + b"data" + len(data).to_bytes(4, "little") + data)


def read_wav(path):
    b = Path(path).read_bytes()
    pos, rate = 12, None
    while pos + 8 <= len(b):
        cid, n = b[pos:pos + 4], int.from_bytes(b[pos + 4:pos + 8], "little")
        if cid == b"fmt ":
            rate = int.from_bytes(b[pos + 12:pos + 16], "little")
        if cid == b"data":
            x = np.frombuffer(b[pos + 8:pos + 8 + n], dtype="<f4").reshape(-1, 2).astype(np.float64)
            return x[:, 0], x[:, 1], rate
        pos += 8 + n + (n & 1)
    raise ValueError("no data")


def render(src, dst, values):
    subprocess.run(["node", str(RENDER), str(FMX), str(src), str(dst), json.dumps({str(k): v for k, v in values.items()})], check=True)
    return json.loads(Path(str(dst) + ".buffers.json").read_text())


def held_out(per_genre, seed=1770):
    """Up to `per_genre` held-out tracks of each shipped genre, as (genre, entry)."""
    manifest = json.load(open(DATA / "manifest.json", encoding="utf8"))
    rng = random.Random(seed)
    picks = []
    for g in GENRES:
        if g == "Other" or not PROVENANCE["genres"][g]["shipped"]:
            continue
        held = [e for e in manifest[g] if e["held_out"]]
        rng.shuffle(held)
        picks += [(g, e) for e in held[:per_genre]]
    return picks


def source_path(entry):
    if entry["source"] == "fma":
        return DATA / "fma_large" / f"{int(entry['id']):06d}.mp3"
    return Path(entry["path"])


def as_wav(entry, minimum_seconds=60):
    """The track as a float WAV in the work folder, looped to at least a minute so
    the plugin's Learn (τ = 8 s) has settled for the second half."""
    out = WORK / "tracks" / f"{entry['source']}-{entry['id']}.wav"
    if out.exists():
        return out
    left, right, rate = ltas.decode(source_path(entry))
    reps = int(np.ceil(minimum_seconds * rate / len(left)))
    out.parent.mkdir(parents=True, exist_ok=True)
    write_wav(out, np.tile(left, reps), np.tile(right, reps), rate)
    return out


def ffmpeg_r128(path):
    """ffmpeg's integrated loudness (LUFS) and true peak (dBTP)."""
    err = subprocess.run(["ffmpeg", "-nostats", "-i", str(path), "-af", "ebur128=peak=true", "-f", "null", "-"],
                         capture_output=True, text=True).stderr
    summary = err[err.rfind("Summary:"):]
    integrated = float(re.search(r"I:\s+(-?[\d.]+|-inf) LUFS", summary).group(1))
    peak = float(re.search(r"Peak:\s+(-?[\d.]+|-inf) dBFS", summary).group(1))
    return integrated, peak


def true_peak_16x(left, right):
    """An independent true-peak estimate: 16× polyphase resampling (scipy)."""
    from scipy.signal import resample_poly

    peak = max(np.max(np.abs(resample_poly(x, 16, 1, window=("kaiser", 12.0)))) for x in (left, right))
    return 20 * np.log10(peak)


def loudness():
    picks = held_out(2)
    rows = []
    for g, entry in picks:
        src = as_wav(entry)
        dst = WORK / "out" / f"loud-{entry['source']}-{entry['id']}.wav"
        dst.parent.mkdir(parents=True, exist_ok=True)
        snaps = render(src, dst, {IDS["Genre"]: CHOICES.index(g)})
        plugin_i = snaps[-1]["meters"][8]
        plugin_tp = snaps[-1]["meters"][5]
        ff_i, ff_tp = ffmpeg_r128(dst)
        left, right, _ = read_wav(dst)
        rows.append({"genre": g, "plugin_lufs": plugin_i, "ffmpeg_lufs": ff_i, "plugin_tp": plugin_tp, "ffmpeg_tp": ff_tp,
                     "tp_16x": true_peak_16x(left, right)})
    diff = [abs(r["plugin_lufs"] - r["ffmpeg_lufs"]) for r in rows]
    over_ff = [r["ffmpeg_tp"] - (-1.0) for r in rows]
    over_16 = [r["tp_16x"] - (-1.0) for r in rows]
    # The Phase 0 stress renders, if baseline.py has run: independent meters too.
    stress = []
    for f in sorted((DATA / "phase0").glob("fcp-stress-*.wav")):
        # Named fcp-stress-<signal>-<ceiling>.wav; ceilings are negative.
        ceiling = -abs(float(f.stem.rsplit("-", 1)[1]))
        _, tp = ffmpeg_r128(f)
        left, right, _ = read_wav(f)
        stress.append({"file": f.name, "ceiling": ceiling, "ffmpeg_over": tp - ceiling, "over_16x": true_peak_16x(left, right) - ceiling})
    result = {
        "tracks": len(rows),
        "lufs_abs_diff_max": max(diff),
        "lufs_abs_diff_median": float(np.median(diff)),
        "tracks_true_peak_over_ffmpeg_max": max(over_ff),
        "tracks_true_peak_over_16x_max": max(over_16),
        "stress": stress,
    }
    save("loudness", result, rows)


def ltas_of(path, skip_seconds):
    left, right, rate = read_wav(path)
    start = int(skip_seconds * rate)
    result = ltas.ltas(left[start:], right[start:], rate)
    return (None, None) if result is None else result[:2]


def table_of(genre):
    """The genre's [p10, p50, p90] mid rows, from the generated Rust table."""
    text = (ROOT / "plugins" / "final-cat-pro" / "src" / "genres.rs").read_text(encoding="utf8")
    block = text[text.index(f'name: "{genre}"'):]
    mid = block[block.index("mid: ["):block.index("side: [")]
    # rustfmt may spread a row over several lines.
    rows = [[float(v) for v in r.split(",") if v.strip()] for r in re.findall(r"\[([-\d.,\s]+)\]", mid)]
    return np.array(rows[:3])


def distance(spectrum, median):
    return float(np.sqrt(np.sum(WEIGHTS * (spectrum - median) ** 2) / np.sum(WEIGHTS)))


def matching():
    picks = held_out(8)
    # Matching alone: everything else at rest, so the spectrum change is the EQ's.
    rest = {IDS["Glue"]: 0, IDS["Warmth"]: 0, IDS["Ceiling"]: 0, IDS["Width"]: 1, IDS["Mono Below"]: 0}
    rows = []
    skipped = 0
    for g, entry in picks:
        src = as_wav(entry)
        dst = WORK / "out" / f"match-{entry['source']}-{entry['id']}.wav"
        dst.parent.mkdir(parents=True, exist_ok=True)
        snaps = render(src, dst, {**rest, IDS["Genre"]: CHOICES.index(g)})
        left, right, rate = read_wav(src)
        seconds = len(left) / rate
        before, _ = ltas_of(src, seconds / 2)
        after, _ = ltas_of(dst, seconds / 2)
        if before is None:
            skipped += 1  # silent second half: nothing to compare
            continue
        table = table_of(g)
        inside = bool(np.all((WEIGHTS == 0) | ((before >= table[0]) & (before <= table[2]))))
        largest_eq = max(abs(v) for v in snaps[-1]["curve"])
        rows.append({"genre": g, "source": entry["source"], "before": distance(before, table[1]), "after": distance(after, table[1]),
                     "inside": inside, "largest_eq": largest_eq})
    fell = [r for r in rows if r["after"] < r["before"]]
    inside = [r for r in rows if r["inside"]]
    per_genre = {}
    for g in sorted({r["genre"] for r in rows}):
        rs = [r for r in rows if r["genre"] == g]
        per_genre[g] = {"n": len(rs), "before": float(np.median([r["before"] for r in rs])), "after": float(np.median([r["after"] for r in rs]))}
    result = {
        "tracks": len(rows),
        "skipped_silent": skipped,
        "distance_fell": len(fell),
        "median_before_db": float(np.median([r["before"] for r in rows])),
        "median_after_db": float(np.median([r["after"] for r in rows])),
        "worst_increase_db": max(r["after"] - r["before"] for r in rows),
        "inside_band_tracks": len(inside),
        "inside_band_largest_eq_db": max([r["largest_eq"] for r in inside], default=None),
        "per_genre": per_genre,
    }
    save("matching", result, rows)


def fitted_curves(targets):
    """The plugin's own four-filter fit of each correction (matching::fit, through
    plugins/final-cat-pro/examples/fit.rs), as the band-centre response in dB."""
    text = "".join(" ".join(f"{v:.4f}" for v in t) + "\n" for t in targets)
    out = subprocess.run(["cargo", "run", "-q", "--release", "-p", "nxs-final-cat-pro", "--example", "fit"],
                         input=text, capture_output=True, text=True, check=True, cwd=ROOT).stdout
    return [np.array(list(map(float, line.split()))) for line in out.splitlines()]


def matchering():
    """Pairs of same-genre tracks: Matchering's correction against ours.

    Theirs: process target with reference, no limiter, no normalisation; the
    correction is ltas-1(output) − ltas-1(input) per band (mid), which is what its FIR
    did to the spectrum. Ours: ltas-1(reference) − ltas-1(target), the raw correction
    before the clamp, the dead zone and the four-filter fit (the matching core with
    the reference as its target), and the fitted curve the plugin would apply.
    Both sides are loudness-relative, so a level difference doesn't count.
    """
    manifest = json.load(open(DATA / "manifest.json", encoding="utf8"))
    venv = DATA / "venv-matchering" / "Scripts" / "python.exe"
    rng = random.Random(42)
    pairs = []
    for g in ["Pop", "Rock", "Techno", "Hip Hop", "House", "Acoustic", "Downtempo", "Funk"]:
        held = [e for e in manifest[g] if e["held_out"]]
        train = [e for e in manifest[g] if not e["held_out"]]
        rng.shuffle(held)
        rng.shuffle(train)
        pairs += [(g, t, r) for t, r in zip(held[:3], train[:3])]
    rows = []
    band = slice(3, 30)  # 40 Hz .. 16 kHz
    for g, target, reference in pairs:
        t_wav, r_wav = as_wav(target, 30), as_wav(reference, 30)
        out = WORK / "matchering" / f"{target['source']}-{target['id']}--{reference['source']}-{reference['id']}.wav"
        out.parent.mkdir(parents=True, exist_ok=True)
        if not out.exists():
            code = (
                "import matchering as mg, sys\n"
                "mg.process(target=sys.argv[1], reference=sys.argv[2],"
                " results=[mg.Result(sys.argv[3], subtype='FLOAT', use_limiter=False, normalize=False)])\n"
            )
            subprocess.run([str(venv), "-c", code, str(t_wav), str(r_wav), str(out)], check=True, capture_output=True)
        t_mid, _ = ltas_of(t_wav, 0)
        r_mid, _ = ltas_of(r_wav, 0)
        o_mid, _ = ltas_of(out, 0)
        theirs = o_mid - t_mid
        ours = r_mid - t_mid
        fitted = fitted_curves([ours])[0]
        core = slice(5, 27)
        row = {"genre": g, "theirs": theirs.tolist(), "ours": ours.tolist(), "fitted": fitted.tolist(),
               # How far Matchering's own output lands from its reference, in ltas-1.
               "matchering_residual_rms": float(np.sqrt(np.mean((o_mid[core] - r_mid[core]) ** 2))),
               "start_rms": float(np.sqrt(np.mean((t_mid[core] - r_mid[core]) ** 2)))}
        for name, curve in (("raw", ours), ("fitted", fitted)):
            for label, sl in (("full", band), ("core", slice(5, 27))):
                d = np.abs(curve[sl] - theirs[sl])
                row[f"{name}_{label}"] = {"max": float(d.max()), "rms": float(np.sqrt(np.mean(d**2))), "within": float(np.mean(d <= 1.5))}
        rows.append(row)
    result = {
        "pairs": len(rows),
        "matchering_output_to_reference_rms_median": float(np.median([r["matchering_residual_rms"] for r in rows])),
        "target_to_reference_rms_median": float(np.median([r["start_rms"] for r in rows])),
    }
    for key in ("raw_full", "raw_core", "fitted_full", "fitted_core"):
        result[key] = {
            "pairs_within_1_5_everywhere": sum(r[key]["max"] <= 1.5 for r in rows),
            "median_max_abs_db": float(np.median([r[key]["max"] for r in rows])),
            "median_rms_db": float(np.median([r[key]["rms"] for r in rows])),
            "share_of_band_values_within_1_5": float(np.mean([r[key]["within"] for r in rows])),
        }
    save("matchering", result, rows)


def save(name, result, rows):
    WORK.mkdir(parents=True, exist_ok=True)
    (WORK / f"{name}.json").write_text(json.dumps({"result": result, "rows": rows}, indent=1))
    print(json.dumps(result, indent=1))


if __name__ == "__main__":
    {"loudness": loudness, "matching": matching, "matchering": matchering}[sys.argv[1]]()
