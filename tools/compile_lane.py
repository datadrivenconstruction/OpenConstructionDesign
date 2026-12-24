# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Type-check a list of branches one after another, each merged onto main, in one target directory.

  python tools/compile_lane.py <main sha> <branch>...

Every branch gets every check, also after a red one; an error in one branch never stops the next.
Prints `OK` or the first errors per branch, writes the same to GITHUB_STEP_SUMMARY and ends 1 when
any branch is red. Moves HEAD of the checkout: run it from a copy of this file (branch-check does).
"""
import os
import re
import subprocess
import sys
import time

FEATURES = ("ddc-app/generator,ddc-gen/generator,ddc-model/generator,ddc-model/test-hooks,ddc-io/link,"
            "ddc-io/test-hooks,ddc-link/mock-erp,ddc-cli/link,ddc-cli/ai-photo")
BASE = ["cargo", "check", "--locked", "--keep-going", "--message-format=short"]
CHECKS = (
    ("tests", BASE + ["--workspace", "--tests"]),
    ("tests with generator, link, mock-erp", BASE + ["--workspace", "--tests", "--features", FEATURES]),
    ("browser build (wasm32)", BASE + ["-p", "ddc-web-editor", "--target", "wasm32-unknown-unknown"]),
    # each alone: with ddc-app named beside ddc-cli the features unify and the headless app is never built
    ("headless ddc-cli (link)", BASE + ["-p", "ddc-cli", "--features", "link", "--tests"]),
    ("headless ddc-app (no gui, no link)", BASE + ["-p", "ddc-app", "--no-default-features", "--lib"]),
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


def check(branch, main, patterns, run=sh):
    """(red, report lines) of one branch merged onto main."""
    for ref in (f"origin/{branch}", branch):
        code, sha = run(["git", "rev-parse", "-q", "--verify", f"{ref}^{{commit}}"])
        if not code:
            break
    else:
        return True, ["no such ref"]
    sha = sha.strip()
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


def main(argv, run=sh, out=print):
    main_sha, *branches = argv
    assert branches, "no branch named"
    try:
        with open(os.path.join("tools", "windows_paths.txt"), encoding="utf-8") as f:
            patterns = [x.strip() for x in f if x.strip() and not x.startswith("#")]
    except OSError:
        patterns = []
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
