# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Every icon name the code asks for is drawn, and every drawn glyph is in every embedded set.

Usage: python tools/icons/check_names.py [rev]   (without rev: the working tree). Exit 1 on a gap."""
import os
import re
import subprocess
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
REV = sys.argv[1] if len(sys.argv) > 1 else None
V4 = "docs/design/icons_v4"
PICK = "assets/icons_pick"
SETS = [f"{V4}/{d}/{s}" for d in ("outline", "duotone", "filled") for s in (16, 20, 24)] + [
    f"{PICK}/{d}/{s}" for d in ("hierarchical", "color", "monoline", "isometric") for s in (16, 20, 24)
]
NAME = r'"([a-z][a-z0-9]*(?:-[a-z0-9]+)*(?:\.fill)?)"'
# literals that name an icon: an `icon:` field, or an argument of a call named like an icon draw
USES = [
    re.compile(r"\bicon:\s*(?:Some\()?\s*" + NAME),
    re.compile(r"\b(?<!self\.)(?:icon_button(?:_why|_danger)?|glyph_button)\s*\([^\";{}]{0,80}?" + NAME),
]


def git(*args, data=None):
    return subprocess.run(["git", "-C", ROOT, *args], input=data, capture_output=True, check=True, timeout=300).stdout


def files(*prefixes):
    if REV:
        return git("ls-tree", "-r", "--name-only", REV, "--", *prefixes).decode().splitlines()
    out = []
    for p in prefixes:
        for base, _, names in os.walk(os.path.join(ROOT, p)):
            out += [os.path.relpath(os.path.join(base, n), ROOT).replace(os.sep, "/") for n in names]
    return out


def read(paths):
    if not REV:
        return {p: open(os.path.join(ROOT, p), encoding="utf-8", errors="replace").read() for p in paths}
    raw = git("cat-file", "--batch", data="".join(f"{REV}:{p}\n" for p in paths).encode())
    out, pos = {}, 0
    for p in paths:
        nl = raw.index(b"\n", pos)
        size = int(raw[pos:nl].split()[2])
        out[p] = raw[nl + 1 : nl + 1 + size].decode("utf-8", "replace")
        pos = nl + 2 + size
    return out


def main():
    have = {d: set() for d in SETS}
    for f in files(V4, PICK):
        d, _, n = f.rpartition("/")
        if d in have and n.endswith(".svg"):
            have[d].add(n[:-4])
    glyphs = have[f"{V4}/outline/24"]
    bad = [f"{d}: no {n}.svg" for d in SETS for n in sorted(glyphs - have[d])]

    src = [f for f in files("crates") if f.endswith(".rs") or re.search(r"/commands[^/]*(\.d/[^/]+)?\.json$", f)]
    text = read(src)
    aliases = set()
    for p, t in text.items():
        if p == "crates/ui/src/icons.rs":
            m = re.search(r"fn older\(.*?\n}", t, re.S)
            arms = re.findall(r'((?:"[a-z0-9-]+"\s*\|?\s*)+)=>', m.group(0) if m else "")
            aliases = {a for arm in arms for a in re.findall(r'"([a-z0-9-]+)"', arm)}
    uses = 0
    for p, t in sorted(text.items()):
        if p.endswith(".json"):
            found = re.findall(r'"icon"\s*:\s*' + NAME, t)
        else:
            # test modules ask for unknown names on purpose
            if re.search(r"(^|/)tests?(/|\.rs$)|_tests?\.rs$", p):
                continue
            t = t.split("#[cfg(test)]\nmod tests")[0]
            found = [n for rx in USES for n in rx.findall(t)]
        for n in found:
            uses += 1
            bare = n[:-5] if n.endswith(".fill") else n
            if bare not in glyphs and bare not in aliases:
                bad.append(f"{p}: '{n}' is not in the pack")
    for line in bad:
        print(line)
    print(f"{len(glyphs)} glyphs, {len(SETS)} sets, {uses} names used, {len(bad)} gaps")
    return 1 if bad or uses < 500 else 0


if __name__ == "__main__":
    sys.exit(main())
