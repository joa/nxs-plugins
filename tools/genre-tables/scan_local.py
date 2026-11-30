"""Scan a local music collection's tags for select_tracks.py.

    python tools/genre-tables/scan_local.py <music-directory>

Writes <data>/local/tags.json (genre, artist, title, bit rate, duration per file).
The file and everything derived per track stay in the data directory; only counts
and the genre statistics reach the repo.
"""

import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

DATA = Path(os.environ.get("FCP_DATA", Path.home() / "data" / "final-cat-pro"))
AUDIO = {".mp3", ".flac", ".m4a", ".ogg", ".wav", ".aiff"}


def probe(path):
    r = subprocess.run(["ffprobe", "-v", "quiet", "-print_format", "json", "-show_format", "-show_streams", str(path)],
                       capture_output=True, text=True, encoding="utf8", errors="replace")
    try:
        j = json.loads(r.stdout)
        fmt = j["format"]
        tags = {k.lower(): v for k, v in fmt.get("tags", {}).items()}
        stream = next(s for s in j.get("streams", []) if s.get("codec_type") == "audio")
        return {"path": str(path), "genre": tags.get("genre"), "artist": tags.get("artist") or tags.get("album_artist"),
                "title": tags.get("title"), "bit_rate": int(fmt.get("bit_rate", 0)), "duration": float(fmt.get("duration", 0)),
                "sample_rate": int(stream.get("sample_rate", 0))}
    except Exception as e:  # unreadable or tagless: recorded, skipped later
        return {"path": str(path), "error": str(e)}


def main():
    files = [p for p in Path(sys.argv[1]).rglob("*") if p.suffix.lower() in AUDIO]
    with ThreadPoolExecutor(16) as pool:
        scanned = list(pool.map(probe, files))
    out = DATA / "local" / "tags.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(scanned, ensure_ascii=False))
    print(f"{len(scanned)} files scanned")


if __name__ == "__main__":
    main()
