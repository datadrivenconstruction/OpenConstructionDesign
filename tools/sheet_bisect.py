# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Which commits moved the golden sheet fingerprints, and the sheets before and after, as SVG."""
import os, pathlib, subprocess, sys, time

ROOT = pathlib.Path.cwd()
OUT = ROOT / "shots"
WT = ROOT.parent / "gold-wt"
TEST = "crates/io/tests/golden_sheets.rs"
TSV = "crates/io/tests/data/golden_sheets.tsv"
OLD, NEW = os.environ["OLD"], os.environ["NEW"]
EXTRA = ["doc_text", "data_export"]


def git(*a, cwd=ROOT):
    return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True, encoding="utf-8").stdout.strip()


def say(s):
    print(s, flush=True)
    with open(OUT / "bisect.txt", "a", encoding="utf-8") as f:
        f.write(s + "\n")


def patch(extra):
    p = WT / TEST
    s = p.read_text(encoding="utf-8")
    mark = "let (h, n) = fingerprint(&svg);"
    assert mark in s, "the test changed shape"
    s = s.replace(mark, mark + '\n        if let Ok(d) = std::env::var("SHEET_SVG_DIR") { std::fs::write(format!("{d}/{name}_{}.svg", def.number), &svg).unwrap(); }')
    if extra:
        first = 'include_str!("../../ui/data/i18n/en/dset.json"),'
        add = "".join(f'\n        include_str!("../../ui/data/i18n/en/{n}.json"),' for n in EXTRA
                      if (WT / f"crates/ui/data/i18n/en/{n}.json").exists() and f"en/{n}.json" not in s)
        s = s.replace(first, first + add)
    p.write_text(s, encoding="utf-8")


cache = {}


def rows(c, extra=False, tag=None):
    """{model/sheet: (hash, labels)} at commit c, or None when it does not build."""
    if (c, extra) in cache and not tag:
        return cache[c, extra]
    t = time.time()
    git("checkout", "-qf", c, cwd=WT)
    patch(extra)
    env = dict(os.environ, BLESS="1")
    if tag:
        (OUT / tag).mkdir(exist_ok=True)
        env["SHEET_SVG_DIR"] = str(OUT / tag)
    def run():
        return subprocess.run(["cargo", "test", "-p", "ddc-io", "--test", "golden_sheets"], cwd=WT, env=env,
                              capture_output=True, text=True, encoding="utf-8", errors="replace")

    r = run()
    # a commit that does not build gets the later commit that repaired the build
    fix = os.environ.get("FIX")
    if r.returncode and fix:
        diff = subprocess.run(["git", "diff", f"{fix}~1", fix, "--", "crates"], cwd=ROOT, check=True, capture_output=True).stdout
        if subprocess.run(["git", "apply", "--3way"], cwd=WT, input=diff).returncode == 0:
            r = run()
        else:
            git("reset", "-q", "--hard", cwd=WT)
    got = None
    if r.returncode == 0:
        got = {}
        for line in (WT / TSV).read_text(encoding="utf-8").splitlines():
            m, sheet, h, n = line.split("\t")
            got[f"{m}_{sheet}"] = (h, n)
        if tag:
            (OUT / tag / "golden_sheets.tsv").write_bytes((WT / TSV).read_bytes())
    else:
        say(f"{c[:9]} did not run: " + " | ".join([x for x in r.stderr.splitlines() if x.startswith("error")][:3]))
    say(f"ran {c[:9]} extra={extra} in {time.time() - t:.0f} s")
    cache[c, extra] = got
    return got


def search(chain, a, b, ra, rb, depth=0):
    """Every step between chain[a] and chain[b] that changes a fingerprint."""
    if ra == rb:
        return
    if b - a > 1:
        mid = (a + b) // 2
        for m in sorted(range(a + 1, b), key=lambda i: abs(i - mid))[:6]:
            rm = rows(chain[m])
            if rm is not None:
                search(chain, a, m, ra, rm, depth)
                search(chain, m, b, rm, rb, depth)
                return
    moved = [f"{k} {ra.get(k, ('-', '-'))[1]}->{rb.get(k, ('-', '-'))[1]}" for k in sorted(set(ra) | set(rb)) if ra.get(k) != rb.get(k)]
    parents = git("log", "-1", "--format=%P", chain[b]).split()
    say(f"CAUSE {git('log', '-1', '--format=%h %s', chain[b])} (after {chain[a][:9]}, parents {' '.join(p[:9] for p in parents)}): {', '.join(moved)}")
    # a merge is not a cause: walk the branch it brought in
    for side in parents[1:]:
        base = git("merge-base", parents[0], side)
        sub = [base] + git("rev-list", "--first-parent", "--reverse", f"{base}..{side}").splitlines()
        rx, ry = rows(base), rows(side)
        if len(sub) > 1 and rx is not None and ry is not None and depth < 4:
            say(f"inside {chain[b][:9]}: {len(sub) - 1} steps {base[:9]}..{side[:9]}")
            search(sub, 0, len(sub) - 1, rx, ry, depth + 1)


OUT.mkdir(exist_ok=True)
git("worktree", "add", "-f", "--detach", str(WT), OLD)
chain = [git("rev-parse", OLD)] + git("rev-list", "--first-parent", "--reverse", f"{OLD}..{NEW}").splitlines()
say(f"{len(chain) - 1} first-parent steps from {OLD} to {NEW}")
ra = rows(chain[0], tag="old")
rb = rows(chain[-1], tag="new")
full = rows(chain[-1], extra=True, tag="new-catalog")
if None in (ra, rb, full):
    sys.exit("an end of the range does not run")
for k in sorted(set(ra) | set(full)):
    a, b, f = ra.get(k, ("-", "-")), rb.get(k, ("-", "-")), full.get(k, ("-", "-"))
    say(f"SHEET {k}: labels {a[1]} -> {b[1]} (full catalog {f[1]}){' changed' if a != b else ''}{' catalog' if b != f else ''}")
search(chain, 0, len(chain) - 1, ra, rb)
