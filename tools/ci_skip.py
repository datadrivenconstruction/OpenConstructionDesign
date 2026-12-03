# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Does this commit already have a finished ci run of at least the same systems?

  python tools/ci_skip.py <owner/repo> <sha> <own run id> <system>...

Prints `skip=true`, `prior=<conclusion>` and `url=<run>` for GITHUB_OUTPUT when the newest such run
exists, otherwise `skip=false`. Every error prints `skip=false`: the tests then run.

  python tools/ci_skip.py green <gate|full> <owner/repo> <sha> <own run id>

The strict form that ci.yml uses: `skip=true` only when a finished run of exactly this commit is green
in every required job, and for `full` also ran the generator and heavy jobs. Never a red, cancelled,
partial or skipped run.
"""
import json
import os
import re
import subprocess
import sys


def api(path, key):
    out = subprocess.run(["gh", "api", "--paginate", "--jq", f".{key}[]", path],
                         capture_output=True, check=True, timeout=60, encoding="utf-8").stdout
    return [json.loads(line) for line in out.splitlines() if line.strip()]


def covers(jobs, systems):
    """Every job really ran (a run that itself was skipped has skipped jobs, a cancelled one
    cancelled jobs) and the tests ran on every system."""
    ran = [j for j in jobs if j["name"] != "commit already checked"]  # skipped outside the schedule
    if any(j["conclusion"] not in ("success", "failure") for j in ran):
        return False
    tests = [j["name"] for j in ran if j["name"].startswith("test ")]
    return (any(j["name"] == "ci ok" for j in ran)
            and all(any(t.endswith(f"({s})") for t in tests) for s in systems))


def find(runs, jobs_of, sha, own, systems):
    """Newest completed run of `sha` that covers `systems`; a pull request run tests a merge commit."""
    for r in sorted(runs, key=lambda r: r["run_number"], reverse=True):
        if (r["head_sha"] == sha and str(r["id"]) != own and r["status"] == "completed"
                and r["event"] in ("schedule", "workflow_dispatch")
                and r["conclusion"] in ("success", "failure") and covers(jobs_of(r["id"]), systems)):
            return r
    return None


REQUIRED = ("plan", "licence and trademark lint (required)", "clippy (warnings allowed)",
            "supply chain (required)", "browser build check (wasm32)", "gate ok")
# report without blocking, or run only for a preview
ADVISORY = ("generator ", "timing and heavy ", "uq quality bench", "fmt (advisory)", "macOS build check",
            "preview plan", "preview release")
GATE, FULL = ("windows-latest",), ("windows-latest", "ubuntu-latest")


def units(ci_yml):
    """How many jobs the test, generator and heavy matrices of ci.yml have per system."""
    out = {}
    for name in ("test", "generator", "heavy"):
        block = re.search(rf"^  {name}:\n(.*?)(?=^  \S)", ci_yml, re.M | re.S).group(1)
        out[name] = len(re.findall(r"^ +- \{crate: ", block, re.M))
        assert out[name], name
    return out


def is_green(jobs, scope, want):
    """Every required job ran and is green; the number of test jobs is the one ci.yml asks for."""
    by = {}
    for j in jobs:
        by.setdefault(j["name"], []).append(j["conclusion"])
    if any(by.get(n) != ["success"] for n in REQUIRED):
        return False
    if any(j["conclusion"] != "success" for j in jobs if not j["name"].startswith(ADVISORY)):
        return False
    count = lambda start, end: sum(n.startswith(start) and n.endswith(end) for n in by)
    for system in FULL if scope == "full" else GATE:
        if count("test ", f"({system})") != want["test"]:
            return False
    if scope == "full":
        # these do not block, but they must have finished
        rest = [j for j in jobs if j["name"].startswith(("generator ", "timing and heavy "))]
        if any(j["conclusion"] not in ("success", "failure") for j in rest):
            return False
        if count("generator ", "") != want["generator"] or any(
                count("timing and heavy ", f"({s}, non-blocking)") != want["heavy"] for s in FULL):
            return False
    return True


def find_green(runs, jobs_of, sha, own, scope, want):
    """The newest green run of this commit. A newer finished run that failed wins: then nothing is skipped."""
    for r in sorted(runs, key=lambda r: r["run_number"], reverse=True):
        if (r["head_sha"] != sha or str(r["id"]) == own or r["status"] != "completed"
                or r["event"] not in ("push", "schedule", "workflow_dispatch")
                or r["conclusion"] in ("cancelled", "skipped")):
            continue
        if r["conclusion"] != "success":
            return None
        if is_green(jobs_of(r["id"]), scope, want):
            return r
    return None


def main_green(argv):
    r = None
    try:
        scope, repo, sha, own = argv
        assert scope in ("gate", "full") and re.fullmatch("[0-9a-f]{40}", sha), "bad arguments"
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        with open(os.path.join(root, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
            want = units(f.read())
        r = find_green(api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100", "workflow_runs"),
                       lambda i: api(f"repos/{repo}/actions/runs/{i}/jobs?per_page=100", "jobs"), sha, own, scope, want)
    except Exception as e:  # any doubt means the tests run
        print(f"ci_skip: {type(e).__name__}: {e}", file=sys.stderr)
        r = None
    print(f"skip=true\nurl={r['html_url']}" if r else "skip=false")


def main(argv):
    if argv[1:2] == ["green"]:
        return main_green(argv[2:])
    try:
        repo, sha, own, *systems = argv[1:]
        assert systems, "no system named"
        r = find(api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100", "workflow_runs"),
                 lambda i: api(f"repos/{repo}/actions/runs/{i}/jobs?per_page=100", "jobs"), sha, own, systems)
    except Exception as e:  # any doubt means the tests run
        print(f"ci_skip: {type(e).__name__}: {e}", file=sys.stderr)
        r = None
    print(f"skip=true\nprior={r['conclusion']}\nurl={r['html_url']}" if r else "skip=false")


if __name__ == "__main__":
    main(sys.argv)
