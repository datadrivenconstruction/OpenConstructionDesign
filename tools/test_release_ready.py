# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Tests of tools/release_ready.py: python tools/test_release_ready.py"""
import contextlib
import io
import json
import os
import shutil
import tempfile
import unittest
from unittest import mock

import ci_skip
import release_ready as rr
import test_ci_skip as fx

SHA, OTHER, TAG = "a" * 40, "b" * 40, "v9.9.9"
FILES = tuple("x" + end for end in rr.REQUIRED_FILES)


def draft(folder, sha=SHA, **built):
    for n in FILES:
        with open(os.path.join(folder, n), "w") as f:
            f.write(n)
    made = rr.manifest(TAG, {"sha": sha, "cargo_lock": "l", "toolchain": "t", "workflow": "w", **built}, folder)
    with open(os.path.join(folder, rr.MANIFEST), "w") as f:
        json.dump(made, f)
    write_scan(folder, made["files"])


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

    def publish(self, world=None, sha=SHA, verdict="success"):
        self.world = world or World(folder=self.folder)
        with mock.patch.object(ci_skip, "api", return_value=self.world.releases):
            return rr.publish("o/r", TAG, sha, run=self.world.run, verdict=lambda *_: verdict)

    def refused(self, why, **kw):
        with self.assertRaisesRegex(rr.Refused, why):
            self.publish(**kw)
        self.assertFalse([c for c in self.world.changes if "--draft=false" in c or c[0] == "create"])

    def test_the_prebuilt_draft_of_this_commit_is_published_and_no_tag_is_made(self):
        self.assertEqual(self.publish(), "published")
        self.assertEqual(self.world.changes, [["edit", TAG, "-R", "o/r", "--title", f"OpenConstructionDesign {TAG}",
                                               "--draft=false", "--verify-tag"]])

    def test_no_release_means_a_build_as_before(self):
        self.assertEqual(self.publish(World(release=None)), "build")
        self.assertEqual(self.world.changes, [])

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


def workflow(name):
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    with open(os.path.join(root, ".github", "workflows", name), encoding="utf-8") as f:
        return f.read()


class Wiring(unittest.TestCase):
    def test_a_prebuild_builds_the_candidate_and_leaves_nothing_public(self):
        flow = workflow("release.yml")
        self.assertEqual(flow.count("ref: ${{ inputs.sha || env.TAG }}"), 3)
        self.assertEqual(flow.count("github.event_name == 'workflow_dispatch' && !inputs.sha }}"), 2)
        self.assertIn('gh release create "$TAG" $pre --draft ', flow)
        # a target commit with other workflow files than main is refused to the token of a run
        self.assertNotRegex(flow, r"(?m)^[^#\n]*--target \"\$SHA")
        self.assertNotIn("git/refs", flow)
        self.assertNotIn("git tag", flow)

    def test_only_a_trial_prebuild_is_not_scanned(self):
        jobs = workflow("release.yml")
        scan = jobs.split("\n  av-scan:\n")[1].split("\n  manifest:\n")[0]
        self.assertIn("needs.build-linux-arm64.result != 'failure' && !(inputs.sha && startsWith(inputs.tag, 'v0.0.1-trial.')) }}", scan)
        self.assertEqual(jobs.count("v0.0.1-trial."), 1)
        self.assertIn("inputs.sha && needs.av-scan.result == 'success'", jobs.split("\n  manifest:\n")[1])

    def test_the_nightly_preview_grants_what_the_called_release_asks_for(self):
        called = workflow("ci.yml").split("\n  preview-release:\n")[1]
        for wanted in ("contents: write", "actions: read"):
            self.assertIn(wanted, called)


if __name__ == "__main__":
    unittest.main()
