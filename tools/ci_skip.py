# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Does this commit already have a finished ci run of at least the same systems?

  python tools/ci_skip.py <owner/repo> <sha> <own run id> <system>...

Prints `skip=true`, `prior=<conclusion>` and `url=<run>` for GITHUB_OUTPUT when the newest such run
exists, otherwise `skip=false`. Every error prints `skip=false`: the tests then run.
"""
import json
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


def main(argv):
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
