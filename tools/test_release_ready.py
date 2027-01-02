# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/release_ready.py: python tools/test_release_ready.py"""
import contextlib
import datetime
import io
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

import ci_skip
import release_ready as rr
import test_ci_skip as fx

SHA, OTHER, RELEASE, TAG = "a" * 40, "b" * 40, "d" * 40, "v9.9.9"
FILES = tuple("x" + end for end in rr.REQUIRED_FILES)


def draft(folder, sha=SHA, **built):
    for n in FILES:
        with open(os.path.join(folder, n), "w") as f:
            f.write(n)
    made = rr.manifest(TAG, {"sha": sha, "cargo_lock": "l", "toolchain": "t", "workflow": "w", **built}, folder)
    with open(os.path.join(folder, rr.MANIFEST), "w") as f:
        json.dump(made, f)
    write_scan(folder, made["files"])
    write_sums(folder, made["files"])


def write_sums(folder, files):
    with open(os.path.join(folder, rr.SUMS), "w", encoding="utf-8", newline="\n") as f:
        f.write(rr.sums(files))


def write_scan(folder, files, result="clean", clam="OK"):
    lines = ["OCD-AV-SCAN 1", f"tag: {TAG}", f"result: {result}"]
    lines += [f"file: {n} | clamav={clam} | sha256={h}" for n, h in files.items()]
    with open(os.path.join(folder, rr.SCAN), "w") as f:
        f.write("\n".join(lines) + "\n")


class World:
    """One release (or none) on the host; records every command that would change it."""

    def __init__(self, release="draft", folder=None, body_sha=SHA, lock="l"):
        self.folder, self.lock, self.changes = folder, lock, []
        self.releases = [] if release is None else [
            {"tag_name": TAG, "draft": release != "published", "body": "" if release == "hand" else f"<!-- prebuilt {body_sha} -->"}]

    def run(self, cmd):
        if cmd[:2] == ["git", "rev-parse"]:
            return {"Cargo.lock": self.lock}.get(cmd[2].split(":")[1], "w") + "\n"
        if cmd[2] == "download":
            shutil.copytree(self.folder, cmd[-1], dirs_exist_ok=True)
        else:
            self.changes.append(cmd[2:])
        return ""


class Publish(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.folder = self.tmp.name
        draft(self.folder)
        env = mock.patch.dict(os.environ, {"RUST_TOOLCHAIN": "t", "GITHUB_WORKFLOW_SHA": ""})
        env.start()
        self.addCleanup(env.stop)

    def publish(self, world=None, sha=SHA, verdict="success", perf="success", nights=((), ()), beside=None):
        self.world = world or World(folder=self.folder)
        with mock.patch.object(ci_skip, "api", return_value=self.world.releases):
            return rr.publish("o/r", TAG, sha, run=self.world.run, verdict=lambda *_: verdict, perf=lambda *_: perf,
                              nights=lambda *_: nights, beside=lambda _r, _s, flow: (beside or {}).get(flow, "success"))

    def refused(self, why, **kw):
        with self.assertRaisesRegex(rr.Refused, why):
            self.publish(**kw)
        self.assertFalse([c for c in self.world.changes if "--draft=false" in c or c[0] == "create"])

    def test_the_prebuilt_draft_of_this_commit_is_published_and_no_tag_is_made(self):
        self.assertEqual(self.publish(), "published")
        self.assertEqual(self.world.changes, [["edit", TAG, "-R", "o/r", "--title", f"OpenConstructionDesign {TAG}",
                                               "--draft=false", "--verify-tag"]])

    def test_a_tag_without_a_draft_is_refused_with_what_to_do(self):
        self.refused(f"{TAG} has no prebuilt draft(?s:.*)tag={TAG} and sha={SHA}", world=World(release=None))
        self.assertEqual(self.world.changes, [])

    def test_a_tag_push_builds_nothing(self):
        text = workflow("release.yml")
        create = re.search(r"^  create:\n(.*?)^    steps:", text, re.M | re.S)[1]
        self.assertIn("!cancelled() && github.event_name != 'push' && (inputs.new_release || inputs.sha)", create)
        jobs = dict(re.findall(r"^  ([\w-]+):\n(.*?)(?=^  [\w-]+:\n|\Z)", text.split("\njobs:\n")[1], re.M | re.S))
        # every other job hangs on `create` or on a start that is not a push
        for name, job in jobs.items():
            if name not in ("ready", "create"):
                cond = re.search(r"^    if: (.*)$", job, re.M)[1]
                self.assertRegex(cond, r"needs\.[\w-]+\.result == 'success'", name)
                for other in re.findall(r"\|\| \((.*?)\)", cond):
                    self.assertRegex(other, r"^github\.event_name (!= 'push'|== 'workflow_dispatch')", name)

    def test_another_commit_marks_the_draft_stale(self):
        self.refused("the draft is of " + SHA, sha=OTHER)
        self.assertIn("STALE", self.world.changes[0][-1])

    def test_another_lock_file_or_toolchain_or_workflow(self):
        self.refused("cargo_lock", world=World(folder=self.folder, lock="other"))
        for key in ("toolchain", "workflow"):
            draft(self.folder, **{key: "old"})
            self.refused(key)

    def test_a_broken_checksum(self):
        with open(os.path.join(self.folder, FILES[0]), "a") as f:
            f.write("x")
        self.refused("checksum differs")
        # the same commit: not stale, a repaired or finished draft may still be published
        self.assertEqual(self.world.changes, [])

    def test_a_missing_or_an_extra_file(self):
        os.remove(os.path.join(self.folder, FILES[1]))
        self.refused("x-setup.exe: missing")
        draft(self.folder)
        open(os.path.join(self.folder, "extra.exe"), "w").close()
        self.refused("extra.exe: not in")

    def test_a_draft_without_a_required_file_scan_or_manifest(self):
        os.remove(os.path.join(self.folder, FILES[2]))
        made = rr.manifest(TAG, {"sha": SHA, "cargo_lock": "l", "toolchain": "t", "workflow": "w"}, self.folder)
        with open(os.path.join(self.folder, rr.MANIFEST), "w") as f:
            json.dump(made, f)
        write_scan(self.folder, made["files"])
        self.refused("no file ending in -linux-x64")
        self.assertEqual(self.world.changes, [])
        os.remove(os.path.join(self.folder, rr.SCAN))
        self.refused("not complete")

    def test_a_draft_without_its_checksum_file_or_with_another(self):
        os.remove(os.path.join(self.folder, rr.SUMS))
        self.refused("SHA256SUMS.txt: FileNotFoundError")
        with open(os.path.join(self.folder, rr.MANIFEST)) as f:
            files = json.load(f)["files"]
        write_sums(self.folder, {**files, FILES[0]: "0" * 64})
        self.refused("SHA256SUMS.txt: differs from BUILD.json")
        self.assertEqual(self.world.changes, [])

    def test_the_manifest_command_writes_the_checksum_file_of_the_same_sums(self):
        with mock.patch.object(rr, "inputs", return_value={"sha": SHA}):
            for _ in range(2):  # a second run does not list what the first wrote
                self.assertEqual(rr.main(["manifest", TAG, SHA, self.folder]), 0)
        with open(os.path.join(self.folder, rr.MANIFEST)) as f:
            files = json.load(f)["files"]
        self.assertEqual(sorted(files), sorted(FILES))
        with open(os.path.join(self.folder, rr.SUMS), "rb") as f:
            self.assertEqual(f.read().decode(), "".join(f"{files[n]}  {n}\n" for n in sorted(FILES)))

    def test_a_public_release_waits_for_every_file_before_its_sums(self):
        with tempfile.TemporaryDirectory() as folder:
            for end in rr.EXPECTED_FILES:
                open(os.path.join(folder, "x" + end), "w").close()
            self.assertEqual(rr.main(["complete", folder]), 0)
            os.remove(os.path.join(folder, "x-linux-x64.AppImage"))
            said = io.StringIO()
            with contextlib.redirect_stderr(said):
                self.assertEqual(rr.main(["complete", folder]), 1)
            self.assertIn("no file ending in -linux-x64.AppImage\n", said.getvalue())
        # a draft is still published without an AppImage
        self.assertEqual(rr.missing(["x" + end for end in rr.REQUIRED_FILES]), [])

    def test_every_file_the_workflow_names_is_expected(self):
        flow = workflow("release.yml")
        names = [n for n in re.findall(r'\b(?:asset|dmg|img|src)="([^"]+)"', flow) if not n.startswith("$")]
        self.assertGreaterEqual(len(names), 7)
        every = {n.replace("${{ matrix.arch }}", a).replace("${{ matrix.suffix }}", s)
                 for n in names for a in ("arm64", "x64") for s in ("linux-x64", "linux-arm64-beta")}
        for n in every:
            self.assertTrue(n.endswith(rr.EXPECTED_FILES), n)
        for end in rr.EXPECTED_FILES:
            self.assertTrue(any(n.endswith(end.removesuffix(".sha256")) for n in every) or end == "-setup.exe", end)
        last = flow.split("\n  manifest:\n")[1]
        self.assertLess(last.index('[ -n "$PREBUILT" ] || python3 tools/release_ready.py complete'),
                        last.index("release_ready.py manifest"))

    def test_every_missing_package_is_named(self):
        ends = ("-linux-arm64-beta.tar.gz", "-macos-arm64-beta.dmg", "-macos-x64-beta.tar.gz")
        for end in ends:
            os.remove(os.path.join(self.folder, "x" + end))
        made = rr.manifest(TAG, {"sha": SHA, "cargo_lock": "l", "toolchain": "t", "workflow": "w"}, self.folder)
        with open(os.path.join(self.folder, rr.MANIFEST), "w") as f:
            json.dump(made, f)
        write_scan(self.folder, made["files"])
        self.refused("\n".join(f"no file ending in {end}" for end in ends))

    def test_the_packages_are_those_the_workflow_makes(self):
        flow = workflow("release.yml").replace("${{ matrix.arch }}", "arm64")
        for end in rr.REQUIRED_FILES:
            self.assertIn(end.replace("-x64-beta", "-arm64-beta"), flow)

    def test_a_scan_that_is_not_clean(self):
        with open(os.path.join(self.folder, rr.MANIFEST)) as f:
            files = json.load(f)["files"]
        for kw, why in (({"result": "INFECTED"}, "not a clean scan"), ({"clam": "FOUND"}, "not scanned clean")):
            write_scan(self.folder, files, **kw)
            self.refused(why)

    def test_only_a_green_full_run_publishes(self):
        for verdict in ("failure", None):
            self.refused("no green FULL ci run", verdict=verdict)

    def test_without_a_green_perf_run_nothing_is_published(self):
        for perf in ("failure", "cancelled", None):
            self.refused("no green perf run", perf=perf)

    def test_every_check_beside_ci_must_be_green(self):
        for flow in rr.BESIDE:
            for got in ("failure", "cancelled", "skipped", "in_progress", None):
                self.refused(f"no green {flow} run of {SHA} .found: {got}", beside={flow: got})
        self.refused("(?s)ifc-validate.yml.*web-bundle.yml", beside={"ifc-validate.yml": "failure", "web-bundle.yml": None})

    def test_the_newest_run_of_this_commit_is_the_verdict_of_a_check(self):
        def got(*rows):
            def api(path, key):
                self.assertEqual((path.split("?")[0], key), ("repos/o/r/actions/workflows/ifc-validate.yml/runs", "workflow_runs"))
                self.assertIn(f"head_sha={SHA}", path)
                return [{"run_number": n, "head_sha": SHA, "event": "push", "status": "completed" if end else "in_progress",
                         "conclusion": end, **(kw[0] if kw else {})} for n, end, *kw in rows]
            with mock.patch.object(ci_skip, "api", api):
                return rr.beside_verdict("o/r", SHA, "ifc-validate.yml")
        self.assertIsNone(got())
        self.assertEqual(got((1, "success")), "success")
        self.assertEqual(got((1, "success", {"event": "workflow_dispatch"})), "success")
        self.assertEqual(got((2, "failure"), (1, "success")), "failure")
        self.assertEqual(got((1, "failure"), (2, "success")), "success")
        self.assertEqual(got((9, "success"), (10, "cancelled")), "cancelled")
        self.assertEqual(got((1, "success"), (2, None)), "in_progress")
        for kw in ({"head_sha": OTHER}, {"event": "pull_request"}):
            self.assertIsNone(got((1, "success", kw)), kw)

    def test_no_answer_about_a_check_is_no_permission(self):
        with mock.patch.object(ci_skip, "api", side_effect=OSError("no net")), self.assertRaisesRegex(rr.Refused, "not known"):
            rr.need_beside("o/r", SHA)

    def test_every_check_beside_ci_starts_by_hand_and_on_a_push_to_main(self):
        for flow in rr.BESIDE:
            on = re.search(r"^on:\n(.*?)^\S", workflow(flow), re.M | re.S)[1]
            # without inputs: a run for another commit than its head would count for the wrong one
            self.assertRegex(on, r"(?m)^  workflow_dispatch:\n(?!    )", flow)
            self.assertRegex(on, r"  push:\n    branches: \[main[,\]]", flow)

    def test_a_night_that_was_not_checked_stops_the_publishing_and_is_named(self):
        self.refused("(?s)NOT CHECKED.*perf.yml: no nightly", nights=(["perf.yml: no nightly since x"], []))
        said = io.StringIO()
        with contextlib.redirect_stderr(said):
            self.assertEqual(self.publish(nights=([], ["ci.yml: runs"])), "published")
        self.assertIn("::warning::does not stop the release: ci.yml: runs", said.getvalue())

    def nights(self, *args):
        """The lines that block, when nothing is only named."""
        blocks, named = self.both(*args)
        self.assertEqual(named, [])
        return blocks

    def both(self, flow, rows, jobs, hour=12):
        """Unchecked nights of one workflow: (blocks, only named); rows are (source workflow, run), jobs are by run id."""
        def api(path, key):
            part, _, query = path.partition("?")
            if key == "jobs":
                return jobs.get(int(part.split("/")[5]), [])
            self.assertTrue("created=%3E%3D2027-01-" in query or "head_sha=" in query, query)
            sha = re.search("head_sha=([0-9a-f]+)", query)
            since = re.search("created=%3E%3D([^&]+)", query)
            return [r for source, r in rows if source == part.split("/")[5]
                    and (r["head_sha"] == sha[1] if sha else r["head_branch"] == "main" and r["created_at"] >= since[1])]
        with mock.patch.object(ci_skip, "api", api), mock.patch.object(rr, "NIGHTLY", (flow,)):
            return rr.unchecked_nights("o/r", RELEASE, datetime.datetime(2027, 1, 10, hour, 30, tzinfo=datetime.timezone.utc), fx.WANT)

    @staticmethod
    def row(i, hour, end, sha=SHA, event="schedule", branch="main"):
        return {"id": i, "created_at": f"2027-01-10T{hour:02}:50:00Z", "head_sha": sha, "event": event, "head_branch": branch,
                "status": "completed" if end else "in_progress", "conclusion": end}

    def test_a_ci_night_counts_until_a_full_run_of_its_commit_has_finished(self):
        row, hand = self.row, {"event": "workflow_dispatch"}
        def got(*rows, jobs=()):
            return self.nights("ci.yml", [("ci.yml", r) for r in rows], {2: list(jobs), 3: fx.full(), 4: fx.gate()})
        self.assertEqual(got(row(3, 1, "success")), [])
        self.assertEqual(got(row(3, 1, "failure")), [])  # red, but checked
        self.assertIn("is failure, without its jobs", got(row(1, 1, "failure"))[0])
        self.assertIn("is success, without its jobs", got(row(4, 1, "success"))[0])
        self.assertEqual(got(row(4, 1, "success"), row(3, 0, "success", branch="any", **hand)), [])  # already checked
        self.assertIn("due 2027-01-10T01:17:00Z has not started yet", got()[0])
        self.assertIn("has not started yet", got(row(1, 1, "success", event="push"))[0])
        self.assertIn("nightly 1 of", got(row(1, 1, "cancelled"))[0])
        self.assertIn("is in_progress", got(row(1, 1, None))[0])
        lost = row(1, 2, "cancelled")
        self.assertEqual(got(lost, row(3, 3, "success")), [])  # a later night of the same commit
        self.assertEqual(got(lost, row(2, 3, "failure", **hand), jobs=fx.full()), [])
        self.assertEqual(got(lost, row(2, 3, "success", branch="any", **hand), jobs=fx.full()), [])
        self.assertEqual(got(row(2, 3, "success", **hand), jobs=fx.full()), [])
        tier_perf = [fx.job("plan"), fx.job("gate ok"), fx.job("perf budgets / " + rr.BUDGETS)]
        for jobs in (fx.gate(), tier_perf):
            self.assertIn("nightly 1 of", got(lost, row(2, 3, "success", **hand), jobs=jobs)[0])
            self.assertIn("has not started yet", got(row(2, 3, "success", **hand), jobs=jobs)[0])
        self.assertTrue(got(lost, row(2, 3, "success", OTHER, **hand), jobs=fx.full()))
        self.assertTrue(got(lost, row(2, 1, "success", **hand), jobs=fx.full()))

    def test_a_perf_night_counts_until_its_budgets_were_measured(self):
        row, hand, lost = self.row, {"event": "workflow_dispatch"}, ("perf.yml", self.row(1, 2, "cancelled"))
        full, weekly = [fx.job(rr.BUDGETS)], [fx.job(rr.BUDGETS, "skipped"), fx.job("scale budget (ubuntu-latest)")]
        by_ci = [fx.job("perf budgets / " + rr.BUDGETS, "failure")]
        def got(*rows, jobs=()):
            return self.nights("perf.yml", rows, {1: [fx.job(rr.BUDGETS, "cancelled")], 2: list(jobs)})
        self.assertIn("nightly 1 of", got(lost)[0])
        self.assertEqual(got(lost, ("perf.yml", row(2, 3, "success")), jobs=full), [])
        self.assertEqual(got(lost, ("ci.yml", row(2, 3, "failure", branch="any", **hand)), jobs=by_ci), [])
        self.assertEqual(got(("perf.yml", row(2, 3, "failure")), jobs=full), [])
        for source, kw, jobs in (("perf.yml", {}, weekly), ("perf.yml", hand, weekly), ("perf.yml", hand, full), ("ci.yml", hand, fx.full())):
            self.assertIn("nightly 1 of", got(lost, (source, row(2, 3, "success", **kw)), jobs=jobs)[0])
            self.assertIn("has not started yet", got((source, row(2, 3, "success", **kw)), jobs=jobs)[0])

    def test_a_night_not_ended_yet_blocks_only_when_the_one_before_was_not_complete(self):
        def at(r, day_hour):
            return "ci.yml", {**r, "created_at": f"2027-01-{day_hour}:41:00Z"}
        done, lost = at(self.row(1, 7, "failure"), "09T07"), at(self.row(5, 7, "cancelled", OTHER), "09T07")
        empty, runs = at(self.row(6, 7, "failure", OTHER), "09T07"), ("ci.yml", self.row(7, 7, None, "c" * 40))
        def both(*rows, hour=11):
            return self.both("ci.yml", rows, {1: fx.full(), 2: fx.full()}, hour)
        blocks, named = both(done, runs)
        self.assertEqual((blocks, len(named)), ([], 1))
        self.assertIn("nightly 7 of ccccccccc is in_progress", named[0])
        for hour in (1, 11):
            blocks, named = both(done, hour=hour)
            self.assertEqual((blocks, len(named)), ([], 1))
            self.assertIn("due 2027-01-10T01:17:00Z has not started yet", named[0])
        for before in (lost, empty):
            for blocks, named in (both(before), both(before, runs)):
                self.assertEqual((len(blocks), named), (2, []))
        old = at(self.row(1, 7, "success"), "08T22")  # 37 h before
        self.assertEqual([len(x) for x in both(runs)], [1, 0])
        self.assertEqual([len(x) for x in both(old, runs)], [1, 0])
        self.assertIn("is missing, 12 h later", both(done, hour=13)[0][0])
        self.assertEqual(both(done, hour=0), ([], []))  # before the cron: yesterday's counts
        self.assertEqual(both(done, at(self.row(2, 7, "success"), "10T07")), ([], []))
        # the commit of a cancelled night was checked by hand after it: complete
        by_hand = at(self.row(2, 9, "success", OTHER, "workflow_dispatch", "any"), "09T12")
        self.assertEqual([len(x) for x in both(lost, by_hand)], [0, 1])

    def test_a_night_with_a_failed_build_is_red_and_does_not_block_a_green_release_commit(self):
        skipped = [fx.job("gate ok", "failure"), fx.job("build ddc-app (windows-latest)", "failure"),
                   fx.job("test ${{ matrix.crate }} (${{ matrix.os }})", "skipped")]
        night, coming = ("ci.yml", self.row(1, 2, "failure")), ("ci.yml", self.row(5, 3, None, OTHER))
        own = ("ci.yml", {**fx.run(3), **self.row(3, 1, "success", RELEASE, "workflow_dispatch", "any")})
        def both(*rows, night_jobs=skipped, own_jobs=fx.full()):
            with mock.patch.object(ci_skip, "units", return_value=fx.WANT):
                return self.both("ci.yml", rows, {1: night_jobs, 3: own_jobs})
        blocks, named = both(night, own)
        self.assertEqual((blocks, len(named)), ([], 1))
        self.assertIn("nightly 1 of aaaaaaaaa is red: its build failed", named[0])
        self.assertEqual([len(x) for x in both(night, coming, own)], [0, 2])
        red = [{**j, "conclusion": "failure"} if j["name"] == "gate ok" else j for j in fx.full()]
        for got in (both(night), both(night, own, own_jobs=red), both(night, own, own_jobs=fx.gate()),
                    both(night, own, night_jobs=skipped + [fx.job("build libs (ubuntu-latest)", "cancelled")])):
            self.assertEqual([len(x) for x in got], [1, 0])
            self.assertIn("without its jobs", got[0][0])

    def test_every_nightly_has_one_daily_cron(self):
        now = datetime.datetime(2027, 1, 10, 12, tzinfo=datetime.timezone.utc)
        for flow in rr.NIGHTLY:
            self.assertLessEqual(datetime.timedelta(0), now - rr.due(flow, now))
            self.assertLess(now - rr.due(flow, now), datetime.timedelta(days=1))

    def test_a_speed_bench_night_counts_only_with_all_its_figures(self):
        def got(*rows, jobs):
            return self.nights("speed-bench.yml", [("speed-bench.yml", r) for r in rows], jobs)

        def step(end, name=rr.MEASURED):
            return [{"name": "bench", "conclusion": end, "steps": [{"name": "x", "conclusion": "success"}, {"name": name, "conclusion": end}]}]
        good, none, old = step("success"), step("failure"), step("success", "measure and compare")
        lost, done = self.row(1, 2, "cancelled"), self.row(2, 3, "success", event="workflow_dispatch")
        self.assertTrue(got(lost, jobs={}))
        self.assertEqual(got(lost, done, jobs={2: good}), [])
        self.assertTrue(got(lost, done, jobs={2: none}))
        for jobs in ({}, {3: none}, {3: old}):  # green or red: without figures it is not checked
            for end in ("success", "failure"):
                self.assertIn("without its figures", got(self.row(3, 2, end), jobs=jobs)[0])
        self.assertEqual(got(self.row(3, 2, "failure"), jobs={3: good}), [], "slower and measured: checked")
        night, own = self.row(3, 2, "failure"), self.row(4, 5, "success", sha=RELEASE, event="workflow_dispatch")
        self.assertEqual(got(night, own, jobs={3: none, 4: good}), [])
        self.assertTrue(got(night, own, jobs={3: none, 4: none}))
        self.assertTrue(got(night, self.row(4, 5, "success", sha="c" * 40, event="workflow_dispatch"), jobs={3: none, 4: good}))
        self.assertTrue(got(night, self.row(4, 1, "success", sha=RELEASE, event="workflow_dispatch"), jobs={3: none, 4: good}), "an earlier one")

    def test_the_speed_bench_has_the_step_that_publish_asks_for_and_it_blocks(self):
        text = workflow("speed-bench.yml")
        step, = [s for s in text.split("\n      - ") if s.startswith(f"name: {rr.MEASURED}\n")]
        self.assertNotIn("continue-on-error", step + text[:text.index("    steps:")])
        self.assertIn("\n        if: ${{ !cancelled() }}\n", step)
        self.assertIn("\n        run: python tools/speed_bench.py --measured speed.json\n", step + "\n")

    def test_a_refused_request_is_not_known_and_neither_a_missing_nor_a_checked_night(self):
        no = subprocess.CalledProcessError(1, "gh", stderr="gh: API rate limit exceeded (HTTP 403)")
        now, night = datetime.datetime(2027, 1, 10, 12, tzinfo=datetime.timezone.utc), self.row(1, 1, "cancelled")
        for answers in ([no], [[night], no]):
            with mock.patch.object(ci_skip, "api", side_effect=answers), self.assertRaisesRegex(rr.Refused, "not known.*HTTP 403"):
                rr.unchecked_nights("o/r", RELEASE, now, fx.WANT)
        for ask in (rr.full_verdict, rr.perf_verdict, rr.release):
            with mock.patch.object(ci_skip, "api", side_effect=no), self.assertRaisesRegex(rr.Refused, "not known"):
                ask("o/r", SHA)

    def test_only_the_jobs_of_a_finished_attempt_are_kept(self):
        job = {"name": "a", "status": "completed", "conclusion": "success", "run_attempt": 1}
        run = {"id": 7, "run_attempt": 1, "status": "completed"}
        with mock.patch.dict(os.environ, {"OCD_RUN_CACHE": os.path.join(self.folder, "cache")}):
            for r, jobs, asked in ((run, [{**job, "status": "in_progress"}], 2), (run, [{**job, "run_attempt": 2}], 2), (run, [], 2),
                                   ({**run, "status": "in_progress"}, [job], 2), (run, [job], 1), ({**run, "run_attempt": 2}, [job], 1)):
                with mock.patch.object(ci_skip, "api", return_value=jobs) as api:
                    self.assertEqual([rr.jobs_of("o/r", r), rr.jobs_of("o/r", r)], [jobs, jobs])
                self.assertEqual(api.call_count, asked)

    def test_every_workflow_with_a_schedule_is_a_night_that_publish_asks_for(self):
        flows = os.path.join(rr.__file__, "..", "..", ".github", "workflows")
        crons = set()
        for name in os.listdir(os.path.abspath(flows)):
            with open(os.path.join(os.path.abspath(flows), name), encoding="utf-8") as f:
                if re.search(r"^ +- cron:", f.read(), re.M):
                    crons.add(name)
        self.assertEqual(crons, set(rr.NIGHTLY))

    def test_the_perf_run_is_found_by_the_names_of_its_jobs(self):
        def got(ci=(), nightly=()):
            """Runs as (created, budgets, scale, changes of the run)."""
            jobs = {}
            def runs(flow, prefix, event, rows):
                out = []
                for n, (at, budgets, scale, *kw) in enumerate(rows):
                    jobs[f"{flow}{n}"] = [fx.job("perf budgets", "skipped")] if budgets is None else [
                        fx.job(prefix + "perf budgets (release)", budgets), fx.job(prefix + "scale budget (ubuntu-latest)", scale),
                        fx.job(prefix + "view file (release)", "skipped")]
                    out.append(fx.run(f"{flow}{n}", **{"head_sha": SHA, "event": event, "created_at": at, **(kw[0] if kw else {})}))
                return out
            flows = {"ci.yml": runs("ci", "perf budgets / ", "workflow_dispatch", ci), "perf.yml": runs("perf", "", "schedule", nightly)}
            api = lambda path, key: flows[path.split("/")[5]] if key == "workflow_runs" else jobs[path.split("/")[5]]
            with mock.patch.object(ci_skip, "api", side_effect=api):
                return rr.perf_verdict("o/r", SHA)

        ok = ("1", "success", "success")
        self.assertEqual(got([ok]), "success")
        self.assertEqual(got([], [ok]), "success")
        self.assertIsNone(got())
        self.assertIsNone(got([("1", None, None)]))
        self.assertIsNone(got([("1", "skipped", "success")]))
        self.assertEqual(got([("1", "success", "failure")]), "failure")
        self.assertEqual(got([ok, ("2", "cancelled", "skipped")]), "cancelled")
        self.assertEqual(got([("2", "success", "success")], [("1", "failure", "success")]), "success")
        for kw in ({"head_sha": OTHER}, {"status": "in_progress"}, {"event": "push"}):
            self.assertIsNone(got([(*ok, kw)]), kw)
        self.assertIsNone(got([], [(*ok, {"event": "workflow_dispatch"})]))

    def test_the_perf_jobs_have_the_names_that_publish_asks_for(self):
        self.assertIn(f"    name: {rr.BUDGETS}\n", workflow("perf.yml"))
        self.assertIn("    name: perf budgets\n    needs: plan\n    if: inputs.tier == 'perf'\n    uses: ./.github/workflows/perf.yml", workflow("ci.yml"))

    def test_a_gate_only_run_is_no_full_verdict(self):
        with mock.patch.object(ci_skip, "units", return_value=fx.WANT):
            for jobs, want in ((fx.gate(), None), (fx.full(), "success")):
                with mock.patch.object(ci_skip, "api", side_effect=[[fx.green()], jobs]), \
                        contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(rr.full_verdict("o/r", fx.SHA), want)

    def test_a_published_or_hand_made_release_is_never_touched(self):
        for kind in ("published", "hand"):
            self.refused("release " + TAG, world=World(release=kind, folder=self.folder))
            self.assertEqual(self.world.changes, [])

    def test_prepare_drops_only_its_own_draft(self):
        for kind, changes in ((None, []), ("draft", [["delete", TAG, "-R", "o/r", "--yes"]])):
            world = World(release=kind, body_sha=OTHER)
            with mock.patch.object(ci_skip, "api", return_value=world.releases), contextlib.redirect_stdout(io.StringIO()):
                rr.prepare("o/r", TAG, SHA, run=world.run)
            self.assertEqual(world.changes, changes)
        for kind, tag, sha in (("published", TAG, SHA), ("hand", TAG, SHA), (None, "main", SHA), (None, TAG, "abc")):
            world = World(release=kind)
            with mock.patch.object(ci_skip, "api", return_value=world.releases), self.assertRaises(rr.Refused):
                rr.prepare("o/r", tag, sha, run=world.run)
            self.assertEqual(world.changes, [])


class Guard(unittest.TestCase):
    def refused(self, draft=False, assets=(rr.SUMS,), error=None):
        def run(cmd):
            self.assertEqual(cmd[:4], ["gh", "release", "view", TAG])
            if error:
                raise subprocess.CalledProcessError(1, "gh", stderr=error)
            return json.dumps({"isDraft": draft, "assets": [{"name": n} for n in assets]})
        try:
            rr.guard("o/r", TAG, run=run)
        except rr.Refused as e:
            return str(e)

    def test_a_published_and_complete_release_keeps_its_files(self):
        self.assertIn("published and complete", self.refused())

    def test_the_run_that_makes_a_release_still_fills_it(self):
        self.assertIsNone(self.refused(draft=True))
        # a tag push without a draft and a preview are published before their files are there
        self.assertIsNone(self.refused(assets=("x-setup.exe",)))
        self.assertIsNone(self.refused(error="release not found"))

    def test_no_answer_is_no_permission(self):
        self.assertIn("not known", self.refused(error="HTTP 502"))


def workflow(name):
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    with open(os.path.join(root, ".github", "workflows", name), encoding="utf-8") as f:
        return f.read()


class Wiring(unittest.TestCase):
    def test_a_prebuild_builds_the_candidate_and_leaves_nothing_public(self):
        flow = workflow("release.yml")
        self.assertEqual(flow.count("ref: ${{ inputs.sha || env.TAG }}"), 4)
        # the AppImage is scanned with the rest, and a release never waits for it
        self.assertIn("needs: [create, build, build-macos, build-linux-arm64, appimage]", flow)
        self.assertFalse([f for f in rr.REQUIRED_FILES if "AppImage" in f])
        self.assertEqual(flow.count("github.event_name == 'workflow_dispatch' && !inputs.sha }}"), 2)
        self.assertIn('gh release create "$TAG" $pre --draft ', flow)
        # a target commit with other workflow files than main is refused to the token of a run
        self.assertNotRegex(flow, r"(?m)^[^#\n]*--target \"\$SHA")
        self.assertNotIn("git/refs", flow)
        self.assertNotIn("git tag", flow)

    def test_every_step_that_changes_a_release_asks_first(self):
        guard = 'tools/release_ready.py guard "$GITHUB_REPOSITORY" "$TAG"'
        steps = [s for s in workflow("release.yml").split("\n      - ") if "gh release upload" in s]
        self.assertEqual(len(steps), 5)
        for s in steps:
            self.assertIn(guard, s)
            self.assertLess(s.index(guard), s.index("gh release upload"), s[:80])
        scan = workflow("av-scan.yml")
        self.assertLess(scan.index(guard), scan.index("av_scan_release.sh \""))
        self.assertIn("from_release: {type: boolean, default: true}", scan)

    def test_only_a_trial_prebuild_is_not_scanned(self):
        jobs = workflow("release.yml")
        scan = jobs.split("\n  av-scan:\n")[1].split("\n  manifest:\n")[0]
        self.assertIn("needs.build-linux-arm64.result != 'failure' && !(inputs.sha && startsWith(inputs.tag, 'v0.0.1-trial.')) }}", scan)
        self.assertEqual(jobs.count("v0.0.1-trial."), 1)
        last = jobs.split("\n  manifest:\n")[1]
        # every run that uploaded all files (the scan asks for them) makes the sums; a red leg leaves them off,
        # so that it can be run again
        self.assertIn("if: ${{ !cancelled() && needs.av-scan.result == 'success' }}", last)
        self.assertIn('gh release upload "$TAG" "$RUNNER_TEMP/draft/SHA256SUMS.txt" --clobber\n', last)
        self.assertIn('[ -z "$PREBUILT" ] || gh release upload "$TAG" "$RUNNER_TEMP/draft/BUILD.json"', last)

    def test_the_nightly_preview_grants_what_the_called_release_asks_for(self):
        called = workflow("ci.yml").split("\n  preview-release:\n")[1]
        for wanted in ("contents: write", "actions: read"):
            self.assertIn(wanted, called)


if __name__ == "__main__":
    unittest.main()
