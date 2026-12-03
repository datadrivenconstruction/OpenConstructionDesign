# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: how much stack a build needs to start and draw."""
import os
import struct
import subprocess
import sys

exe, tag = os.path.abspath(sys.argv[1]), sys.argv[2]
os.makedirs("shots", exist_ok=True)
VARIANTS = {"plain": [], "page": ["run erp.panel"], "ask": ["erp-demo ask"]}
NAMES = list(VARIANTS) if tag.startswith("mine") else ["plain"]


def with_stack(kib):
    b = bytearray(open(exe, "rb").read())
    pe = struct.unpack_from("<I", b, 0x3C)[0]
    at = pe + 24 + 72
    old = struct.unpack_from("<Q", b, at)[0]
    struct.pack_into("<Q", b, at, kib * 1024)
    out = os.path.join(os.path.dirname(exe), f"probe_{tag}_{kib}.exe")
    open(out, "wb").write(b)
    return out, old // 1024


def starts(prog, name):
    f = f"shots/probe_{tag}_{name}.txt"
    with open(f, "w", encoding="utf8") as h:
        print("size 1280x800", "scale 1", "lang en", "theme light", "frames 4", *VARIANTS[name], "frames 6",
              f"shot probe_{tag}_{name}.png", sep=chr(10), file=h)
    try:
        r = subprocess.run([prog, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240,
                           encoding="utf8", errors="replace")
        return r.returncode
    except subprocess.TimeoutExpired:
        return "timeout"


for name in NAMES:
    print("PROBE", tag, name, "as built", starts(exe, name), flush=True)
    for kib in (512, 768, 896, 1024, 1152, 1280, 1536, 2048, 4096):
        prog, old = with_stack(kib)
        rc = starts(prog, name)
        os.remove(prog)
        print("PROBE", tag, name, "built with", old, "KiB; tried", kib, "KiB ->", rc, flush=True)
        if rc == 0:
            break
