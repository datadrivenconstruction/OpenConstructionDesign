# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: where the program runs out of stack."""
import os
import subprocess
import sys

exe, tag = os.path.abspath(sys.argv[1]), sys.argv[2]
os.makedirs("shots", exist_ok=True)
VARIANTS = {"plain": [], "walls": ["mode rect", "mode select"], "page": ["run erp.panel"], "demo": ["erp-demo empty"]}
for name, steps in VARIANTS.items():
    if tag == "main_debug" and name in ("page", "demo"):
        continue
    f = f"shots/probe_{tag}_{name}.txt"
    with open(f, "w", encoding="utf8") as h:
        print("size 1280x800", "scale 1", "lang en", "theme light", "frames 4", *steps, "frames 6",
              f"shot probe_{tag}_{name}.png", sep=chr(10), file=h)
    try:
        r = subprocess.run([exe, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=240,
                           encoding="utf8", errors="replace")
        print("PROBE", tag, name, r.returncode, r.stderr[-300:].replace(chr(10), " | "), flush=True)
    except subprocess.TimeoutExpired:
        print("PROBE", tag, name, "timeout", flush=True)
