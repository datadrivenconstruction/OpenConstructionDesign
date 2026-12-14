#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Nightly guard for the non-blocking generator jobs.

collect RUN  : read the failed `test ... FAILED` lines of the run's generator jobs, write
               failures.txt, compare with crates/gen/tests/KNOWN_RED.txt and the previous nightly
               (failures.prev.txt, optional), write the job summary, exit 1 on any failure not known.
--prune FILE : drop the known-red lines that are not in FILE (a failures.txt of a complete run).
"""
import json, os, re, subprocess, sys, time

KNOWN = "crates/gen/tests/KNOWN_RED.txt"
FAIL = re.compile(r"^\S*\s*test (\S+) \.\.\. FAILED\s*$", re.M)


def gh(*a, tries=6):
    # the log of a job that has just finished is not always readable yet
    for i in range(tries):
        r = subprocess.run(["gh", "api", *a], capture_output=True, text=True, encoding="utf-8", errors="replace")
        if r.returncode == 0:
            return r.stdout
        print(f"gh api {a[0]}: {r.stderr.strip()[:200]}", file=sys.stderr)
        time.sleep(15)
    raise SystemExit(f"::error::cannot read {a[0]}")


def read_set(p):
    if not os.path.exists(p):
        return set()
    return {l.strip() for l in open(p, encoding="utf-8") if l.strip() and not l.startswith("#")}


def collect(repo, run):
    jobs = [json.loads(l) for l in gh(f"repos/{repo}/actions/runs/{run}/jobs?per_page=100", "--paginate", "--jq", ".jobs[]|tojson").splitlines() if l.strip()]
    fails, complete = set(), True
    for j in jobs:
        if not j["name"].startswith("generator "):
            continue
        if j["conclusion"] == "success":
            continue
        if j["conclusion"] not in ("failure",):
            complete = False
            fails.add(f"JOB {j['name']} ({j['conclusion']})")
            continue
        names = set(FAIL.findall(gh(f"repos/{repo}/actions/jobs/{j['id']}/logs")))
        if not names:  # build error, crash or timeout: no test name to hold on to
            complete = False
            names = {f"JOB {j['name']} (failed without a test result)"}
        fails |= names
    return fails, complete


def main():
    if sys.argv[1] == "--prune":
        keep = read_set(sys.argv[2])
        lines = open(KNOWN, encoding="utf-8").read().splitlines()
        out = [l for l in lines if l.startswith("#") or not l.strip() or l.strip() in keep]
        open(KNOWN, "w", encoding="utf-8", newline="\n").write("\n".join(out) + "\n")
        return 0
    repo, run = os.environ["GITHUB_REPOSITORY"], sys.argv[1]
    fails, complete = collect(repo, run)
    known, prev = read_set(KNOWN), read_set("failures.prev.txt")
    has_prev = os.path.exists("failures.prev.txt")
    open("failures.txt", "w", encoding="utf-8", newline="\n").write("".join(f"{n}\n" for n in sorted(fails)))
    new = sorted(fails - known)
    stale = sorted(known - fails) if complete else []
    s = [f"## generator guard: {'RED, ' + str(len(new)) + ' new failure(s)' if new else 'ok'}",
         f"{len(fails)} failing, {len(fails & known)} known red, {len(new)} new."]
    def sec(title, items):
        if items:
            s.extend(["", f"**{title}**", *[f"- `{i}`" for i in items]])
    sec("NEW failures (not in crates/gen/tests/KNOWN_RED.txt)", new)
    if has_prev:
        sec("failing now, passed last nightly", sorted(fails - prev))
        sec("fixed since last nightly", sorted(prev - fails))
    else:
        s.append("\nno previous nightly artifact to compare with")
    sec("stale lines in KNOWN_RED.txt (they pass now: delete them)", stale)
    open(os.environ.get("GITHUB_STEP_SUMMARY", "summary.md"), "a", encoding="utf-8").write("\n".join(s) + "\n")
    print("\n".join(s))
    for n in new:
        print(f"::error title=new generator failure::{n}")
    return 1 if new else 0


sys.exit(main())
