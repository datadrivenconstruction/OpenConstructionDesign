# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Keeps THIRD_PARTY_LICENSES.txt and crates/app/data/licenses.txt equal to what the release ships.

  python tools/licence_lists.py write    rewrite both files (needs `cargo fetch --locked` first)
  python tools/licence_lists.py check    compare both files with cargo tree; prints "differences: 0"

Shipped = packages from the registry on a normal edge (no build scripts; proc macros count, their output is in the program) of the
three release builds: `-p ddc-app -p ddc-cli` and `-p ddc-cli --features link` on the four desktop
targets of release.yml, and `-p ddc-web-editor` on wasm32. THIRD_PARTY_LICENSES.txt lists every
registry package of Cargo.lock, marked shipped or not, with the licence texts found in the
package sources; licenses.txt (shown in the app) lists the shipped ones and the bundled items.
"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gen_third_party as g  # noqa: E402  (its MANUAL list and read_texts are the source of the bundled items)

OUT_FULL = os.path.join(ROOT, "THIRD_PARTY_LICENSES.txt")
OUT_LIST = os.path.join(ROOT, "crates", "app", "data", "licenses.txt")
NATIVE = g.TARGETS
WASM = "wasm32-unknown-unknown"
BUILDS = [(t, ["-p", "ddc-app", "-p", "ddc-cli"]) for t in NATIVE] \
    + [(t, ["-p", "ddc-cli", "--features", "link"]) for t in NATIVE] \
    + [(WASM, ["-p", "ddc-web-editor"])]
BAR = "-" * 78
EQ = "=" * 78
LINE = re.compile(r"^(\S+) v(\S+?)(?: \(proc-macro\))?(?: \((?:[A-Za-z]:|/)[^)]*\))?(?: \(\*\))?$")


def cargo(*a):
    r = subprocess.run(["cargo", *a], cwd=ROOT, capture_output=True, text=True)
    if r.returncode:
        sys.exit("cargo " + " ".join(a) + ": " + r.stderr.strip()[-400:])
    return r.stdout


def shipped_set():
    """{(name, version)} of registry packages linked into the release builds."""
    out = set()
    for target, sel in BUILDS:
        txt = cargo("tree", "--locked", "--offline", "-e", "normal", "--prefix", "none",
                    "--format", "{p}", "--target", target, *sel)
        for ln in txt.splitlines():
            if not ln.strip():
                continue
            if re.search(r"\((?:[A-Za-z]:|/)", ln):
                continue  # a path package is the workspace itself
            m = LINE.match(ln.strip())
            if not m:
                sys.exit("unreadable cargo tree line: " + ln)
            out.add((m.group(1), m.group(2)))
    return out


def lock_packages():
    """Every registry package of Cargo.lock with its licence and source directory."""
    m = json.loads(cargo("metadata", "--locked", "--offline", "--format-version", "1"))
    return {(p["name"], p["version"]): p for p in m["packages"] if p.get("source")}


def key(p):
    return (p[0].lower(), p[1])


def build():
    ship = shipped_set()
    pk = lock_packages()
    missing = sorted(ship - set(pk))
    if missing:
        sys.exit("shipped but not in Cargo.lock: %s" % missing)
    names = sorted(pk, key=key)
    groups, bare = {}, {}
    for n in names:
        texts = list(dict.fromkeys(g.read_texts(pk[n])))
        for t in texts:
            groups.setdefault(t, []).append("%s %s" % n)
        if not texts:
            bare.setdefault(pk[n].get("license") or "unknown", []).append("%s %s" % n)
    for lic, users in bare.items():
        groups.setdefault("Licence: %s, as declared in the package manifest. These packages are published\n"
                          "without a licence file." % lic, []).extend(users)
    old = open(OUT_FULL, encoding="utf-8").read().replace("\r\n", "\n")
    head = old[:old.index("Crates: ")]
    tail = old[old.index(EQ + "\nBundled components and assets"):]
    extra = re.search(r"\n" + BAR + r"\nUsed by: \S+ \S+ \([^)]*\)\n", tail)
    if extra:  # per-file copies of crate texts that an older file kept after the bundled items
        tail = tail[:extra.start() + 1]
    rows = ["%-38s %-26s %-20s %s" % (n, v, "shipped" if (n, v) in ship else "not shipped",
                                      pk[(n, v)].get("license") or "unknown") for n, v in names]
    full = [head + "Crates: %d (%d shipped).\n\n%-38s %-26s %-20s %s\n%s" % (
        len(names), len(ship), "Crate", "Version", "Use", "Licence", "-" * 120)]
    full += rows + ["", "", "FULL LICENCE TEXTS", "", EQ + "\nCrates\n" + EQ]
    body = []
    for t, users in sorted(groups.items(), key=lambda kv: kv[1][0].lower()):
        body.append("%s\nUsed by: %s\n%s\n%s\n" % (BAR, ", ".join(users), BAR, t))
    text = "\n".join(full) + "\n" + "\n".join(body) + "\n" + tail
    lst = "".join("%s|%s|%s\n" % (n, v, pk[(n, v)].get("license") or "unknown") for n, v in names if (n, v) in ship)
    lst += "".join("%s|%s|%s\n" % (n, v or "-", l) for n, v, l, _ in g.MANUAL)
    return text, lst, ship, pk


def check():
    ship = shipped_set()
    pk = lock_packages()
    diffs = []
    full = open(OUT_FULL, encoding="utf-8").read().replace("\r\n", "\n")
    table = {}
    for ln in full.split("\n"):
        m = re.match(r"^(\S+)\s+(\S+)\s+(shipped|not shipped)\s+(.*)$", ln)
        if m and ln[:1] != "-":
            table[(m.group(1), m.group(2))] = (m.group(3), m.group(4))
    for k in sorted(set(pk) - set(table)):
        diffs.append("%s %s: in Cargo.lock, not in the table" % k)
    for k in sorted(set(table) - set(pk)):
        diffs.append("%s %s: in the table, not in Cargo.lock" % k)
    for k in sorted(set(table) & set(pk)):
        use, lic = table[k]
        if (use == "shipped") != (k in ship):
            diffs.append("%s %s: table says %s" % (k + (use,)))
        if lic != (pk[k].get("license") or "unknown"):
            diffs.append("%s %s: licence %s, package says %s" % (k + (lic, pk[k].get("license"))))
    used = set()
    for m in re.finditer(r"^Used by: (.*)$", full, re.M):
        used.update(tuple(x.strip().rsplit(" ", 1)) for x in m.group(1).split(", "))
    for k in sorted(set(pk) - used):
        diffs.append("%s %s: no licence text or manifest line" % k)
    for k in sorted(used - set(pk)):
        diffs.append("%s %s: text of a package that is not in Cargo.lock" % k)
    rows = [ln.split("|") for ln in open(OUT_LIST, encoding="utf-8").read().replace("\r\n", "\n").split("\n") if ln]
    manual = {m[0] for m in g.MANUAL}
    listed = {(r[0], r[1]) for r in rows if r[0] not in manual}
    for k in sorted(ship - listed):
        diffs.append("%s %s: shipped, not in licenses.txt" % k)
    for k in sorted(listed - ship):
        diffs.append("%s %s: in licenses.txt, not shipped" % k)
    for n in sorted(manual - {r[0] for r in rows}):
        diffs.append("%s: bundled item missing from licenses.txt" % n)
    print("shipped: %d, in Cargo.lock: %d" % (len(ship), len(pk)))
    for d in diffs:
        print("DIFF", d)
    print("differences: %d" % len(diffs))
    return 1 if diffs else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["write"]:
        text, lst, ship, pk = build()
        open(OUT_FULL, "w", encoding="utf-8", newline="\n").write(text)
        open(OUT_LIST, "w", encoding="utf-8", newline="\n").write(lst)
        print("wrote %d packages, %d shipped" % (len(pk), len(ship)))
    elif sys.argv[1:] == ["check"]:
        sys.exit(check())
    else:
        sys.exit(__doc__)
