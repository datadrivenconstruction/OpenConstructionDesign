# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Build the test binaries of a group of crates once, then run them in shards on other runners.

  python tools/ci_archive.py build <group> --out DIR [--tier T] <crate[+features]>...
  python tools/ci_archive.py run   <group> <k>/<n> --dir DIR [--tier T]
  python tools/ci_archive.py plan  <group> <k>/<n> --dir DIR [--tier T]
  python tools/ci_archive.py matrix <full: true|false> [group]...   GitHub outputs groups= and caches= for ci.yml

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
import shutil
import subprocess
import sys
import tarfile
import zlib

import ci_shard
import ci_tiers
import known_tests

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# measured test minutes of a whole crate on windows-latest (gate run 47305044370); unlisted: 1
CRATE_MIN = {
    "ddc-io": 12.5, "ddc-model": 10.4, "ddc-script": 6.6, "ddc-geom": 4.3, "ddc-render": 32.0,
    "ddc-cli": 2.4, "ddc-ai": 1.4, "ddc-fem": 1.3, "ddc-ui": 1.2, "ddc-bridge-proto": 1.1,
}
# group: (build job title, crates for `build`, shards); `<crate>!` runs in the build job
GROUPS = {
    "app": ("build ddc-app", "ddc-app", 8),
    # ddc-cli builds and tests in its own job beside the app build, which it no longer lengthens
    "cli": ("test ddc-cli", "ddc-cli!", 0),
    # link adds the elements.parquet writer and the contract check to the run of ddc-io
    "libs": ("build libs", "ddc-io+link ddc-render ddc-ui ddc-ai ddc-script bigfile-bench", 4),
    # pure logic: the gate runs them on ubuntu only, the full tier on every OS
    # mock-erp runs the link client against the in-process ERP
    "libs-any": ("build os-agnostic libs", "ddc-bridge-proto ddc-model ddc-geom ddc-solver ddc-ops ddc-fem ddc-calc ddc-link+mock-erp", 2),
}
WIN, LINUX = "windows-latest", "ubuntu-latest"
LIB_KINDS = {"lib", "rlib", "cdylib", "staticlib", "dylib", "proc-macro"}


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
        # the rest of what the crate's job built and checked before
        rest = [["cargo", "build", "-p", crate, "--all-targets", "--locked", *fa]] if crate not in ci_shard.WEIGHTS else []
        if crate == "ddc-cli":
            rest.append(["cargo", "check", "-p", "ddc-cli", "--features", "link", "--locked"])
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
        return [(crate, f"lib#{i}/{p}", "lib", None, w / p) for i in range(1, p + 1)] + [(crate, "others", "others", None, 0.1)]
    return [(crate, crate, "crate", None, w)]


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
        shards, load = ci_shard.assign(pkg, n, tier, split=True)
        units = [u for u in shards[k - 1] if u[1] not in ("doc", "examples")]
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


def run(group, k, n, d, tier, mode):
    with open(os.path.join(d, group + ".json"), encoding="utf-8") as f:
        manifest = json.load(f)
    plan = shard_of(manifest, k, n, tier)
    if mode == "plan":
        for crate, units in plan:
            for exe, args in calls(manifest[crate], units, crate, tier, None):
                print(f"{crate} {exe['path']} {' '.join(args)}")
        return 0
    print(f"unpacking {group}", flush=True)
    tar_extract(os.path.join(d, group + ".tar"))
    print(f"unpacked {group}", flush=True)
    os.makedirs(os.path.join(ROOT, "target", "tmp"), exist_ok=True)
    unfinished, timing = known_tests.load(known_tests.UNFINISHED), known_tests.load(known_tests.TIMING)
    red = False
    for crate, units in plan:
        print(f"==== tests of {crate} ====", flush=True)
        o = known_tests.Outcome()
        for exe, args in calls(manifest[crate], units, crate, tier):
            # time-budget tests run after the rest, each in its own process, so no fuzz test shares their
            # cores; one test per process keeps libtest's result line whole, as known_tests reads it
            names = listed(manifest[crate], exe)
            selected = {t for t in names if hits(t, *pos_skip(args))}
            budget = sorted(t for t in selected if "budget" in t or t in ALONE)
            skip = [x for t in (["budget"] if any("budget" in t for t in budget) else []) + [t for t in budget if t in ALONE]
                    for x in ("--skip", t)]
            lines = run_binary(o, manifest[crate], exe, [*args, *skip])
            for t in budget:
                lines += run_binary(o, manifest[crate], exe, [t, "--exact"], ALONE.get(t))
            seen = {m[1] for x in lines for m in SEEN.finditer(x)}
            if selected - seen:
                gone = sorted(selected - seen)
                print(f"ci_archive: {len(gone)} selected tests of {exe['name']} gave no result: {' '.join(gone[:20])}", flush=True)
                o.problems.append(f"{exe['name']}: {len(gone)} selected tests gave no result")
        red |= bool(known_tests.report(crate, o, unfinished, timing))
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
    return builds, tests


def outputs(full, only=()):
    """`groups`: {group: {builds, tests}} for the job pair of each group (only the named ones);
    `caches`: the builds whose caches a landing fills, all of them or those the gate does not build."""
    if unknown := set(only) - set(GROUPS):
        sys.exit(f"ci_archive: no such group: {' '.join(sorted(unknown))}")
    builds, tests = matrix(full)
    groups = {g: {"builds": [b for b in builds if b["name"] == g], "tests": [t for t in tests if t["group"] == g]}
              for g in GROUPS if not only or g in only}
    unbuilt = [{"os": LINUX, "name": "app", "title": "", "crates": "ddc-app"}]  # what branch-check restores
    return {"groups": groups, "caches": {"unbuilt": unbuilt, "all": matrix(False)[0] + unbuilt}}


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
    out, d = opt(argv, "--out"), opt(argv, "--dir")
    if len(argv) >= 3 and argv[1] == "matrix":
        for k, v in outputs(argv[2] == "true", argv[3:]).items():
            print(f"{k}={json.dumps(v)}")
        return 0
    if len(argv) >= 4 and argv[1] == "build" and out:
        return build(argv[2], out, tier, argv[3:])
    if len(argv) == 4 and argv[1] in ("run", "plan") and d:
        k, n = (int(x) for x in argv[3].split("/"))
        if not 1 <= k <= n:
            sys.exit(f"ci_archive: bad shard {argv[3]}")
        return run(argv[2], k, n, d, tier, argv[1])
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
