# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Type-check a list of branches one after another, each merged onto main, in one target directory.

  python tools/compile_lane.py <main sha> <branch>...
  python tools/compile_lane.py plan   <main sha> <auto|ubuntu|windows> "<list>"   job matrix of a batch
  python tools/compile_lane.py merge  <main sha> "<list>"
  python tools/compile_lane.py settle
  python tools/compile_lane.py blame

The last four are the batch mode of branch-check: one state of main with every branch of the list,
compiled once, tested once. The list is `<branch> [ddc-crate ...] [app test filter ...]; <branch> ...`;
a branch without crates brings the crates it changes. `merge` leaves a branch out that conflicts,
`settle` leaves a branch out that does not compile, `blame` runs only the red tests again on the
first k branches and halves k until it names the branch whose merge turned each of them red. The state
is kept in batch.json; a branch left out or named is red, and so is the run.

Every branch gets every check, also after a red one; an error in one branch never stops the next.
Prints `OK` or the first errors per branch, writes the same to GITHUB_STEP_SUMMARY and ends 1 when
any branch is red. Moves HEAD of the checkout: run it from a copy of this file (branch-check does).
"""
import json
import os
import re
import subprocess
import sys
import time
import zlib

FEATURES = ("ddc-app/generator,ddc-gen/generator,ddc-model/generator,ddc-model/test-hooks,ddc-io/link,"
            "ddc-io/test-hooks,ddc-link/mock-erp,ddc-cli/link,ddc-cli/ai-photo")
BASE = ["cargo", "check", "--locked", "--keep-going", "--message-format=short"]
CHECKS = (
    ("tests", BASE + ["--workspace", "--tests"]),
    ("tests with generator, link, mock-erp", BASE + ["--workspace", "--tests", "--features", FEATURES]),
    ("browser build (wasm32)", BASE + ["-p", "ddc-web-editor", "--target", "wasm32-unknown-unknown"]),
)
ERROR = re.compile(r"^(error|[^ \n]+:\d+:\d+: error)", re.M)
FIRST = 15


def sh(args):
    """(exit code, stdout and stderr)"""
    p = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace")
    return p.returncode, re.sub(r"\x1b\[[0-9;]*m", "", p.stdout)


def first_errors(out):
    lines = [x for x in out.splitlines() if ERROR.match(x)]
    return lines[:FIRST] if lines else out.strip().splitlines()[-FIRST:]


def windows_only(changed, patterns):
    """The changed files that this ubuntu run does not compile."""
    out = []
    for f in changed:
        if any(re.search(p, f) for p in patterns):
            out.append(f)
        elif f.endswith(".rs"):
            code, text = sh(["git", "show", f"HEAD:{f}"])
            if not code and re.search(r'cfg\((target_os *= *"windows"|windows)\)|cfg\(not\(windows\)\)|windows_sys|winapi', text):
                out.append(f)
    return out


def commit_of(branch, run):
    for ref in (f"origin/{branch}", branch):
        code, sha = run(["git", "rev-parse", "-q", "--verify", f"{ref}^{{commit}}"])
        if not code:
            return sha.strip()
    return None


def load_patterns():
    try:
        with open(os.path.join("tools", "windows_paths.txt"), encoding="utf-8") as f:
            return [x.strip() for x in f if x.strip() and not x.startswith("#")]
    except OSError:
        return []


def check(branch, main, patterns, run=sh):
    """(red, report lines) of one branch merged onto main."""
    sha = commit_of(branch, run)
    if not sha:
        return True, ["no such ref"]
    code, out = run(["git", "checkout", "-q", "-f", "--detach", sha])
    if code:
        return True, ["checkout failed", *out.splitlines()[-5:]]
    code, out = run(["git", "merge", "--no-edit", "-q", main])
    if code and run(["git", "diff", "--name-only", "--diff-filter=U"])[1].split() == ["README.md"]:
        # only the README collides: the one of main wins, it is no code
        run(["git", "checkout", "-q", "--theirs", "README.md"])
        run(["git", "add", "README.md"])
        code, out = run(["git", "commit", "-q", "--no-edit"])
    if code:
        run(["git", "merge", "--abort"])
        return True, [f"{sha[:8]}: conflict with main", *out.splitlines()[:FIRST]]
    report, red = [f"at {sha[:8]}"], False
    for name, cmd in CHECKS:
        start = time.monotonic()
        code, out = run(cmd)
        report.append(f"{name}: {'OK' if not code else 'ERROR'} ({time.monotonic() - start:.0f} s)")
        if code:
            red = True
            report += ["  " + x for x in first_errors(out)]
    code, changed = run(["git", "diff", "--name-only", "--diff-filter=d", main, "HEAD"])
    win = windows_only(changed.split(), patterns) if not code else []
    if win:
        report.append("not compiled here (Windows code): " + " ".join(win[:5]))
    return red, report


STATE = "batch.json"
BLAME_MIN = 60  # minutes `blame` may start new probes; what is left is reported as not placed
NOT_BY_NAME = ("ddc-app", "ddc-cli", "ddc-web-editor")  # tested only when a list names them


def parse_list(text):
    """[{branch, crates, filters}] of a batch list."""
    rows = []
    for part in re.split(r"[;\n]", text):
        words = part.split()
        if not words:
            continue
        if "ddc-app" in words[1:]:
            sys.exit(f"{words[0]}: ddc-app is the whole app suite; name app tests as filters")
        rows.append({"branch": words[0], "crates": [w for w in words[1:] if w.startswith("ddc-")],
                     "filters": [w for w in words[1:] if not w.startswith("ddc-")]})
    names = [r["branch"] for r in rows]
    if not rows or len(set(names)) != len(names):
        sys.exit("the list names no branch, or one twice")
    return rows


def as_list(rows):
    return "; ".join(" ".join([r["branch"], *r["crates"], *r["filters"]]) for r in rows)


def union(rows, key):
    return list(dict.fromkeys(w for r in rows for w in r[key]))


def changed_files(main, sha, run):
    code, out = run(["git", "diff", "--name-only", f"{main}...{sha}"])
    if code:
        raise RuntimeError(out.strip()[-300:])
    return out.split()


def plan(main, os_, text, run=sh):
    """Matrix rows: the branches with Windows code on windows, the others together on ubuntu."""
    patterns, groups = load_patterns(), {"ubuntu-latest": [], "windows-latest": []}
    for r in parse_list(text):
        sha, win = commit_of(r["branch"], run), False
        if sha and os_ == "auto":
            run(["git", "checkout", "-q", "-f", "--detach", sha])
            win = bool(windows_only(changed_files(main, sha, run), patterns))
        groups["windows-latest" if win or os_ == "windows" else "ubuntu-latest"].append(r)
    run(["git", "checkout", "-q", "-f", "--detach", main])
    used = [(o, rows) for o, rows in groups.items() if rows]
    return [{"side": "with", "branch": "batch", "ref": main, "pkgs": "", "sfx": "" if i == 0 else f"-{i + 1}",
             "os": o, "batch": as_list(rows)} for i, (o, rows) in enumerate(used)]


def compose(main, rows, run):
    """HEAD = main with the branches merged in order; returns [(row, why)] of those that did not merge."""
    code, out = run(["git", "checkout", "-q", "-f", "--detach", main])
    if code:
        raise RuntimeError(f"checkout failed: {out.strip()[-300:]}")
    bad = []
    for r in rows:
        code, out = run(["git", "merge", "--no-ff", "--no-edit", "-q", r["sha"]])
        if not code:
            continue
        files = run(["git", "diff", "--name-only", "--diff-filter=U"])[1].split()
        if files == ["README.md"]:
            # as for a single branch: the README already in the batch wins, it is no code
            run(["git", "checkout", "-q", "--ours", "README.md"])
            run(["git", "add", "README.md"])
            if not run(["git", "commit", "-q", "--no-edit"])[0]:
                continue
        run(["git", "merge", "--abort"])
        bad.append((r, files[:5]))
    return bad


def shared_base(main, rows, run):
    """The newest commit all the branches hold and main does not (an unfinished train they start from), or None."""
    code, out = run(["git", "merge-base", "--octopus", *(r["sha"] for r in rows)])
    base = out.strip()
    if code or not base or base in {r["sha"] for r in rows} or not run(["git", "merge-base", "--is-ancestor", base, main])[0]:
        return None
    return base


def merge(main, text, run=sh):
    st = {"main": main, "in": [], "out": [], "red": {}, "notes": []}
    for r in parse_list(text):
        sha = commit_of(r["branch"], run)
        if not sha:
            st["out"].append([r["branch"], "no such ref"])
            continue
        r["sha"], r["files"] = sha, changed_files(main, sha, run)
        r["crates_of"] = r["crates"] or sorted({"ddc-" + f.split("/")[1] for f in r["files"] if f.startswith("crates/")})
        st["in"].append(r)
    for r, files in compose(main, st["in"], run):
        st["in"].remove(r)
        with_main = bool(compose(main, [r], run))
        st["out"].append([r["branch"], f"conflict with {'main' if with_main else 'an earlier branch of the list'}: {' '.join(files)}"])
    # the probes above moved HEAD
    if compose(main, st["in"], run):
        raise RuntimeError("the branches merged once and not again")
    return st


def packages(rows):
    """The crates tested whole, by the rule of the tests step."""
    named = union(rows, "crates")
    return [c for c in union(rows, "crates_of") if c not in NOT_BY_NAME or (c in named and c != "ddc-app")]


def build_commands(rows):
    """What the steps `compile first` and `tests` compile."""
    cmds = [["cargo", "test", "--no-run", "--locked", "-p", p] for p in packages(rows)]
    if union(rows, "filters") or any(f.startswith("crates/app/") for r in rows for f in r["files"]):
        return cmds + [["cargo", "test", "--no-run", "--locked", "-p", "ddc-app"],
                       ["cargo", "test", "--no-run", "--locked", "-p", "ddc-app", "-p", "ddc-cli"]]
    return cmds + [["cargo", "check", "--locked", "-p", "ddc-app", "-p", "ddc-cli", "--tests"]]


def settle(st, run=sh, out=print):
    """Compile the state; as long as it does not, find the branch that breaks it and leave it out."""
    main = st["main"]
    while st["in"]:
        for cmd in build_commands(st["in"]):
            code, text = run(cmd)
            out(f"{' '.join(cmd)}: {'ERROR' if code else 'OK'}")
            if code:
                break
        else:
            return
        lo, hi, errors = 0, len(st["in"]), first_errors(text)
        while hi - lo > 1:
            mid = (lo + hi) // 2
            compose(main, st["in"][:mid], run)
            code, text = run(cmd)
            out(f"  first {mid} of {len(st['in'])}: {'ERROR' if code else 'OK'}")
            if code:
                hi, errors = mid, first_errors(text)
            else:
                lo = mid
        if hi == 1:
            compose(main, [], run)
            if run(cmd)[0]:
                raise RuntimeError("main itself does not compile: " + " ".join(cmd))
        bad = st["in"].pop(hi - 1)
        st["out"].append([bad["branch"], "does not compile" + (" after the branches before it" if hi > 1 else "") + "\n" + "\n".join(errors)])
        out(f"left out: {bad['branch']}")
        compose(main, st["in"], run)


SECTION = re.compile(r"== cargo test (?:--features \S+: )?-p (\S+)(.*)")
COMMANDS = {  # `[name] exit N` lines of check.log that one command decides
    "name lint": [sys.executable, "tools/name_lint.py"],
    "spdx headers": [sys.executable, "tools/spdx_headers.py"],
    "readme paths": [sys.executable, "tools/readme_paths.py"],
    "i18n files": [sys.executable, "tools/i18n_work.py", "check"],
    "link cli": ["cargo", "test", "--locked", "-p", "ddc-cli", "--features", "link", "--test", "publish"],
}


def reds(log):
    """({(crate, flags): failed tests}, [red commands], [other red lines]) of check.log. `flags` are the
    --features and --test arguments the tests ran with; listed known failures are not red."""
    tests, commands, other = {}, [], []
    crate = flags = None
    explained, block, verdict = set(), None, False
    for line in log.splitlines():
        line = line.rstrip()
        if m := SECTION.match(line):
            crate, flags = m[1], tuple(re.findall(r"--(?:features|test) \S+", m[2]))
        elif line.startswith("==== test verdict for "):
            verdict, block = True, None
        elif verdict and (m := re.match(r"(Failed tests|Problems|Unfinished features|Timing measurements)\b.*: \d+$", line)):
            block = m[1].split()[0]
        elif verdict and line.startswith("    ") and block == "Failed":
            tests.setdefault((crate, flags), []).append(line.strip())
            explained.add(crate)
        elif verdict and line.startswith("    ") and block == "Problems":
            # "n targets failed" beside named tests says the same red again; anything else stands alone
            other.append(line.strip())
            explained.add(crate)
        elif line.startswith("verdict: "):
            verdict = False
        elif line.startswith("no test of ddc-app matches the filter "):
            other.append(line)
        elif m := re.match(r"\[(.+)\] exit ([1-9]\d*)$", line):
            if m[1] in COMMANDS:
                commands.append(m[1])
            elif m[1].split()[0] not in explained:
                other.append(line)
    return tests, commands, other


def probe(items, run):
    """The items that are red at HEAD, or None when HEAD does not compile."""
    red = set()
    for item in items:
        if item[0] == "command" and run(COMMANDS[item[1]])[0]:
            red.add(item)
    groups = {}
    for item in items:
        if item[0] == "test":
            groups.setdefault((item[1], item[2]), []).append(item)
    for (crate, flags), its in groups.items():
        base = ["cargo", "test", "--locked", "--no-fail-fast", "-p", crate, *(w for f in flags for w in f.split())]
        if run([*base, "--no-run"])[0]:
            return None
        code, text = run([*base, "--", "--exact", *(i[3] for i in its)])
        ok = set(re.findall(r"^test (\S+)(?: - should panic)? \.\.\. ok$", text, re.M))
        ran = {i for i in its if re.search(rf"^test {re.escape(i[3])}(?: - should panic)? \.\.\. ", text, re.M)}
        # a test this state does not have is not red here: the branch that brings it is the one to name
        red |= {i for i in ran if i[3] not in ok} if code else set()
        if code and not ran:
            return None
    return red


def blame(st, log, run=sh, out=print, clock=time.monotonic):
    """Name the branch of every red: rerun only the reds, halving the branches."""
    rows, main, start = st["in"], st["main"], clock()
    tests, commands, other = reds(log)
    items = [("test", c, f, t) for (c, f), ts in tests.items() for t in dict.fromkeys(ts)]
    items += [("command", c) for c in dict.fromkeys(commands)]
    show = lambda i: f"{i[1]} {i[3]}" if i[0] == "test" else i[1]
    for line in other:
        m = re.search(r"matches the filter '([^']+)'", line)
        owners = [r["branch"] for r in rows if m and m[1] in r["filters"]]
        for b in owners:
            st["red"].setdefault(b, []).append(line)
        if not owners:
            st["unplaced"] = st.get("unplaced", []) + [line]
    unplaced = st.setdefault("unplaced", [])
    if not items or not rows:
        return
    still = probe(items, run)
    if still is None:
        unplaced += [show(i) for i in items]
        return
    st["notes"] += [f"red once, green when run again alone: {show(i)}" for i in items if i not in still]
    # what is red without the branches belongs to none of them; the search below then starts from a green state
    base = shared_base(main, rows, run)
    old = None
    if base and not compose(main, [{"sha": base}], run):
        old = probe([i for i in items if i in still], run)
    if old is None:
        base = None
        compose(main, [], run)
        old = probe([i for i in items if i in still], run)
    if old is None:
        unplaced += [show(i) for i in items if i in still]
        compose(main, rows, run)
        return
    out(f"{'main with the shared base ' + base[:8] if base else 'main alone'}: {len(old)} of {len(still)} red")
    if base and old:
        st["base"] = [base, [show(i) for i in items if i in old]]
    else:
        st["notes"] += [f"red on main without any branch: {show(i)}" for i in items if i in old]
    todo = [(0, len(rows), [i for i in items if i in still and i not in old])]
    while todo:
        lo, hi, its = todo.pop()
        if not its:
            continue
        if hi - lo == 1:
            st["red"].setdefault(rows[hi - 1]["branch"], []).extend(show(i) for i in its)
            continue
        mid, red = (lo + hi) // 2, None
        # a prefix that does not compile says nothing about the tests: take the nearest one that does
        for k in sorted(range(lo + 1, hi), key=lambda k: abs(k - mid)):
            if clock() - start > BLAME_MIN * 60:
                break
            compose(main, rows[:k], run)
            red = probe(its, run)
            out(f"first {k} of {len(rows)} branches: " + ("does not compile" if red is None else f"{len(red)} of {len(its)} red"))
            if red is not None:
                break
        if red is None:
            unplaced += [f"{show(i)} (one of: {' '.join(r['branch'] for r in rows[lo:hi])})" for i in its]
            continue
        todo += [(lo, k, [i for i in its if i in red]), (k, hi, [i for i in its if i not in red])]
    compose(main, rows, run)


def verdicts(st):
    """Report lines; a branch is GREEN only when no red is left without a name."""
    # reds of the shared base keep the batch red: they would land with the first of the branches
    base, theirs = st.get("base") or (None, [])
    lines = [f"RED BASE {base[:8]}, shared by all the branches", *("    " + x for x in theirs)] if base else []
    for r in st["in"]:
        red = st["red"].get(r["branch"])
        v = "RED" if red else "UNCLEAR" if st.get("unplaced") else "GREEN BUT FOR ITS BASE" if base else "GREEN"
        lines += [f"{v} {r['branch']} {r['sha'][:8]}", *("    " + x for x in red or ())]
    lines += [f"RED {b}: left out, {why}" for b, why in st["out"]]
    lines += [f"NOT PLACED {x}" for x in st.get("unplaced", [])] + [f"NOTE {x}" for x in st["notes"]]
    return lines


def batch(argv, run=sh, out=print):
    if argv[0] == "plan":
        out(json.dumps(plan(*argv[1:], run=run)))
        return 0
    if argv[0] == "merge":
        st = merge(*argv[1:], run=run)
    else:
        with open(STATE, encoding="utf-8") as f:
            st = json.load(f)
    try:
        if argv[0] == "settle":
            settle(st, run, out)
            with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as f:
                f.write(f"pkgs={' '.join(union(st['in'], 'crates_of'))}\nBATCH_CRATES={' '.join(union(st['in'], 'crates'))}\n"
                        f"BATCH_FILTER={' '.join(union(st['in'], 'filters'))}\n")
        elif argv[0] == "blame":
            log = ""
            if os.path.exists("check.log"):
                with open("check.log", encoding="utf-8", errors="replace") as f:
                    log = f.read()
            if "\n[check app] exit" not in "\n" + log:
                st["unplaced"] = ["the tests did not run to their end"]
            blame(st, log, run, out)
    finally:
        with open(STATE, "w", encoding="utf-8") as f:
            json.dump(st, f, indent=1)
    if argv[0] == "blame" or st["out"]:
        text = "\n".join(["== batch verdicts", *verdicts(st)] if argv[0] == "blame" else [f"left out: {b}: {why}" for b, why in st["out"]])
        out(text)
        if argv[0] == "blame" and os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
                f.write(f"### batch\n\n```\n{text}\n```\n")
    return 0 if st["in"] or argv[0] == "blame" else 1


def part(names, k, n, secs):
    """The tests of part k of n. A measured test goes by its seconds, any other by its name alone, so that a
    test is in the same part on both sides of a comparison."""
    load, at = [0.0] * n, {}
    for t in sorted(secs, key=lambda t: (-secs[t], t)):
        at[t] = load.index(min(load))
        load[at[t]] += secs[t]
    return [t for t in names if at.get(t, zlib.crc32(t.encode()) % n) == k - 1]


def write_part(crate, which, timing, dest, run=sh, out=print):
    k, n = map(int, which.split("/"))
    code, text = run(["cargo", "test", "--locked", "-p", crate, "--", "--list"])
    names = sorted({m[1] for m in re.finditer(r"^(.+): test\r?$", text, re.M)})
    if code or not names:
        out(text[-3000:])
        return 1
    with open(timing, encoding="utf-8") as f:
        mine = part(names, k, n, json.load(f).get(crate + "/tests", {}))
    if not mine:  # no filter would run every test
        out(f"part {which} of {crate} is empty")
        return 1
    with open(dest, "w", encoding="utf-8", newline="\n") as f:
        f.writelines(t + "\n" for t in mine)
    out(f"part {which} of {crate}: {len(mine)} of {len(names)} tests")
    return 0


def main(argv, run=sh, out=print):
    if argv and argv[0] == "part":
        return write_part(*argv[1:], run=run, out=out)
    if argv and argv[0] in ("plan", "merge", "settle", "blame"):
        return batch(argv, run, out)
    main_sha, *branches = argv
    assert branches, "no branch named"
    patterns = load_patterns()
    verdicts, summary = [], os.environ.get("GITHUB_STEP_SUMMARY")
    for branch in branches:
        out(f"::group::{branch}")
        try:
            red, report = check(branch, main_sha, patterns, run)
        except Exception as e:  # one broken branch must not end the lane
            red, report = True, [f"{type(e).__name__}: {e}"]
        out("\n".join(report))
        out("::endgroup::")
        verdicts.append(f"{branch}: {'ERROR' if red else 'OK'}")
        out(verdicts[-1])
        if summary:
            with open(summary, "a", encoding="utf-8") as f:
                f.write(f"### {verdicts[-1]}\n\n```\n" + "\n".join(report) + "\n```\n")
    out("\n".join(["== verdicts", *verdicts]))
    return 1 if any(v.endswith(": ERROR") for v in verdicts) else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
