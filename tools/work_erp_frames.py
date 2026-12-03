# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: which functions hold the stack when a debug build runs out of it."""
import glob
import os
import re
import struct
import subprocess
import sys

exe, tag, kib = os.path.abspath(sys.argv[1]), sys.argv[2], int(sys.argv[3])
os.makedirs("shots", exist_ok=True)
b = bytearray(open(exe, "rb").read())
pe = struct.unpack_from("<I", b, 0x3C)[0]
if kib:
    struct.pack_into("<Q", b, pe + 24 + 72, kib * 1024)
small = exe
open(small, "wb").write(b)
f = f"shots/frames_{tag}.txt"
with open(f, "w", encoding="utf8") as h:
    print("size 1280x800", "scale 1", "lang en", "theme light", "frames 4", f"shot frames_{tag}.png", sep=chr(10), file=h)
cdb = (glob.glob("C:/Program Files (x86)/Windows Kits/10/Debuggers/x64/cdb.exe") + [""])[0]
print("FRAMES cdb", cdb or "not found", flush=True)
if not cdb:
    sys.exit(0)
try:
    r = subprocess.run([cdb, "-g", "-G", "-lines", "-c", ".kframes 400;kf 400;q", small, "--ui-shot", f, "--no-recovery"],
                       capture_output=True, text=True, timeout=600, encoding="utf8", errors="replace")
    out = r.stdout
except subprocess.TimeoutExpired as e:
    out = (e.stdout or b"").decode("utf8", "replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
open(f"shots/frames_{tag}.log", "w", encoding="utf8").write(out)
rows = []
for line in out.splitlines():
    m = re.match(r"^\s*[0-9a-f]+\s+([0-9a-f]+)\s+[0-9a-f`]{17}\s+[0-9a-f`]{17}\s+(.*)$", line)
    if m:
        rows.append((int(m.group(1), 16), m.group(2)))
for n, (size, name) in sorted(enumerate(rows), key=lambda x: -x[1][0])[:25]:
    print("FRAMES", tag, n, size, name[:150], flush=True)
print("FRAMES", tag, "rows", len(rows), "sum", sum(x for x, _ in rows), flush=True)
