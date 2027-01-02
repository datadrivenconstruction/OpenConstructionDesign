# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Build the test binaries of a group of crates once, then run them in shards on other runners.

  python tools/ci_archive.py build <group> --out DIR [--tier T] <crate[+features]>...
  python tools/ci_archive.py run   <group> <k>/<n> --dir DIR [--tier T] [--only <binary of OWN>]
                                [--budget skip|only]
  python tools/ci_archive.py plan  <group> <k>/<n> --dir DIR [--tier T]
  python tools/ci_archive.py matrix <full: true|false>   GitHub outputs builds= and tests= for ci.yml

`build` runs, per crate and with that crate's own features (as its own CI job did before),
`cargo test -p <crate> --no-run`, the build of every other target, the doctests and, for ddc-cli,
the check with the ERP link; a crate written `<crate>!` also runs all its tests right there.
It writes DIR/<group>.json (what was built) and DIR/<group>.tar (the test binaries, the binaries
the tests start, the build script outputs), with paths relative to the checkout, so a runner with the same checkout path unpacks them into place.

`run` unpacks the tar and runs shard k of n. The lib binary of a crate in ci_shard.CUT is cut into parts
and each part gets a shard of its own (the last ones of the group). A crate with weights in tools/ci_shard.py is cut into
its units exactly as ci_shard.py cuts it, every other crate is one unit. Units that tools/ci_timing.json
measures above ci_shard.SPLIT_MIN minutes are cut into parts `key#i/p`: the shard lists the tests of the
binary (`--list`) and runs the test modules of its part as name filters (split_filters); modules that a
substring filter cannot tell apart share a part, and a unit that cannot be cut runs whole in part 1. Each binary runs with the
arguments, the working directory and the environment `cargo test` gives it, and its output is judged
by tools/known_tests.py as before. Before the tests of a crate a line `==== tests of <crate> ====`
names it for log readers.
"""
import json
import re
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import time
import zlib

import ci_shard
import ci_tiers
import known_tests
import open_time_gate

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# measured test minutes of a whole crate on windows-latest (full run 52414074185); unlisted: 1
CRATE_MIN = {
    "ddc-io": 30.7, "ddc-model": 28.5, "ddc-script": 5.5, "ddc-geom": 6.6, "ddc-render": 117.0,
    "ddc-cli": 2.4, "ddc-ai": 1.0, "ddc-ui": 3.8, "ddc-view": 1.5, "ddc-fem": 1.3, "ddc-bridge-proto": 1.1,
}
# of those, the lib binary alone, for a crate of ci_shard.CUT whose other binaries are worth a shard
LIB_MIN = {"ddc-io": 19.3, "ddc-model": 20.9}
# group: (build job title, crates for `build`, shards); `<crate>!` runs in the build job
GROUPS = {
    "app": ("build ddc-app", "ddc-app+test-hooks", 8),
    # ddc-cli builds and tests in its own job beside the app build, which it no longer lengthens
    "cli": ("test ddc-cli", "ddc-cli+link!", 0),
    # a test file behind a feature compiles empty without it: link and test-hooks name those features
    "libs": ("build libs", "ddc-io+link,test-hooks ddc-render ddc-view ddc-ui ddc-ai ddc-script bigfile-bench", 8),
    # pure logic: the gate runs them on ubuntu only, the full tier on every OS
    # mock-erp runs the link client against the in-process ERP
    "libs-any": ("build os-agnostic libs", "ddc-bridge-proto ddc-model ddc-geom ddc-solver ddc-ops ddc-fem ddc-calc ddc-link+mock-erp", 3),
}
WIN, LINUX = "windows-latest", "ubuntu-latest"
LIB_KINDS = {"lib", "rlib", "cdylib", "staticlib", "dylib", "proc-macro"}
# a shard whose tests took over OVER times their estimate is red, before it grows into the job's time
# limit; short shards are noise, so nothing under OVER_FLOOR minutes counts
OVER, OVER_FLOOR = 2.0, 10.0
OVER_CAP = 33.0  # red before the test job's 40 minutes cancel it, however long the estimate
ESTIMATE = {}  # {(k, n): minutes shard_of gave the shard}
# test binaries too long for a shard: left out of the crate's shards, cut test by test over jobs of
# their own. {crate: {binary: jobs}}
OWN = {"ddc-app": {"command_invariants": 10}}
OWN_MIN = 15  # what one such job may take, the estimate the overrun check measures it against
# rough relative weights by test name, until tools/ci_timing.json has the test's seconds
OWN_WEIGHTS = (("every_command_", 480), ("view_commands_", 240), ("ribbon_buttons_", 150), ("_commands_answer_", 120))


def overrun(estimate, took):
    return estimate is not None and took > max(min(OVER * estimate, OVER_CAP), OVER_FLOOR)


def tar_create(dest, paths):
    """The system tar is several times faster than tarfile on GBs of test binaries; tarfile if absent."""
    lst = dest + ".list"
    with open(lst, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(paths) + "\n")
    try:
        if subprocess.run(["tar", "-cf", os.path.relpath(dest, ROOT), "-T", os.path.relpath(lst, ROOT)], cwd=ROOT).returncode == 0:
            return
    except OSError:
        pass
    finally:
        os.remove(lst)
    with tarfile.open(dest, "w") as tf:
        for path in paths:
            tf.add(os.path.join(ROOT, path), arcname=path)


def tar_extract(src):
    try:
        if subprocess.run(["tar", "-xf", os.path.relpath(src, ROOT)], cwd=ROOT).returncode == 0:
            return
    except OSError:
        pass
    with tarfile.open(src) as tf:
        tf.extractall(ROOT, **({"filter": "tar"} if hasattr(tarfile, "tar_filter") else {}))


def rel(path):
    r = os.path.relpath(os.path.abspath(path), ROOT)
    if r.startswith(".."):
        sys.exit(f"ci_archive: {path} is outside the checkout")
    return r.replace(os.sep, "/")


def target_kind(kinds):
    return "lib" if set(kinds) & LIB_KINDS else kinds[0]


def build(group, out, tier, specs):
    os.makedirs(out, exist_ok=True)
    unfinished, timing = known_tests.load(known_tests.UNFINISHED), known_tests.load(known_tests.TIMING)
    manifest, files, failed, red = {}, set(), [], False
    for spec in specs:
        here = spec.endswith("!")
        crate, _, feats = spec.rstrip("!").partition("+")
        fa = ["--features", feats] if feats else []
        pkg = ci_shard.metadata(crate)
        cmd = ["cargo", "test", "-p", crate, "--locked", "--no-run", "--message-format=json-render-diagnostics", *fa]
        print("+ " + " ".join(cmd), flush=True)
        p = subprocess.Popen(cmd, cwd=ROOT, stdout=subprocess.PIPE)
        exes, bins = [], {}
        for raw in p.stdout:
            try:
                m = json.loads(raw)
            except ValueError:
                sys.stdout.buffer.write(raw)
                continue
            if m.get("reason") == "compiler-artifact" and m.get("executable"):
                t = m["target"]
                if m["profile"]["test"]:
                    if m["manifest_path"] == pkg["manifest_path"]:
                        exes.append({"kind": target_kind(t["kind"]), "name": t["name"], "path": rel(m["executable"])})
                        files.add(rel(m["executable"]))
                elif "bin" in t["kind"] and m["manifest_path"] == pkg["manifest_path"]:
                    bins[t["name"]] = rel(m["executable"])
                    files.add(rel(m["executable"]))
            elif m.get("reason") == "build-script-executed" and m["package_id"].startswith("path+file"):
                if m.get("out_dir") and os.path.isdir(m["out_dir"]):
                    files.add(rel(m["out_dir"]))
                for lp in m.get("linked_paths", []):
                    d = lp.split("=", 1)[-1]
                    if os.path.isdir(d) and not os.path.relpath(os.path.abspath(d), ROOT).startswith(".."):
                        files.update(rel(os.path.join(d, f)) for f in os.listdir(d) if f.lower().endswith(".dll"))
        if p.wait() != 0:
            failed.append(" ".join(cmd))
            continue
        manifest[crate] = {"pkg": pkg, "exes": exes, "bins": bins, "here": here}
        if crate == "ddc-io":
            # the budget step judges the open time against this; without it that step is red
            try:
                files.add(rel(open_time_gate.build_ref(ROOT, fa)))
            except (OSError, ValueError, subprocess.CalledProcessError) as e:
                failed.append(f"open_time_gate.build_ref: {e}")
        # the rest of what the crate's job built and checked before
        rest = [["cargo", "build", "-p", crate, "--all-targets", "--locked", *fa]] if crate not in ci_shard.WEIGHTS else []
        for c in rest:
            print("+ " + " ".join(c), flush=True)
            if subprocess.run(c, cwd=ROOT).returncode != 0:
                failed.append(" ".join(c))
        # doctests need the compiler, so they run here and not in the shards
        if crate in ci_shard.WEIGHTS:
            doc = any(u[1] == "doc" for u in ci_shard.tier_units(pkg, tier))
            cut = []  # as the doc unit of ci_shard.commands
        else:
            doc = ci_tiers.runs_crate(crate, tier) and any(
                target_kind(t["kind"]) == "lib" and t.get("doctest", True) for t in pkg["targets"])
            cut = ci_tiers.skips(crate, tier) or ci_tiers.filters(crate, tier)
        if doc:
            o = known_tests.Outcome()
            print(f"==== tests of {crate} ====", flush=True)
            o.run(["cargo", "test", "-p", crate, "--locked", "--no-fail-fast", "--doc", *fa, *(["--", *cut] if cut else [])])
            red |= bool(known_tests.report(crate, o, unfinished, timing))
        if here and crate_units(pkg, tier):
            print(f"==== tests of {crate} ====", flush=True)
            o = known_tests.Outcome()
            for exe, args in calls(manifest[crate], [(crate, "crate", None)], crate, tier):
                run_binary(o, manifest[crate], exe, args)
            red |= bool(known_tests.report(crate, o, unfinished, timing))
        if crate == "ddc-cli":
            # last: it replaces target/debug/ddc, which the tests above start, by the build without link
            c = ["cargo", "test", "-p", "ddc-cli", "--locked", "--test", "help_build"]
            print("+ " + " ".join(c), flush=True)
            if subprocess.run(c, cwd=ROOT).returncode != 0:
                failed.append(" ".join(c))
    with open(os.path.join(out, group + ".json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f)
    print(f"packing {group}: {len(files)} paths", flush=True)
    tar_create(os.path.join(out, group + ".tar"), sorted(files))
    print(f"archive {group}: {len(files)} paths, {sum(len(c['exes']) for c in manifest.values())} test binaries")
    for f in failed:
        print(f"FAILED: {f}")
    return 1 if failed or red else 0


def crate_units(pkg, tier):
    """(crate, key, kind, arg, weight) of one crate; doctests and examples ran in the build."""
    crate = pkg["name"]
    if crate in ci_shard.WEIGHTS:
        return None  # cut by ci_shard.assign
    if not ci_tiers.runs_crate(crate, tier):
        return []
    w, p = CRATE_MIN.get(crate, 1.0), ci_shard.CUT.get(crate)
    if p:
        lib = LIB_MIN.get(crate, w)
        keys = [f"lib#{i}/{p}" for i in range(1, p + 1)] if p > 1 else ["lib"]
        return [(crate, k, "lib", None, lib / p) for k in keys] + [(crate, "others", "others", None, max(w - lib, 0.1))]
    return [(crate, crate, "crate", None, w)]


def own_parts(names, n, secs):
    """The tests of a binary in n parts, heaviest first onto the lightest; each part is name filters.
    Every test must be selected by exactly one part, else the job stops."""
    def weight(t):
        return secs.get(t) or next((w for s, w in OWN_WEIGHTS if s in t), 1)
    parts, load = [[] for _ in range(n)], [0] * n
    for t in sorted(names, key=lambda t: (-weight(t), zlib.crc32(t.encode()), t)):
        j = min(range(n), key=lambda j: (load[j], j))
        parts[j].append(t)
        load[j] += weight(t)
    bad = [t for t in names if sum(bool(p) and hits(t, p, []) for p in parts) != 1]
    if bad or len(names) != len(set(names)):
        sys.exit(f"ci_archive: the parts do not hold these tests exactly once: {' '.join(bad)}")
    return parts


def own_calls(entry, binary, k, n, tier, lister):
    """(binary, libtest arguments) of job k of n of a binary of OWN; an empty part runs nothing."""
    cut = ci_tiers.skips(entry["pkg"]["name"], tier)
    exes = [e for e in entry["exes"] if e["kind"] == "test" and e["name"] == binary]
    if not exes:
        sys.exit(f"ci_archive: no binary for test {binary}")
    if lister is None:
        return [(exes[0], [f"<part {k}/{n}>"])]
    names = [t for t in lister(entry, exes[0]) if hits(t, [], pos_skip(cut)[1])]
    if not names:
        sys.exit(f"ci_archive: {binary} lists no test")
    part = own_parts(names, n, ci_shard.test_timing(entry["pkg"]["name"]))[k - 1]
    return [(exes[0], [*part, *cut])] if part else []


def shard_of(manifest, k, n, tier):
    """[(crate, [(key, kind, arg)])] of shard k: sharded crates by ci_shard, the rest by weight."""
    sharded = [c for c in manifest if c in ci_shard.WEIGHTS]
    whole = [u for c in manifest if c not in ci_shard.WEIGHTS and not manifest[c].get("here") for u in crate_units(manifest[c]["pkg"], tier)]
    if sharded and whole:
        sys.exit("ci_archive: a group holds either one sharded crate or whole crates")
    if sharded:
        (crate,) = sharded
        pkg = manifest[crate]["pkg"]
        ci_shard.check(pkg, n)
        shards, load = ci_shard.assign(pkg, n, tier, split=True, leave=OWN.get(crate, ()))
        units = [u for u in shards[k - 1] if u[1] not in ("doc", "examples")]
        ESTIMATE[k, n] = load[k - 1]
        print(f"shard {k}/{n} of {crate}, about {load[k - 1]:.0f} min: " + " ".join(u[0] for u in units))
        return [(crate, units)]
    shards, load = [[] for _ in range(n)], [0.0] * n
    parts = [u for u in whole if u[2] == "lib"]
    free = n - len(parts) if n > len(parts) else 0
    if free:
        for i, u in enumerate(parts, free):
            shards[i], load[i] = [u], u[4]
        whole = [u for u in whole if u not in parts]
    for u in sorted(whole, key=lambda u: (-u[4], u[0])):
        i = min(range(free or n), key=lambda j: (load[j], j))
        shards[i].append(u)
        load[i] += u[4]
    ESTIMATE[k, n] = load[k - 1]
    print(f"shard {k}/{n}, about {load[k - 1]:.0f} min: " + " ".join(u[0] for u in shards[k - 1]))
    return [(u[0], [(u[1], u[2], u[3])]) for u in shards[k - 1]]


def hits(name, pos, skip):
    """Whether libtest runs `name` for these filters (substring match) and `--skip` strings."""
    return (not pos or any(f in name for f in pos)) and not any(f in name for f in skip)


def group_key(name, depth):
    mods = name.split("::")[:-1]
    return "::".join(mods[:depth]) + "::" if mods else name


def pos_skip(args):
    """(positive filters, --skip strings) of libtest arguments."""
    pos, skip, i = [], [], 0
    while i < len(args):
        if args[i] == "--skip" and i + 1 < len(args):
            skip.append(args[i + 1])
            i += 2
        else:
            pos.append(args[i])
            i += 1
    return pos, skip


def split_filters(names, args, p, per_test=1.0, weights=None, secs=None):
    """Cut the tests that libtest arguments `args` select out of `names` (every test of the binary)
    into p parts by test module. Returns the filters of each part (a part may get none), to run
    with the `--skip` strings of `args` and without its positive filters, or None when no module
    depth gives filters that run only selected tests. A filter is a substring, so a module path
    can match a test of another module: such modules go into the same part.
    A module weighs its seconds in `weights` (tools/ci_timing.json), else its test count times
    `per_test` (a test in `secs` weighs its measured seconds); the heaviest goes first onto the lightest part, ties by crc32 of the module name."""
    pos, skip, i = [], [], 0
    while i < len(args):
        if args[i] == "--skip" and i + 1 < len(args):
            skip.append(args[i + 1])
            i += 2
        elif args[i].startswith("-"):
            return None
        else:
            pos.append(args[i])
            i += 1
    picked = {n for n in names if hits(n, pos, skip)}
    if not picked:
        return None
    weights = weights or {}
    leaf = False
    for depth in range(1, 8):
        groups = {}
        for n in sorted(picked):
            # the last level: every test is its own group, its full name the filter
            groups.setdefault(n if leaf else group_key(n, depth), []).append(n)
        if len(groups) < 4 * p and any(n.count("::") > depth for n in picked):
            continue
        # a module heavier than a whole part is cut one level deeper, so its slow tests spread
        gw = [sum((secs or {}).get(n, per_test) for n in ns) for ns in groups.values()]
        if max(gw) > sum(gw) / p and not leaf and len(groups) > 1:
            leaf = not any(n.count("::") > depth for n in picked)
            continue
        root = {g: g for g in groups}
        def find(g):
            while root[g] != g:
                root[g] = root[root[g]]
                g = root[g]
            return g
        of = {n: g for g, ns in groups.items() for n in ns}
        for g in groups:
            ran = [n for n in names if g in n and not any(f in n for f in skip)]
            if not picked.issuperset(ran):
                break
            for n in ran:
                root[find(of[n])] = find(g)
        else:
            comps = {}
            for g in groups:
                comps.setdefault(find(g), []).append(g)
            secs = secs or {}
            w = {c: sum(weights.get(g, sum(secs.get(n, per_test) for n in groups[g])) for g in gs) for c, gs in comps.items()}
            load, parts = [0.0] * p, [[] for _ in range(p)]
            for c in sorted(comps, key=lambda c: (-w[c], zlib.crc32(c.encode()), c)):
                j = min(range(p), key=lambda j: (load[j], j))
                parts[j] += comps[c]
                load[j] += w[c]
            return [sorted(f) for f in parts]
    return None


def listed(entry, exe):
    """Names of the tests in a test binary (`--list`, as libtest prints them)."""
    env, cwd = env_for(entry, exe)
    out = subprocess.run([os.path.join(ROOT, exe["path"]), "--list", "--format", "terse"], cwd=cwd, env=env,
                         capture_output=True, text=True, encoding="utf-8", errors="replace")
    if out.returncode:
        sys.exit(f"ci_archive: {exe['path']} --list failed: {out.stderr[-500:]}")
    return [x[:-6] for x in out.stdout.splitlines() if x.endswith(": test")]


def part_args(entry, exe, args, key, lister):
    """libtest arguments of one part `key#i/p` of a unit that runs `args`; None: nothing to run.
    A unit that cannot be cut exactly runs whole in its first part (and prints why)."""
    crate = entry["pkg"]["name"]
    i, p = (int(x) for x in key.partition("#")[2].split("/"))
    if lister is None:
        return [*args, f"<part {i}/{p}>"]
    t = ci_shard.timing(crate).get(key.partition("#")[0], {})
    names, secs = lister(entry, exe), ci_shard.test_timing(crate)
    per_test = 1.0
    if t:
        # the unit's time not carried by its measured slow tests is shared by the others
        slow = [secs[n] for n in names if n in secs and hits(n, *pos_skip(args))]
        per_test = max(t["s"] - sum(slow), 0) / max(t["tests"] - len(slow), 1)
    cut = split_filters(names, args, p, per_test, secs=secs)
    if cut is None:
        print(f"ci_archive: {key} cannot be cut by test module, it runs whole in part 1/{p}", flush=True)
        return list(args) if i == 1 else None
    skip = [x for j in range(1, len(args)) if args[j - 1] == "--skip" for x in ("--skip", args[j])]
    return [*cut[i - 1], *skip] if cut[i - 1] else None


def calls(entry, units, crate, tier, lister=listed):
    """(binary, libtest arguments) as `cargo test` of ci_shard.commands / known_tests would run them."""
    cut = ci_tiers.skips(crate, tier)
    exes = entry["exes"]
    def of(kind, name=None):
        return [e for e in exes if e["kind"] == kind and (name is None or e["name"] == name)]
    out = []
    for key, kind, arg in units:
        got = []
        if kind in ("lib", "lib-rest") and not of("lib"):
            sys.exit(f"ci_archive: no lib binary of {crate}")
        if kind == "others":
            cut2 = ci_tiers.skips(crate, tier) or ci_tiers.filters(crate, tier)
            got = [(e, list(cut2)) for e in exes if e["kind"] != "lib"]
        elif kind == "crate":
            cut2 = ci_tiers.skips(crate, tier) or ci_tiers.filters(crate, tier)
            got = [(e, list(cut2)) for e in exes]
        elif kind == "lib":
            got = [(e, [*(arg or ()), *cut]) for e in of("lib")]
        elif kind == "lib-rest":
            got = [(e, [x for s in arg for x in ("--skip", s)] + cut) for e in of("lib")]
        elif kind == "filtered":
            got = [(e, list(arg)) for e in exes if e["kind"] in ("lib", "bin", "test")]
        elif kind in ("test-rest", "solo"):
            found = of("test", arg[0])
            if not found:
                sys.exit(f"ci_archive: no binary for test {arg[0]} of {crate}")
            got = [(e, [*ci_shard.solo_args(kind, arg), *cut]) for e in found]
        elif kind in ("test", "bin"):
            found = of(kind, arg)
            if not found:
                sys.exit(f"ci_archive: no binary for {kind} {arg} of {crate}")
            got = [(e, list(cut)) for e in found]
        if "#" in key and kind in ci_shard.SPLIT_KINDS:
            got = [(e, a) for e, a in ((e, part_args(entry, e, a, key, lister)) for e, a in got) if a is not None]
        out += got
    return out


def env_for(entry, exe):
    pkg, env = entry["pkg"], dict(os.environ)
    mdir = os.path.dirname(pkg["manifest_path"])
    ver = pkg["version"].split("+")[0]
    major, minor, patch = (ver.split("-")[0].split(".") + ["0", "0"])[:3]
    env.update({
        "CARGO_MANIFEST_DIR": mdir, "CARGO_MANIFEST_PATH": pkg["manifest_path"], "CARGO_PKG_NAME": pkg["name"],
        "CARGO_PKG_VERSION": pkg["version"], "CARGO_PKG_VERSION_MAJOR": major, "CARGO_PKG_VERSION_MINOR": minor,
        "CARGO_PKG_VERSION_PATCH": patch, "CARGO_PKG_VERSION_PRE": ver.partition("-")[2],
        "CARGO_PKG_AUTHORS": ":".join(pkg.get("authors") or []), "CARGO_PKG_DESCRIPTION": pkg.get("description") or "",
        "CARGO_PKG_HOMEPAGE": pkg.get("homepage") or "", "CARGO_PKG_REPOSITORY": pkg.get("repository") or "",
        "CARGO_PKG_LICENSE": pkg.get("license") or "", "CARGO_CRATE_NAME": exe["name"].replace("-", "_"),
        "CARGO_TARGET_TMPDIR": os.path.join(ROOT, "target", "tmp"),
    })
    for name, path in entry["bins"].items():
        env[f"CARGO_BIN_EXE_{name}"] = os.path.join(ROOT, path)
    cargo = shutil.which("cargo")
    if cargo:
        env["CARGO"] = cargo
    deps = os.path.dirname(os.path.join(ROOT, exe["path"]))
    env["PATH"] = os.pathsep.join([deps, os.path.dirname(deps), env.get("PATH", "")])
    return env, mdir


# tests that run alone in their own process with a deadline: a hang turns red here, not a cancelled shard
ALONE = {
    "ux_esc_steps_tests::every_interactive_tool_has_a_hint_for_every_step": 600,
    "web_files::tests::a_command_the_page_cannot_run_is_off": 600,
}


def run_binary(outcome, entry, exe, args, timeout=None):
    env, cwd = env_for(entry, exe)
    path = os.path.join(ROOT, exe["path"])
    cmd = [path, *args]
    print(f"     Running {exe['kind']} {exe['name']} ({exe['path']})\n+ " + " ".join(cmd), flush=True)
    p = subprocess.Popen(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    lines = []
    timer = None
    if timeout:
        import threading
        timer = threading.Timer(timeout, p.kill)
        timer.start()
    for raw in p.stdout:
        sys.stdout.buffer.write(raw)
        sys.stdout.buffer.flush()
        lines.append(raw.decode("utf-8", "replace"))
    rc = p.wait()
    if timer:
        timer.cancel()
        if rc and not any(RESULT_LINE in x for x in lines):
            print(f"ci_archive: {' '.join(args)} killed after {timeout} s", flush=True)
    if rc:
        # a crash (0xC0000005, 0xC00000FD...) prints nothing else
        print(f"ci_archive: {exe['name']} exited with {rc} ({rc & 0xFFFFFFFF:#010x})", flush=True)
        # what cargo prints for a red target; known_tests counts these against the red results
        line = f"error: test failed, to rerun pass `--{exe['kind']} {exe['name']}`"
        print(line, flush=True)
        lines.append(line + "\n")
    outcome.add(lines, rc)
    return lines


# a test's result line as libtest starts it; output of other tests may follow on the same line
RESULT_LINE = "test result:"
SEEN = re.compile(r"test (\S+?)(?: - should panic)? \.\.\. ")


def cpu_name():
    try:
        with open("/proc/cpuinfo", encoding="utf-8") as f:
            return next(line.split(":", 1)[1].strip() for line in f if line.startswith("model name"))
    except (OSError, StopIteration):
        return os.environ.get("PROCESSOR_IDENTIFIER") or platform.processor() or "unknown"


def run(group, k, n, d, tier, mode, only=None, budgets=None):
    with open(os.path.join(d, group + ".json"), encoding="utf-8") as f:
        manifest = json.load(f)
    if only:
        (crate,) = [c for c in manifest if only in OWN.get(c, ())]
        ESTIMATE[k, n] = OWN_MIN
        print(f"job {k}/{n} of {only}")
        plan = [(crate, [])]
    else:
        plan = shard_of(manifest, k, n, tier)

    def planned(crate, units, lister):
        if only:
            return own_calls(manifest[crate], only, k, n, tier, lister)
        return calls(manifest[crate], units, crate, tier) if lister else calls(manifest[crate], units, crate, tier, None)

    if mode == "plan":
        for crate, units in plan:
            for exe, args in planned(crate, units, None):
                print(f"{crate} {exe['path']} {' '.join(args)}")
        return 0
    # the budget step follows the shard step in the same checkout, which unpacked already
    if budgets != "only":
        print(f"unpacking {group}", flush=True)
        tar_extract(os.path.join(d, group + ".tar"))
        print(f"unpacked {group}", flush=True)
    os.makedirs(os.path.join(ROOT, "target", "tmp"), exist_ok=True)
    unfinished, timing = known_tests.load(known_tests.UNFINISHED), known_tests.load(known_tests.TIMING)
    red, picked, ran, start = False, 0, 0, time.monotonic()
    for crate, units in plan:
        print(f"==== tests of {crate} ====", flush=True)
        o = known_tests.Outcome()
        before = ran
        for exe, args in planned(crate, units, listed):
            # time-budget tests run after the rest, each in its own process, so no fuzz test shares their
            # cores; one test per process keeps libtest's result line whole, as known_tests reads it
            names = listed(manifest[crate], exe)
            selected = {t for t in names if hits(t, *pos_skip(args))}
            budget = sorted(t for t in selected if "budget" in t or t in ALONE)
            if budgets == "only" and not budget:
                continue
            picked, ran = picked + len(selected), ran + 1
            skip = [x for t in (["budget"] if any("budget" in t for t in budget) else []) + [t for t in budget if t in ALONE]
                    for x in ("--skip", t)]
            lines = [] if budgets == "only" else run_binary(o, manifest[crate], exe, [*args, *skip])
            for t in budget if budgets != "skip" else ():
                print(f"ci_archive: {t} runs alone on CPU: {cpu_name()}", flush=True)
                if budgets == "only" and t.endswith(open_time_gate.TEST):
                    env, cwd = env_for(manifest[crate], exe)
                    got, rc = open_time_gate.run(os.path.join(ROOT, exe["path"]),
                                                 os.path.join(ROOT, open_time_gate.BINARY), t, env, cwd)
                    o.add(got, rc)
                    lines += got
                else:
                    lines += run_binary(o, manifest[crate], exe, [t, "--exact"], ALONE.get(t))
            if budgets:
                selected = set(budget) if budgets == "only" else selected - set(budget)
            seen = {m[1] for x in lines for m in SEEN.finditer(x)}
            if selected - seen:
                gone = sorted(selected - seen)
                print(f"ci_archive: {len(gone)} selected tests of {exe['name']} gave no result: {' '.join(gone[:20])}", flush=True)
                o.problems.append(f"{exe['name']}: {len(gone)} selected tests gave no result")
        if budgets != "only" or ran > before:
            red |= bool(known_tests.report(crate, o, unfinished, timing))
    if budgets == "only":
        print(f"ci_archive: {ran} test binaries of shard {k}/{n} have budget tests")
        return 1 if red else 0
    # nothing run is never green: an empty --list, or parts of a unit that could not be cut
    if not picked:
        print(f"ci_archive: shard {k}/{n} of {group} selected no test", flush=True)
        return 1
    took = (time.monotonic() - start) / 60
    if overrun(ESTIMATE.get((k, n)), took):
        print(f"::error::ci_archive: shard {k}/{n} of {group} took {took:.0f} min, estimated {ESTIMATE[k, n]:.0f}: "
              "refresh tools/ci_timing.json (python tools/ci_timing.py)", flush=True)
        return 1
    return 1 if red else 0


def matrix(full):
    builds, tests = [], []
    for os_ in (WIN, LINUX):
        for g, (title, crates, n) in GROUPS.items():
            if not full and (os_ == LINUX) != (g == "libs-any"):
                continue
            builds.append({"os": os_, "name": g, "title": title, "crates": crates})
            label = "ddc-app" if g == "app" else g
            own = [c for c in (s.partition("+")[0] for s in crates.split()) for _ in range(ci_shard.CUT.get(c, 0))]
            names = [label] * (n - len(own)) + own
            tests += [{"os": os_, "crate": names[k - 1], "group": g, "shard": f"{k}/{n}"} for k in range(1, n + 1)]
            for c in (s.partition("+")[0] for s in crates.split()):
                for binary, m in OWN.get(c, {}).items():
                    tests += [{"os": os_, "crate": binary, "group": g, "shard": f"{k}/{m}", "only": binary}
                              for k in range(1, m + 1)]
    return builds, tests


def opt(argv, name, default=None):
    if name in argv:
        i = argv.index(name)
        if i + 1 >= len(argv):
            sys.exit(f"ci_archive: {name} needs a value")
        val = argv[i + 1]
        del argv[i:i + 2]
        return val
    return default


def main(argv):
    argv = list(argv)
    tier = opt(argv, "--tier", "all")
    if tier not in ci_tiers.TIERS:
        sys.exit(f"ci_archive: bad tier {tier!r}")
    out, d, only = opt(argv, "--out"), opt(argv, "--dir"), opt(argv, "--only")
    budgets = opt(argv, "--budget")
    if budgets not in (None, "skip", "only"):
        sys.exit(f"ci_archive: bad --budget {budgets!r}")
    if len(argv) == 3 and argv[1] == "matrix":
        builds, tests = matrix(argv[2] == "true")
        print("builds=" + json.dumps(builds))
        print("tests=" + json.dumps(tests))
        return 0
    if len(argv) >= 4 and argv[1] == "build" and out:
        return build(argv[2], out, tier, argv[3:])
    if len(argv) == 4 and argv[1] in ("run", "plan") and d:
        k, n = (int(x) for x in argv[3].split("/"))
        if not 1 <= k <= n:
            sys.exit(f"ci_archive: bad shard {argv[3]}")
        return run(argv[2], k, n, d, tier, argv[1], only, budgets)
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
