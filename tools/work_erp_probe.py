# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: how much stack a build needs to start, in picture mode and as a normal window."""
import os
import struct
import subprocess
import sys
import traceback

exe, tag = os.path.abspath(sys.argv[1]), sys.argv[2]
os.makedirs("shots", exist_ok=True)
OVER = 0xC00000FD


def with_stack(kib):
    b = bytearray(open(exe, "rb").read())
    pe = struct.unpack_from("<I", b, 0x3C)[0]
    struct.pack_into("<Q", b, pe + 24 + 72, kib * 1024)
    out = os.path.join(os.path.dirname(exe), f"probe_{tag}_{kib}.exe")
    with open(out, "wb") as h:
        h.write(b)
    return out


def picture(prog):
    f = f"shots/probe_{tag}.txt"
    with open(f, "w", encoding="utf8") as h:
        print("size 1280x800", "scale 1", "lang en", "theme light", "frames 4", "reset", "frames 6",
              f"shot probe_{tag}.png", sep=chr(10), file=h)
    r = subprocess.run([prog, "--ui-shot", f, "--no-recovery"], capture_output=True, timeout=240)
    return "starts" if r.returncode == 0 else ("stack overflow" if r.returncode == OVER else f"code {r.returncode}")


def window(prog):
    # alive after 25 s: it started; the job machine has no screen of a person
    p = subprocess.Popen([prog, "--no-recovery"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        rc = p.wait(timeout=25)
        return "stack overflow" if rc == OVER else f"ended with code {rc}"
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
        return "starts"


for name, start in (("picture", picture), ("window", window)):
    for kib in [0] + list(range(256, 1200, 16)):
        try:
            prog = with_stack(kib) if kib else exe
            res = start(prog)
            if kib:
                os.remove(prog)
        except Exception:
            print("PROBE", tag, name, kib, "script error", traceback.format_exc().replace(chr(10), " | ")[-200:], flush=True)
            continue
        if not kib or res != "stack overflow":
            print("PROBE", tag, name, f"{kib} KiB" if kib else "as built", res, flush=True)
        if kib and res == "starts":
            break
