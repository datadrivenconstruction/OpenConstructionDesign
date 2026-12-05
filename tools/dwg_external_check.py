# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Read the .dwg files our writer made with the command-line tools of an
independent open-source DWG reader (dwgread, dwg2dxf).

  python tools/dwg_external_check.py <samples dir> <dir with dwgread and dwg2dxf>

The ddc-io tests write `<name>.dwg` and `<name>.expect.json` when DDC_DWG_SAMPLES names the
samples dir. For every file: dwgread (JSON) and dwg2dxf must exit 0 without an ERROR line, and the
JSON must hold the expected entity counts by kind, layout names and text style flags. The reader
is only run as a test tool in CI; no code of it is linked or shipped. Exit 1 on any difference.
"""
import json
import os
import subprocess
import sys
from collections import Counter

# records the reader lists as entities that the writer does not count as drawn entities
FRAMES = {"BLOCK", "ENDBLK", "SEQEND"}


def summarise(doc):
    """(entity counts by kind, layout names, {style name: flags & 5}) of a dwgread JSON dump."""
    kinds, layouts, styles = Counter(), [], {}
    for o in doc.get("OBJECTS", []):
        ent = o.get("entity")
        if ent:
            if ent not in FRAMES:
                kinds[ent] += 1
            continue
        kind = o.get("object")
        if kind == "LAYOUT":
            name = o.get("layout_name", o.get("name"))
            if name is not None:
                layouts.append(name)
        elif kind == "STYLE":
            if "is_vertical" in o or "is_shape" in o:
                f = (4 if o.get("is_vertical") else 0) | (1 if o.get("is_shape") else 0)
            else:
                f = int(o.get("flag", 0)) & 5
            styles[o.get("name", "")] = f
    return dict(kinds), layouts, styles


def compare(expect, got):
    """Differences between the expected file and a summary, as text lines."""
    kinds, layouts, styles = got
    out = []
    if kinds != expect["by_kind"]:
        out.append(f"entities by kind: expected {expect['by_kind']}, the reader read {kinds}")
    if sorted(layouts) != sorted(expect["layouts"]):
        out.append(f"layouts: expected {sorted(expect['layouts'])}, the reader read {sorted(layouts)}")
    for name, flags in expect["styles"].items():
        if styles.get(name) != flags:
            out.append(f"style {name!r}: expected flags {flags}, the reader read {styles.get(name)}")
    return out


def run(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=120)
    errors = [ln for ln in (p.stdout + p.stderr).splitlines() if "ERROR" in ln]
    return p.returncode, errors


def main(samples, bindir):
    names = sorted(f[:-4] for f in os.listdir(samples) if f.endswith(".dwg"))
    if not names:
        print("no .dwg samples written: the tests did not run")
        return 1
    bad = 0
    for n in names:
        dwg = os.path.join(samples, n + ".dwg")
        js = os.path.join(samples, n + ".json")
        problems = []
        rc, errs = run([os.path.join(bindir, "dwgread"), "-O", "JSON", "-o", js, dwg])
        if rc != 0 or errs:
            problems.append(f"dwgread exit {rc}: {errs[:5]}")
        rc, errs = run([os.path.join(bindir, "dwg2dxf"), "-y", "-o", os.path.join(samples, n + ".dxf"), dwg])
        if rc != 0 or errs:
            problems.append(f"dwg2dxf exit {rc}: {errs[:5]}")
        if os.path.exists(js):
            with open(js, encoding="utf-8", errors="replace") as f:
                doc = json.loads(f.read(), strict=False)
            with open(os.path.join(samples, n + ".expect.json"), encoding="utf-8") as f:
                expect = json.load(f)
            got = summarise(doc)
            problems += compare(expect, got)
            print(f"{n}.dwg: the reader read {sum(got[0].values())} entities {got[0]}, layouts {sorted(got[1])}, styles {got[2]}")
        for p in problems:
            print(f"{n}.dwg: {p}")
        bad += bool(problems)
    print(f"independent DWG reader: {len(names) - bad} of {len(names)} files read as written")
    return 1 if bad else 0


if __name__ == "__main__":
    if len(sys.argv) != 3:
        print(__doc__)
        sys.exit(2)
    sys.exit(main(sys.argv[1], sys.argv[2]))
