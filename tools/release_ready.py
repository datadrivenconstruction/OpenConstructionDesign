# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Release files built before the tag, published by the tag (release.yml).

  python tools/release_ready.py prepare <owner/repo> <tag> <sha>   before a prebuild: drop its own older draft
  python tools/release_ready.py manifest <tag> <sha> <dir>         write <dir>/BUILD.json and SHA256SUMS.txt
  python tools/release_ready.py publish <owner/repo> <tag> <sha>   on a tag push
  python tools/release_ready.py guard <owner/repo> <tag>           ends 1 when the files of the release are final
  python tools/release_ready.py complete <dir>                     ends 1 when a release lacks one of its files
  python tools/release_ready.py perf <owner/repo> <sha>            ends 1 without a green perf run of the commit

`publish` prints `action=published` after it published the draft. A tag without a draft ends 1: nothing is
built from a tag, because such files would go out unchecked. It publishes only a prebuilt draft of exactly this
commit, lock file, toolchain and workflow, with unbroken checksums, a clean scan, a green FULL ci
verdict, a green perf run and green checks beside ci.yml (BESIDE) of this commit, and only when the last
night of main was checked. Anything else ends 1 and publishes nothing. No command creates a tag.
"""
import datetime
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile

import ci_skip

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST, SCAN, SUMS = "BUILD.json", "AV-SCAN.txt", "SHA256SUMS.txt"
REQUIRED_FILES = ("-windows-x64.zip", "-setup.exe", "-linux-x64.tar.gz", "-linux-arm64-beta.tar.gz",
                  "-macos-arm64-beta.tar.gz", "-macos-arm64-beta.dmg", "-macos-x64-beta.tar.gz", "-macos-x64-beta.dmg")
# A draft may be published without these. A release that is already public waits for them: with its
# SHA256SUMS.txt it is final, and nothing could be added.
APPIMAGE_FILES = ("-linux-x64.AppImage", "-linux-x64.AppImage.sha256", "-linux-arm64-beta.AppImage",
                  "-linux-arm64-beta.AppImage.sha256", "-appimage-runtime-sources.tar.gz")
EXPECTED_FILES = REQUIRED_FILES + APPIMAGE_FILES
MARK = re.compile(r"<!-- prebuilt ([0-9a-f]{40}) -->")


class Refused(Exception):
    pass


def sh(args):
    return subprocess.run(args, capture_output=True, check=True, encoding="utf-8").stdout


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def inputs(sha, run=sh):
    """What the files were, or would now be, built from."""
    blob = lambda rev, path: run(["git", "rev-parse", f"{rev}:{path}"]).strip()
    running = os.environ.get("GITHUB_WORKFLOW_SHA") or sha
    return {"sha": sha, "cargo_lock": blob(sha, "Cargo.lock"), "toolchain": os.environ.get("RUST_TOOLCHAIN", ""),
            "workflow": blob(running, ".github/workflows/release.yml")}


def manifest(tag, built_from, folder):
    files = {n: sha256(os.path.join(folder, n)) for n in sorted(os.listdir(folder)) if n not in (MANIFEST, SCAN, SUMS)}
    return {"tag": tag, **built_from, "files": files}


def sums(files):
    """SHA256SUMS.txt of the manifest's files, as `sha256sum -c` reads it."""
    return "".join(f"{h}  {n}\n" for n, h in sorted(files.items()))


def missing(files, wanted=REQUIRED_FILES):
    """The packages of a release that `files` lacks: a job can end green or be switched off without its file."""
    return [end for end in wanted if not any(n.endswith(end) for n in files)]


def problems(folder, tag, expected):
    """Why the downloaded draft in `folder` must not be published; empty when it may."""
    try:
        with open(os.path.join(folder, MANIFEST), encoding="utf-8") as f:
            made = json.load(f)
        files = made["files"]
        with open(os.path.join(folder, SCAN), encoding="utf-8") as f:
            scan = f.read().splitlines()
    except (OSError, ValueError, KeyError, TypeError) as e:
        return [f"the draft is not complete: {type(e).__name__}: {e}"]
    out = [f"{k}: the draft was built from {made.get(k)!r}, now it is {v!r}"
           for k, v in {"tag": tag, **expected}.items() if made.get(k) != v]
    out += [f"no file ending in {end}" for end in missing(files)]
    here = set(os.listdir(folder)) - {MANIFEST, SCAN, SUMS}
    out += [f"{n}: missing" for n in sorted(set(files) - here)]
    out += [f"{n}: not in {MANIFEST}" for n in sorted(here - set(files))]
    out += [f"{n}: checksum differs" for n in sorted(here & set(files)) if sha256(os.path.join(folder, n)) != files[n]]
    if scan[:1] != ["OCD-AV-SCAN 1"] or f"tag: {tag}" not in scan or "result: clean" not in scan:
        out.append(f"{SCAN}: not a clean scan of {tag}")
    for n, h in files.items():
        if not any(x.startswith(f"file: {n} | clamav=OK | sha256={h}") for x in scan):
            out.append(f"{n}: not scanned clean")
    try:
        with open(os.path.join(folder, SUMS), encoding="utf-8") as f:
            if f.read() != sums(files):
                out.append(f"{SUMS}: differs from {MANIFEST}")
    except (OSError, ValueError) as e:
        out.append(f"{SUMS}: {type(e).__name__}: {e}")
    return out


def release(repo, tag):
    """The one release of the tag, a draft included, or None."""
    found = [r for r in api(f"repos/{repo}/releases?per_page=100", "") if r["tag_name"] == tag]
    if len(found) > 1:
        raise Refused(f"{len(found)} releases are named {tag}")
    return found[0] if found else None


def prebuilt(r):
    """The commit a prebuild draft was built from; Refused for any other release."""
    m = MARK.search(r.get("body") or "")
    if not r["draft"] or not m:
        raise Refused(f"release {r['tag_name']} is {'published' if not r['draft'] else 'a draft made by hand'}")
    return m[1]


def prepare(repo, tag, sha, run=sh):
    if not re.fullmatch(r"v\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?", tag) or not re.fullmatch("[0-9a-f]{40}", sha):
        raise Refused("a prebuild needs a version tag and a full commit sha")
    r = release(repo, tag)
    if r:
        print(f"dropping the older draft of {tag} at {prebuilt(r)}")
        run(["gh", "release", "delete", tag, "-R", repo, "--yes"])


def guard(repo, tag, run=sh):
    """Refuses to upload or delete once a release is out and complete: published, with its SHA256SUMS.txt,
    which is the last file a run adds. So the run that makes a release still fills it."""
    try:
        r = json.loads(run(["gh", "release", "view", tag, "-R", repo, "--json", "isDraft,assets"]))
    except subprocess.CalledProcessError as e:
        if "release not found" in (e.stderr or ""):
            return
        raise Refused(f"not known whether {tag} is published: {(e.stderr or str(e)).strip()[:200]}") from e
    if not r["isDraft"] and any(a["name"] == SUMS for a in r["assets"]):
        raise Refused(f"{tag} is published and complete: its files are not replaced or removed. "
                      "Release a new version instead of running a job of this one again.")


def api(path, key):
    """No answer is no verdict: a refused request must not read as a run that is missing or unchecked."""
    try:
        return ci_skip.api(path, key)
    except (subprocess.SubprocessError, OSError, ValueError) as e:
        raise Refused(f"not known, GitHub did not answer {path}: {(getattr(e, 'stderr', None) or str(e)).strip()[:200]}") from e


def jobs_of(repo, r):
    """The jobs of a finished attempt never change: with OCD_RUN_CACHE=<dir> they are asked for once."""
    folder, n = os.environ.get("OCD_RUN_CACHE"), r.get("run_attempt", 1)
    path = folder and os.path.join(folder, f"{r['id']}-{n}.json")
    if path and os.path.exists(path):
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    jobs = api(f"repos/{repo}/actions/runs/{r['id']}/jobs?per_page=30", "jobs")
    if path and jobs and r["status"] == "completed" and all(j["status"] == "completed" and j["run_attempt"] <= n for j in jobs):
        os.makedirs(folder, exist_ok=True)
        with open(f"{path}.{os.getpid()}.tmp", "w", encoding="utf-8") as f:
            json.dump(jobs, f)
        os.replace(f"{path}.{os.getpid()}.tmp", path)
    return jobs


def ci_units():
    with open(os.path.join(ROOT, ".github", "workflows", "ci.yml"), encoding="utf-8") as f:
        return ci_skip.units(f.read())


def full_verdict(repo, sha):
    runs = api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100", "workflow_runs")
    by_id = {r["id"]: r for r in runs}
    r = ci_skip.find_finished(runs, lambda i: jobs_of(repo, by_id[i]), sha, os.environ.get("GITHUB_RUN_ID", "0"), "full", ci_units())
    return r[1] if r else None


BUDGETS = "perf budgets (release)"


def perf_verdict(repo, sha):
    """Conclusion of the newest perf run of this commit, None without one: ci.yml with tier=perf, or the
    nightly perf.yml. A perf.yml started by hand can measure something else under the same job name."""
    found = []
    for flow, prefix, events in (("ci.yml", "perf budgets / ", ("workflow_dispatch",)), ("perf.yml", "", ("schedule",))):
        for r in api(f"repos/{repo}/actions/workflows/{flow}/runs?head_sha={sha}&per_page=100", "workflow_runs"):
            if r["head_sha"] != sha or r["event"] not in events or r["status"] != "completed":
                continue
            jobs = [j for j in jobs_of(repo, r)
                    if j["name"].startswith(prefix)]
            budgets = [j["conclusion"] for j in jobs if j["name"] == prefix + BUDGETS]
            if budgets and budgets != ["skipped"]:
                bad = [j["conclusion"] for j in jobs if j["conclusion"] not in ("success", "skipped")]
                found.append((r["created_at"], str(bad[0]) if bad else "success"))
    return max(found)[1] if found else None


def need_perf(repo, sha, verdict=perf_verdict):
    got = verdict(repo, sha)
    if got != "success":
        raise Refused(f"no green perf run of {sha} (found: {got}); start ci.yml with tier=perf from "
                      "a second branch at this commit: on the same branch it cancels a FULL run still going")


# workflows that a push to main starts beside ci.yml, by path: a fault they find must not wait for that push
BESIDE = ("ifc-validate.yml", "python-api.yml", "readme-paths.yml", "web-bundle.yml")


def beside_verdict(repo, sha, flow):
    """How the newest run of this workflow for this commit stands, None without one. One still going is not
    green, whatever an older one said; a pull request run tests a merge commit."""
    runs = [r for r in api(f"repos/{repo}/actions/workflows/{flow}/runs?head_sha={sha}&per_page=100", "workflow_runs")
            if r["head_sha"] == sha and r["event"] in ("push", "workflow_dispatch")]
    if not runs:
        return None
    r = max(runs, key=lambda r: r["run_number"])
    return r["conclusion"] if r["status"] == "completed" else r["status"]


def need_beside(repo, sha, verdict=beside_verdict):
    bad = [(flow, got) for flow in BESIDE if (got := verdict(repo, sha, flow)) != "success"]
    if bad:
        raise Refused("\n".join(f"no green {flow} run of {sha} (found: {got})" for flow, got in bad) +
                      "\nStart each by hand on a branch whose head is this commit: gh workflow run <file> --ref <branch>")


NIGHTLY = ("ci.yml", "perf.yml", "speed-bench.yml")
NIGHT_H = 36  # how far back a cancelled or unfinished nightly counts
LATE_H = 12  # GitHub starts a nightly hours after its cron


MEASURED = "every figure was measured"  # the step of speed-bench.yml


def measured(jobs):
    return any(s["name"] == MEASURED and s["conclusion"] == "success" for j in jobs for s in j.get("steps") or ())


def all_ran(jobs):
    """Every long job of a nightly ci run ended green or red. By name only: the ci.yml of its commit can have
    another number of them than the one here."""
    done = {j["name"] for j in jobs if j["conclusion"] in ("success", "failure")}
    long = {j["name"] for j in jobs if j["name"].startswith(("build ", "test ", "generator ", "timing and heavy "))}
    kinds = (("test ", "(windows-latest)"), ("test ", "(ubuntu-latest)"), ("generator ", ""), ("timing and heavy ", ""))
    return "gate ok" in done and long <= done and all(any(n.startswith(a) and n.endswith(b) for n in done) for a, b in kinds)


def build_failed(jobs):
    """A red build left its tests out: a red result, not an unchecked night. A cancelled job is no result."""
    ends = [(j["name"], j["conclusion"]) for j in jobs]
    return any(n.startswith("build ") and c == "failure" for n, c in ends) and all(c != "cancelled" for _, c in ends)


def did_the_night(repo, flow, source, r, want):
    """Whether this run finished the work of the nightly `flow`. A run by hand can be a gate or measure something
    else, and perf.yml has a weekly schedule without the budgets: the jobs tell."""
    if r["status"] != "completed" or r["conclusion"] not in ("success", "failure"):
        return False
    jobs = jobs_of(repo, r)
    if flow == "speed-bench.yml":
        return measured(jobs)
    if flow == "ci.yml":
        if r["event"] == "schedule":  # it leaves the long jobs out when the commit already has a full run
            return all_ran(jobs) or any(
                d["status"] == "completed" and d["conclusion"] in ("success", "failure") and all_ran(jobs_of(repo, d))
                for d in api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={r['head_sha']}&per_page=100", "workflow_runs"))
        return ci_skip.is_finished(jobs, "full", want)
    if source == "perf.yml" and r["event"] != "schedule":
        return False
    return any(j["name"] in (BUDGETS, "perf budgets / " + BUDGETS) and j["conclusion"] in ("success", "failure") for j in jobs)


def is_weekly(repo, r):
    """A scheduled perf.yml run that leaves the budgets out is not the nightly."""
    jobs = jobs_of(repo, r)
    return [j["conclusion"] for j in jobs if j["name"] == BUDGETS] == ["skipped"]


def due(flow, now):
    """The last time at or before `now` for which the daily cron of this workflow asks."""
    with open(os.path.join(ROOT, ".github", "workflows", flow), encoding="utf-8") as f:
        (minute, hour), = re.findall(r"^ +- cron: *['\"](\d+) (\d+) \* \* \*['\"]", f.read(), re.M)
    at = now.replace(hour=int(hour), minute=int(minute), second=0, microsecond=0)
    return at if at <= now else at - datetime.timedelta(days=1)


def unchecked_nights(repo, sha, now=None, want=None):
    """(what blocks, what is only named) among the nightlies of main of the last NIGHT_H hours.

    Blocks: one that was cancelled or ended without its jobs, or that is not there LATE_H after its cron, unless a
    later run did the work: of the same commit on any branch, or on main. One still running or not started yet is
    only named when the nightly before it was complete in that time. A red one was checked: it is not here, or
    only named when its build failed and the release commit `sha` has its own green FULL run. A speed bench without
    figures cannot be repeated on a commit whose bench is broken: a later one of `sha` with all figures replaces it."""
    now, bad, open_ = now or datetime.datetime.now(datetime.timezone.utc), [], []
    since = (now - datetime.timedelta(hours=NIGHT_H)).strftime("%Y-%m-%dT%H:%M:%SZ")
    if want is None:
        want = ci_units()

    def runs(flow, query):
        return [(source, r) for source in ((flow, "ci.yml") if flow == "perf.yml" else (flow,))
                for r in api(f"repos/{repo}/actions/workflows/{source}/runs?{query}&per_page=100", "workflow_runs")
                if r["event"] == "workflow_dispatch" or (r["event"] == "schedule" and source == flow)]
    for flow in NIGHTLY:
        found = runs(flow, f"branch=main&created=%3E%3D{since}")
        nights = sorted((r for _, r in found if r["event"] == "schedule" and not (flow == "perf.yml" and is_weekly(repo, r))),
                        key=lambda r: r["created_at"])
        before = False  # whether the nightly before this one was complete
        for r in nights:
            ok = did_the_night(repo, flow, flow, r, want) or any(
                d["head_sha"] == r["head_sha"] and d["created_at"] > r["created_at"] and did_the_night(repo, flow, source, d, want)
                for source, d in runs(flow, f"head_sha={r['head_sha']}"))
            if not ok and flow == "ci.yml" and r["conclusion"] == "failure" and build_failed(jobs_of(repo, r)) \
                    and full_verdict(repo, sha) == "success":
                open_.append(f"{flow}: nightly {r['id']} of {r['head_sha'][:9]} is red: its build failed, tests left out")
                ok = True
            if not ok and flow == "speed-bench.yml" and r["conclusion"] in ("success", "failure"):
                ok = any(d["created_at"] > r["created_at"] and did_the_night(repo, flow, source, d, want)
                         for source, d in runs(flow, f"head_sha={sha}"))
            if not ok:
                running = r["status"] != "completed"
                state = r["status"] if running else r["conclusion"] + ("" if r["conclusion"] == "cancelled" else ", without its " + ("figures" if flow == "speed-bench.yml" else "jobs"))
                (open_ if running and before else bad).append(f"{flow}: nightly {r['id']} of {r['head_sha'][:9]} is {state}")
            before = ok
        at = due(flow, now)
        cron = at.strftime("%Y-%m-%dT%H:%M:%SZ")
        if not any(r["created_at"] >= cron for r in nights) and not any(
                r["created_at"] >= cron and did_the_night(repo, flow, source, r, want) for source, r in found):
            late = now - at >= datetime.timedelta(hours=LATE_H)
            (open_ if before and not late else bad).append(
                f"{flow}: the nightly due {cron} " + (f"is missing, {LATE_H} h later" if late else "has not started yet"))
    return bad, open_


def publish(repo, tag, sha, run=sh, verdict=full_verdict, perf=perf_verdict, nights=unchecked_nights,
            beside=beside_verdict):
    r = release(repo, tag)
    if r is None:
        raise Refused(f"{tag} has no prebuilt draft, and a tag alone builds nothing. Start release.yml by hand with tag={tag} "
                      f"and sha={sha}; once its draft is complete, run this job again")
    built = prebuilt(r)
    with tempfile.TemporaryDirectory() as folder:
        run(["gh", "release", "download", tag, "-R", repo, "-D", folder])
        bad = problems(folder, tag, inputs(sha, run))
    if built != sha:
        bad.insert(0, f"the draft is of {built}, the tag of {sha}")
    if bad:
        # only another commit makes the draft stale; an unfinished one may still become publishable
        if built != sha:
            run(["gh", "release", "edit", tag, "-R", repo, "--title", f"STALE, do not publish: {tag}"])
        raise Refused("\n".join(bad))
    got = verdict(repo, sha)
    if got != "success":
        raise Refused(f"no green FULL ci run of {sha} (found: {got}); run this job again once there is one")
    need_perf(repo, sha, perf)
    need_beside(repo, sha, beside)
    unchecked, open_ = nights(repo, sha)
    for line in open_:
        print(f"::warning::does not stop the release: {line}", file=sys.stderr)
    if unchecked:
        raise Refused("NOT CHECKED: re-run a cancelled nightly itself (gh run rerun <id>); for a missing one start ci.yml with "
                      "tier=full, ci.yml with tier=perf or speed-bench.yml on main. Run this job again once that run has finished; a re-run that is still "
                      "running is enough when the nightly before it was complete:\n"
                      + "\n".join(unchecked))
    run(["gh", "release", "edit", tag, "-R", repo, "--title", f"OpenConstructionDesign {tag}", "--draft=false",
         "--verify-tag"])
    return "published"


def main(argv):
    cmd, *args = argv
    try:
        if cmd == "prepare":
            prepare(*args)
        elif cmd == "guard":
            guard(*args)
        elif cmd == "complete":
            gone = missing(os.listdir(*args), EXPECTED_FILES)
            if gone:
                raise Refused("\n".join(f"no file ending in {end}" for end in gone) +
                              f"\nSo no {SUMS} yet: run the failed jobs again.")
        elif cmd == "manifest":
            tag, sha, folder = args
            data = manifest(tag, inputs(sha), folder)
            with open(os.path.join(folder, MANIFEST), "w", encoding="utf-8") as f:
                json.dump(data, f, indent=1)
            with open(os.path.join(folder, SUMS), "w", encoding="utf-8", newline="\n") as f:
                f.write(sums(data["files"]))
            for end in missing(data["files"]):
                print(f"::warning::no file ending in {end}: the tag will not publish this draft")
        elif cmd == "publish":
            print("action=" + publish(*args))
        elif cmd == "perf":
            need_perf(*args)
            print("perf run: green")
        else:
            raise Refused(f"unknown command {cmd}")
    except Refused as e:
        print(f"release_ready: {'refused' if cmd in ('guard', 'complete') else 'nothing published'}:\n{e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
