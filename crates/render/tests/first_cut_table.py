# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Median and p95 per version, style and state from the probe lines."""
import collections, glob, os, re, statistics, struct, zlib

rows = collections.defaultdict(list)
for path in glob.glob("out/*.txt"):
    for line in open(path, encoding="utf-8", errors="replace"):
        m = re.match(r"probe: (\S+) (\S+) (\S+) \S+ \| (.+?): (?:frames )?([\d.,]+)", line)
        if m:
            label, backend, style, step, values = m.groups()
            rows[(backend, style, step, label)] += [float(v) for v in values.split(",") if v]
for key in sorted(rows):
    v = sorted(rows[key])
    p95 = v[min(len(v) - 1, int(0.95 * len(v)))]
    print(" | ".join(key), f"| n={len(v)} median={statistics.median(v):.1f} p95={p95:.1f}")

for path in glob.glob("out/picture-*.rgba"):
    data, w, h = open(path, "rb").read(), 1280, 720
    rows_ = b"".join(b"\0" + data[y * w * 4:(y + 1) * w * 4] for y in range(h))
    chunk = lambda tag, body: struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))
    head = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows_)) + chunk(b"IEND", b"")
    open(path[:-5] + ".png", "wb").write(png)
    os.remove(path)
