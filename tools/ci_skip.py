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

  python tools/ci_skip.py finished <gate|full> <owner/repo> <sha> <own run id>

The nightly run's form: `skip=true` and `prior=success|failure` when a run of exactly this commit
finished every job of the scope, green or red. `prior` is the verdict of the jobs that are skipped then:
the names and the supply chain run again and count with their new result. A cancelled, partial or skipped run is no verdict.

  python tools/ci_skip.py nonblocking <owner/repo> <run id>

The report of the jobs that block nothing, for the step summary.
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
            "supply chain (required)", "browser build check (wasm32)", "release budgets",
            "browser editor tests / web editor in a browser", "browser editor tests / web acceptance", "gate ok")
# runs only with tier=perf: its skip, by this exact name, is no gap; tools/release_ready.py asks for the perf run
PERF = "perf budgets"
# these run in every run, also when the long jobs are skipped
AGAIN = ("licence and trademark lint (required)", "supply chain (required)")
# report without blocking, or run only for a preview
ADVISORY = ("non-blocking report", "generator ", "timing and heavy ", "uq quality bench", "fmt (advisory)", "macOS build check",
            "preview plan", "preview release")
GATE, FULL = ("windows-latest",), ("windows-latest", "ubuntu-latest")


def units(ci_yml):
    """How many jobs the test, generator and heavy matrices of ci.yml have per system."""
    out = {}
    if "ci_archive.py matrix" in ci_yml:
        # the test jobs come from tools/ci_archive.py: per scope and system, the build job of ddc-cli counts
        import ci_archive
        by = {}
        for scope, full in (("gate", False), ("full", True)):
            builds, tests = ci_archive.matrix(full)
            by[scope] = {}
            for j in tests + [b for b in builds if b["title"].startswith("test ")]:
                by[scope][j["os"]] = by[scope].get(j["os"], 0) + 1
        out["test_by"] = by
        out["test"] = sum(by["gate"].values())
    for name in ("generator", "heavy") if "test_by" in out else ("test", "generator", "heavy"):
        block = re.search(rf"^  {name}:\n(.*?)(?=^  \S)", ci_yml, re.M | re.S).group(1)
        out[name] = len(re.findall(r"^ +- \{crate: ", block, re.M))
        assert out[name], name
    return out


def is_green(jobs, scope, want):
    """Every required job ran and is green; the number of test jobs is the one ci.yml asks for."""
    jobs = [j for j in jobs if (j["name"], j["conclusion"]) != (PERF, "skipped")]
    by = {}
    for j in jobs:
        by.setdefault(j["name"], []).append(j["conclusion"])
    if any(by.get(n) != ["success"] for n in REQUIRED):
        return False
    if any(j["conclusion"] != "success" for j in jobs if not j["name"].startswith(ADVISORY)):
        return False
    count = lambda start, end: sum(n.startswith(start) and n.endswith(end) for n in by)
    per = want["test_by"][scope] if "test_by" in want else {s: want["test"] for s in (FULL if scope == "full" else GATE)}
    for system, n in per.items():
        if count("test ", f"({system})") != n:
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


def is_finished(jobs, scope, want):
    """Every job of the scope ran to an end, green or red. A skipped job is no verdict."""
    done = ("success", "failure")
    by = {j["name"]: j["conclusion"] for j in jobs}
    if any(by.get(n) not in done for n in REQUIRED):
        return False
    count = lambda start, end: sum(n.startswith(start) and n.endswith(end) and c in done for n, c in by.items())
    per = want["test_by"][scope] if "test_by" in want else {s: want["test"] for s in (FULL if scope == "full" else GATE)}
    if any(count("test ", f"({system})") != n for system, n in per.items()):
        return False
    return scope != "full" or (count("generator ", "") == want["generator"]
                               and all(count("timing and heavy ", f"({s}, non-blocking)") == want["heavy"] for s in FULL))


def find_finished(runs, jobs_of, sha, own, scope, want):
    """(run, verdict) of the newest run of this commit that finished, else None. The verdict is that of
    `gate ok`: a red advisory job does not make a green gate red."""
    for r in sorted(runs, key=lambda r: r["run_number"], reverse=True):
        if (r["head_sha"] != sha or str(r["id"]) == own or r["status"] != "completed"
                or r["event"] not in ("push", "schedule", "workflow_dispatch")
                or r["conclusion"] not in ("success", "failure")):
            continue
        jobs = jobs_of(r["id"])
        if is_finished(jobs, scope, want):
            return r, "success" if is_green(jobs, scope, want) else "failure"
    return None


def without_again(jobs):
    """The jobs as if those of AGAIN were green, and with them a `gate ok` that is red."""
    if all(j["conclusion"] == "success" for j in jobs if j["name"] in AGAIN):
        return jobs
    return [{**j, "conclusion": "success"} if j["name"] in (*AGAIN, "gate ok") else j for j in jobs]


def find_skipped(runs, jobs_of, sha, own, scope, want):
    """As find_finished, with the verdict of the jobs that a run skips because of it."""
    seen = {}
    r = find_finished(runs, lambda i: seen.setdefault(i, jobs_of(i)), sha, own, scope, want)
    return r and (r[0], "success" if is_green(without_again(seen[r[0]["id"]]), scope, want) else "failure")


def nonblocking(jobs):
    """The lines of the report of the jobs that block nothing: every one that is not green, by name."""
    rest = [j for j in jobs if j["name"].startswith(ADVISORY) and not j["name"].startswith(("non-blocking report", "preview "))]
    bad = sorted(f"- {j['conclusion'] or 'not finished'}: {j['name']}" for j in rest
                 if j["conclusion"] not in ("success", "skipped"))
    head = f"### Non-blocking jobs: {len(bad)} of {len(rest)} not green" if bad else f"### Non-blocking jobs: all {len(rest)} green or skipped"
    return [head, *bad]


def main_verdict(argv, find_one):
    r = None
    try:
        scope, repo, sha, own = argv
        assert scope in ("gate", "full") and re.fullmatch("[0-9a-f]{40}", sha), "bad arguments"
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        with open(os.path.join(root, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
            want = units(f.read())
        r = find_one(api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100", "workflow_runs"),
                       lambda i: api(f"repos/{repo}/actions/runs/{i}/jobs?per_page=100", "jobs"), sha, own, scope, want)
    except Exception as e:  # any doubt means the tests run
        print(f"ci_skip: {type(e).__name__}: {e}", file=sys.stderr)
        r = None
    return r


def main_green(argv):
    r = main_verdict(argv, find_green)
    print(f"skip=true\nurl={r['html_url']}" if r else "skip=false")


def main_finished(argv):
    r = main_verdict(argv, find_skipped)
    print(f"skip=true\nprior={r[1]}\nurl={r[0]['html_url']}" if r else "skip=false")


def main(argv):
    if argv[1:2] == ["green"]:
        return main_green(argv[2:])
    if argv[1:2] == ["nonblocking"]:
        repo, own = argv[2:]
        lines = nonblocking(api(f"repos/{repo}/actions/runs/{own}/jobs?per_page=100", "jobs"))
        if len(lines) > 1:
            print("::warning::" + lines[0].lstrip("# "))
        return print("\n".join(lines))
    if argv[1:2] == ["finished"]:
        return main_finished(argv[2:])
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
