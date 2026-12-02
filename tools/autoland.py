# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Lands ready fix/* branches on main and watches main health.

  python tools/autoland.py land [--dry-run] [--branches fix/a,fix/b]
  python tools/autoland.py health [--dry-run]
  python tools/autoland.py verdict <run>     exit 1 when the run has a blocking red

A branch is ready when it has an open pull request labelled `ready` (see CONTRIBUTING.md).
`land` merges the ready branches whose latest gate run passed their own new tests onto main in
train/auto-<n>, runs the gate there, compares failed tests by name with the main baseline and, when
nothing new is red, puts the train tree on main as one commit. A red train is split by dropping
branches, at most two extra gate runs. `health` opens an issue for a new red on main and reverts
the autoland commit that caused it when the issue is older than one hour.
Needs `gh` with a token that may push to main and dispatch workflows.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone

REPO = os.environ.get("GITHUB_REPOSITORY", "datadrivenconstruction/OpenConstructionDesign")
WORKFLOW = "ci.yml"
LABEL = "ready"
SUBJECT = "autoland: "
POLL = 300  # the API limit is shared, one look every 5 min
EXTRA_RUNS = 2
REVERT_AFTER = 3600
FLAKY = {
    ("ddc-app", "ai::conflict::tests::conflict_check_budget"),
    ("ddc-app", "elem::lifecycle::lifecycle_fast"),
    ("ddc-app", "elem::matrix::gaps_only_shrink"),
}
AUTHOR = {
    "GIT_AUTHOR_NAME": "DataDrivenConstruction",
    "GIT_AUTHOR_EMAIL": "DataDrivenConstruction@users.noreply.github.com",
    "GIT_COMMITTER_NAME": "DataDrivenConstruction",
    "GIT_COMMITTER_EMAIL": "DataDrivenConstruction@users.noreply.github.com",
}

# ---------------------------------------------------------------- pure logic (unit tested)

# jobs whose failure blocks nothing; "gate ok" only sums the others
ADVISORY = re.compile(r"non-blocking|advisory|^gate ok$|^preview")
JOB_RE = re.compile(r"test (ddc-\w[\w-]*|[\w-]+)(.*)\((\S+)\)")
TEST_RE = re.compile(r"^test ([\w:]+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)", re.M)


def parse_job(name, text):
    """Returns ({(crate, test): status}, problems) for one job log."""
    text = re.sub(r"^\S+Z ", "", text, flags=re.M)
    m = JOB_RE.match(name)
    if not m:
        return {}, []
    st = {}
    for test, s in TEST_RE.findall(text):
        k = (m.group(1), test)
        if st.get(k) != "FAILED":
            st[k] = s
    return st, []


def merge_jobs(jobs):
    """jobs: [(name, conclusion, log)]. Returns (statuses, problems) for a whole run."""
    st, problems = {}, []
    for name, concl, text in jobs:
        one, _ = parse_job(name, text)
        if not JOB_RE.match(name):
            if concl == "failure" and not ADVISORY.search(name):
                problems.append("red job: " + name)
            continue
        if concl == "failure" and "FAILED" not in one.values():
            problems.append("red job without red test: " + name)
        for k, s in one.items():
            if st.get(k) != "FAILED":
                st[k] = s
    return st, problems


def load_filters(path):
    """tests/generator.txt lines: <crate> <substring of the full test name>."""
    out = []
    try:
        for line in open(path, encoding="utf8"):
            line = line.strip()
            if line and not line.startswith("#") and " " in line:
                c, s = line.split(None, 1)
                out.append((c, s.strip()))
    except OSError:
        pass
    return out


def non_blocking(key, filters):
    return key in FLAKY or any(key[0] == c and s in key[1] for c, s in filters)


def new_red(base, run, filters=()):
    """Failed tests of `run` that did not fail in `base`, minus flaky and generator tests."""
    fa = {k for k, s in base.items() if s == "FAILED"}
    return sorted(k for k, s in run.items() if s == "FAILED" and k not in fa and not non_blocking(k, filters))


def blocking_reds(st, problems, filters=()):
    """Reds that stop a release: failed tests outside FLAKY and the non-blocking lists, red required jobs."""
    return problems + ["%s %s" % k for k, s in sorted(st.items()) if s == "FAILED" and not non_blocking(k, filters)]


def own_tests_pass(base, run, problems):
    """A branch run is usable when it built everywhere and its tests that main lacks all pass."""
    if problems:
        return False, "; ".join(problems[:3])
    added = [k for k in run if k not in base]
    bad = [k for k in added if run[k] == "FAILED"]
    if bad:
        return False, "own new tests red: " + ", ".join(t for _, t in bad[:5])
    if not run:
        return False, "no test results"
    return True, "%d new tests pass" % len(added)


def next_subset(branches, red, touched, attempt):
    """Branches for the next gate run after a red one.

    attempt 1 drops every branch that touched a crate with a new red test (if that leaves some);
    attempt 2 keeps the first half. touched: {branch: set(crate)}."""
    if len(branches) <= 1:
        return []
    if attempt == 1:
        red_crates = {c for c, _ in red}
        keep = [b for b in branches if not touched.get(b, set()) & red_crates]
        if keep and len(keep) < len(branches):
            return keep
    return branches[: max(1, len(branches) // 2)]


def commit_message(n, branches):
    lines = [SUBJECT + "train/auto-%d (%d branch%s)" % (n, len(branches), "" if len(branches) == 1 else "es"), ""]
    shown = branches if len(branches) <= 5 else branches[:4] + ["%d more" % (len(branches) - 4)]
    lines += ["- " + b for b in shown]
    return "\n".join(lines) + "\n"


def train_number(names):
    nums = [int(m.group(1)) for m in (re.match(r"train/auto-(\d+)$", n) for n in names) if m]
    return max(nums, default=0) + 1


def revert_due(issue_created, now, still_red):
    return still_red and (now - issue_created).total_seconds() >= REVERT_AFTER


# ---------------------------------------------------------------- GitHub and git

def sh(*args, check=True, env=None, cwd=None):
    e = dict(os.environ, **(env or {}))
    r = subprocess.run(args, capture_output=True, text=True, encoding="utf8", errors="replace", env=e, cwd=cwd)
    if check and r.returncode:
        raise RuntimeError("%s: %s" % (" ".join(args[:3]), r.stderr.strip()[-400:]))
    return r


def api(path, *extra, method=None):
    args = ["gh", "api", path, *extra]
    if method:
        args += ["-X", method]
    out = sh(*args).stdout
    return json.loads(out) if out.strip().startswith(("{", "[")) else out


def run_jobs(run, linux=False):
    jobs = []
    for page in (1, 2, 3):
        got = api("repos/%s/actions/runs/%s/jobs?per_page=50&page=%d" % (REPO, run, page)).get("jobs", [])
        jobs += got
        if len(got) < 50:
            break
    out = []
    for j in jobs:
        if j["conclusion"] in ("skipped", None):
            continue
        # the gate is Windows; full runs also test Linux, which main's gate baseline lacks
        if j["name"].startswith("test ") and "ubuntu" in j["name"] and not linux:
            continue
        text = sh("gh", "api", "repos/%s/actions/jobs/%s/logs" % (REPO, j["id"]), check=False).stdout if JOB_RE.match(j["name"]) else ""
        out.append((j["name"], j["conclusion"], text))
    return merge_jobs(out)


_cache = {}


def results(run):
    if run not in _cache:
        _cache[run] = run_jobs(run)
    return _cache[run]


def runs_for(branch=None, sha=None, status="completed"):
    q = "repos/%s/actions/workflows/%s/runs?per_page=20&status=%s" % (REPO, WORKFLOW, status)
    if branch:
        q += "&branch=" + branch
    if sha:
        q += "&head_sha=" + sha
    return api(q).get("workflow_runs", [])


def baseline():
    """The run main is compared with: AUTOLAND_BASE_RUN, else the latest green run on main."""
    if os.environ.get("AUTOLAND_BASE_RUN"):
        return os.environ["AUTOLAND_BASE_RUN"]
    for r in runs_for(branch="main"):
        if r["conclusion"] == "success":
            return str(r["id"])
    raise SystemExit("no green run on main; set AUTOLAND_BASE_RUN")


def ready_prs():
    q = "repos/%s/pulls?state=open&per_page=100" % REPO
    return [p for p in api(q) if any(l["name"] == LABEL for l in p["labels"])
            and p["head"]["ref"].startswith("fix/") and p["head"]["repo"] and p["head"]["repo"]["full_name"] == REPO]


def comment(pr, text, dry):
    print("  comment #%s: %s" % (pr, text))
    if not dry:
        sh("gh", "pr", "comment", str(pr), "-R", REPO, "-b", text, check=False)


def dispatch_and_wait(ref, sha, dry):
    if dry:
        print("  would run the gate on %s" % ref)
        return None
    sh("gh", "workflow", "run", WORKFLOW, "-R", REPO, "--ref", ref)
    deadline = time.time() + 4 * 3600
    while time.time() < deadline:
        time.sleep(POLL)
        rs = runs_for(sha=sha)
        if rs:
            return str(rs[0]["id"])
    raise RuntimeError("gate on %s did not finish" % ref)


def touched_crates(wt, branch):
    files = sh("git", "diff", "--name-only", "origin/main...origin/" + branch, cwd=wt).stdout.split()
    crates = set()
    for d in {"/".join(f.split("/")[:2]) for f in files if f.startswith("crates/")}:
        try:
            m = re.search(r'^name\s*=\s*"([^"]+)"', open(os.path.join(wt, d, "Cargo.toml"), encoding="utf8").read(), re.M)
            crates.add(m.group(1) if m else d.split("/")[1])
        except OSError:
            crates.add(d.split("/")[1])
    return crates


def build_train(wt, name, branches):
    """Merges branches onto origin/main; returns (sha, merged, {branch: reason})."""
    sh("git", "checkout", "-q", "-B", name, "origin/main", cwd=wt)
    merged, skipped = [], {}
    for b in branches:
        r = sh("git", "merge", "-q", "--no-edit", "--no-ff", "origin/" + b, check=False, cwd=wt, env=AUTHOR)
        if r.returncode:
            files = sh("git", "diff", "--name-only", "--diff-filter=U", cwd=wt, check=False).stdout.split()
            sh("git", "merge", "--abort", check=False, cwd=wt)
            skipped[b] = "conflicts with main or an earlier branch of the train in " + (", ".join(files[:5]) or "the tree")
        else:
            merged.append(b)
    return sh("git", "rev-parse", "HEAD", cwd=wt).stdout.strip(), merged, skipped


def land(args):
    dry = args.dry_run
    filters = load_filters("tests/generator.txt")
    base = baseline()
    bst, _ = results(base)
    print("baseline run %s: %d tests" % (base, len(bst)))
    prs = {p["head"]["ref"]: p for p in ready_prs()}
    names = args.branches.split(",") if args.branches else sorted(prs)
    cands = []
    for b in names:
        pr = prs.get(b, {}).get("number")
        head = sh("git", "rev-parse", "origin/" + b, check=False).stdout.strip()
        rs = runs_for(sha=head) if head else []
        if not rs:
            print("skip %s: no finished gate run on %s" % (b, head[:8]))
            continue
        ok, why = own_tests_pass(bst, *results(str(rs[0]["id"])))
        print("%s %s: run %s, %s" % ("take" if ok else "skip", b, rs[0]["id"], why))
        if ok:
            cands.append(b)
        elif pr:
            comment(pr, "autoland: not taken, gate run %s: %s" % (rs[0]["id"], why), dry)
    if not cands:
        print("nothing to land")
        return
    heads = sh("git", "ls-remote", "--heads", "origin", "train/auto-*").stdout
    n = train_number(l.split("refs/heads/")[-1] for l in heads.splitlines())
    wt = tempfile.mkdtemp(prefix="autoland")
    sh("git", "worktree", "add", "-q", "--detach", wt, "origin/main")
    try:
        touched = {b: touched_crates(wt, b) for b in cands}
        branches, attempt = cands, 0
        while branches:
            name = "train/auto-%d" % n
            sha, merged, skipped = build_train(wt, name, branches)
            for b, why in skipped.items():
                print("skip %s: %s" % (b, why))
                if b in prs:
                    comment(prs[b]["number"], "autoland: skipped, " + why, dry)
            if not merged:
                return
            print("%s = origin/main + %s" % (name, ", ".join(merged)))
            if not dry:
                sh("git", "push", "-q", "origin", "HEAD:refs/heads/" + name, cwd=wt)
            run = dispatch_and_wait(name, sha, dry)
            red = new_red(bst, results(run)[0], filters) if run else []
            print("  gate %s: NEW RED %s" % (run, red))
            if not red and (dry or not results(run)[1]):
                put_on_main(wt, n, merged, prs, dry)
                return
            attempt += 1
            if attempt > EXTRA_RUNS:
                print("still red after %d extra runs, nothing landed" % EXTRA_RUNS)
                return
            branches = next_subset(merged, red, touched, attempt)
            n += 1
    finally:
        sh("git", "worktree", "remove", "--force", wt, check=False)


def commit_tree(wt, tree, parent, msg):
    return subprocess.run(["git", "commit-tree", tree, "-p", parent], input=msg, capture_output=True, text=True,
                          env=dict(os.environ, **AUTHOR), cwd=wt, check=True).stdout.strip()


def put_on_main(wt, n, merged, prs, dry):
    tree = sh("git", "rev-parse", "HEAD^{tree}", cwd=wt).stdout.strip()
    main = sh("git", "rev-parse", "origin/main", cwd=wt).stdout.strip()
    msg = commit_message(n, merged)
    print("main %s <- one commit:\n%s" % (main[:8], msg))
    if dry:
        return
    sha = commit_tree(wt, tree, main, msg)
    sh("git", "push", "-q", "origin", sha + ":refs/heads/main", cwd=wt)
    # a push made with the job token starts no workflow, so main's gate is started here
    sh("gh", "workflow", "run", WORKFLOW, "-R", REPO, "--ref", "main", check=False)
    for b in merged:
        if b in prs:
            comment(prs[b]["number"], "autoland: landed on main in %s" % sha[:8], dry)
            sh("gh", "pr", "close", str(prs[b]["number"]), "-R", REPO, check=False)


def health(args):
    dry = args.dry_run
    filters = load_filters("tests/generator.txt")
    base = baseline()
    bst, _ = results(base)
    base_sha = api("repos/%s/actions/runs/%s" % (REPO, base))["head_sha"]
    log = sh("git", "log", "--format=%H %s", base_sha + "..origin/main").stdout.splitlines()
    landed = [l.split(" ", 1)[0] for l in reversed(log) if l.split(" ", 1)[1].startswith(SUBJECT + "train/")]
    culprit, red = None, []
    for c in landed:
        rs = runs_for(sha=c)
        if rs:
            red = new_red(bst, results(str(rs[0]["id"]))[0], filters)
            if red:
                culprit = c
                break
    if not culprit:
        print("main healthy against run %s" % base)
        return
    latest = runs_for(branch="main")
    still = new_red(bst, results(str(latest[0]["id"]))[0], filters) if latest else red
    title = "autoland: new red on main after %s" % culprit[:8]
    issues = [i for i in api("repos/%s/issues?state=open&per_page=100" % REPO) if i["title"] == title]
    print("%s: %s; still red on latest run: %s" % (title, red, bool(still)))
    if not issues:
        body = "New red tests by name against run %s:\n\n" % base + "\n".join("- %s %s" % k for k in red[:30])
        body += "\n\nThe commit is reverted automatically if main is still red in one hour."
        if not dry:
            sh("gh", "issue", "create", "-R", REPO, "-t", title, "-b", body)
        return
    created = datetime.fromisoformat(issues[0]["created_at"].replace("Z", "+00:00"))
    if not revert_due(created, datetime.now(timezone.utc), bool(still)):
        if not still and not dry:
            sh("gh", "issue", "close", str(issues[0]["number"]), "-R", REPO, "-c", "fixed on main", check=False)
        return
    print("revert %s" % culprit[:8])
    if dry:
        return
    wt = tempfile.mkdtemp(prefix="autoland")
    sh("git", "worktree", "add", "-q", "--detach", wt, "origin/main")
    try:
        r = sh("git", "revert", "--no-edit", culprit, cwd=wt, check=False, env=AUTHOR)
        if r.returncode:
            sh("gh", "issue", "comment", str(issues[0]["number"]), "-R", REPO, "-b",
               "autoland: revert of %s conflicts, fix forward by hand" % culprit[:8])
            return
        tree = sh("git", "rev-parse", "HEAD^{tree}", cwd=wt).stdout.strip()
        main = sh("git", "rev-parse", "origin/main", cwd=wt).stdout.strip()
        msg = "%srevert %s\n\n- new red on main, see #%s\n" % (SUBJECT, culprit[:8], issues[0]["number"])
        sha = commit_tree(wt, tree, main, msg)
        sh("git", "push", "-q", "origin", sha + ":refs/heads/main", cwd=wt)
        sh("gh", "workflow", "run", WORKFLOW, "-R", REPO, "--ref", "main", check=False)
        sh("gh", "issue", "comment", str(issues[0]["number"]), "-R", REPO, "-b", "autoland: reverted in %s" % sha[:8])
    finally:
        sh("git", "worktree", "remove", "--force", wt, check=False)


NON_BLOCKING_LISTS = ("tests/generator.txt", "tests/unfinished.txt", "tests/timing.txt")


def verdict(args):
    filters = [f for p in NON_BLOCKING_LISTS for f in load_filters(p)]
    red = blocking_reds(*run_jobs(args.run, linux=True), filters)
    print("run %s blocking reds: %d %s" % (args.run, len(red), red[:10]))
    if red:
        sys.exit(1)


def main(argv):
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["land", "health", "verdict"])
    ap.add_argument("run", nargs="?")
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--branches", default="")
    a = ap.parse_args(argv)
    if a.cmd == "verdict":
        return verdict(a)
    sh("git", "fetch", "-q", "--prune", "origin")
    (land if a.cmd == "land" else health)(a)


if __name__ == "__main__":
    main(sys.argv[1:])
