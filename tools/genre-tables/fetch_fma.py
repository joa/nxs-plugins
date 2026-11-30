"""Fetch only the FMA clips the manifest needs, straight out of fma_large.zip.

    python tools/genre-tables/fetch_fma.py

fma_large.zip is 100 GB; the server supports HTTP range requests, so this reads the
zip's central directory (a few MB at its end) and then fetches each wanted member's
bytes alone. Clips land in <data>/fma_large/<id>.mp3, outside the repo. Already
fetched clips are skipped, so it can be interrupted and rerun.
"""

import bz2
import io
import json
import os
import struct
import sys
import urllib.request
import zipfile
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

URL = "https://os.unil.cloud.switch.ch/fma/fma_large.zip"
DATA = Path(os.environ.get("FCP_DATA", Path.home() / "data" / "final-cat-pro"))
OUT = DATA / "fma_large"


def get_range(start, end):
    """Bytes start..end inclusive."""
    req = urllib.request.Request(URL, headers={"Range": f"bytes={start}-{end}", "User-Agent": "genre-tables"})
    with urllib.request.urlopen(req, timeout=120) as r:
        if r.status != 206:
            raise RuntimeError(f"expected 206, got {r.status}")
        return r.read()


class RangeFile(io.RawIOBase):
    """A read-only, seekable view of the remote zip."""

    def __init__(self, size):
        self.size, self.pos = size, 0

    def seekable(self):
        return True

    def readable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, offset, whence=0):
        self.pos = {0: offset, 1: self.pos + offset, 2: self.size + offset}[whence]
        return self.pos

    def readinto(self, b):
        if self.pos >= self.size:
            return 0
        end = min(self.pos + len(b), self.size) - 1
        data = get_range(self.pos, end)
        b[: len(data)] = data
        self.pos += len(data)
        return len(data)


def size_of_zip():
    req = urllib.request.Request(URL, method="HEAD", headers={"User-Agent": "genre-tables"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return int(r.headers["Content-Length"])


def fetch(info, target):
    if target.exists() and target.stat().st_size == info.file_size:
        return "skip"
    # Local header: 30 bytes, then the name and extra field, whose lengths are in it.
    head = get_range(info.header_offset, info.header_offset + 29)
    name_len, extra_len = struct.unpack("<HH", head[26:30])
    start = info.header_offset + 30 + name_len + extra_len
    data = get_range(start, start + info.compress_size - 1)
    if info.compress_type == zipfile.ZIP_BZIP2:  # what fma_large.zip uses
        data = bz2.decompress(data)
    elif info.compress_type == zipfile.ZIP_DEFLATED:
        data = zlib.decompress(data, -15)  # raw deflate, no zlib header
    elif info.compress_type != zipfile.ZIP_STORED:
        raise RuntimeError(f"{info.filename}: compression {info.compress_type} is not handled")
    if len(data) != info.file_size or zlib.crc32(data) != info.CRC:
        raise RuntimeError(f"{info.filename}: size or CRC mismatch")
    tmp = target.with_suffix(".part")
    tmp.write_bytes(data)
    tmp.replace(target)
    return "ok"


def main():
    manifest = json.load(open(DATA / "manifest.json", encoding="utf8"))
    wanted = sorted({e["id"] for es in manifest.values() for e in es if e["source"] == "fma"})
    OUT.mkdir(parents=True, exist_ok=True)
    size = size_of_zip()
    print(f"zip is {size / 1e9:.1f} GB; reading its central directory", flush=True)
    archive = zipfile.ZipFile(io.BufferedReader(RangeFile(size), buffer_size=4 << 20))
    members = {}
    for info in archive.infolist():
        stem = Path(info.filename).stem
        if stem.isdigit():
            members[int(stem)] = info
    missing = [i for i in wanted if i not in members]
    jobs = [(members[i], OUT / f"{i:06d}.mp3") for i in wanted if i in members]
    total = sum(info.compress_size for info, _ in jobs)
    print(f"{len(jobs)} clips, {total / 1e9:.2f} GB; {len(missing)} not in the zip", flush=True)
    done = 0
    with ThreadPoolExecutor(8) as pool:
        for status in pool.map(lambda job: _safe(fetch, *job), jobs):
            done += 1
            if status not in ("ok", "skip"):
                print(status, flush=True)
            if done % 250 == 0:
                print(f"{done}/{len(jobs)}", flush=True)
    json.dump(missing, open(DATA / "fma_missing.json", "w"))
    print("done", flush=True)


def _safe(fn, info, target):
    for attempt in range(3):
        try:
            return fn(info, target)
        except Exception as e:  # network hiccups: retry, then report
            err = e
    return f"failed {info.filename}: {err}"


if __name__ == "__main__":
    sys.exit(main())
