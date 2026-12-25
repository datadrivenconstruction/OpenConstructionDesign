# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Split the tests of one crate into N CI shards that together run exactly what `cargo test` runs.

  python tools/ci_shard.py plan  <crate> <k>/<n>   print the units of shard k
  python tools/ci_shard.py build <crate> <k>/<n>   compile what shard k runs
  python tools/ci_shard.py run   <crate> <k>/<n>   run shard k (every unit, failures collected)
  python tools/ci_shard.py check <crate> <n>       assert the n shards cover every target once

`plan`, `build` and `run` take `--tier fast|generator|heavy|all` (default all), see tools/ci_tiers.py.

Targets come from `cargo metadata`, so a new test file is always picked up. The lib of a crate
listed in LIB_GROUPS is cut by test-name filters; its rest unit skips the same strings, so the
lib tests are split exactly. Units go to shards by measured minutes (largest first). `run` judges
failed tests with tools/known_tests.py (lists tests/unfinished.txt and tests/timing.txt). A test
binary `tests/<dir>/main.rs` weighs its own entry, else the sum of its member files' entries.
"""
import json
import math
import os
import re
import subprocess
import sys

import ci_tiers
import known_tests

# Minutes per target on a 4-core CI runner (debug build); unlisted targets weigh DEFAULT_MIN.
WEIGHTS = {
    "ddc-gen": {
        "lib": 2, "locks": 30, "hosted": 18, "lift": 12, "add_storey": 11, "openings": 8,
        "keys": 6.5, "bench": 6.5, "lattice_tower_t01": 6, "dc": 4.5, "fire_tower": 3.5,
        "assembly": 3.2, "conflict": 2.3, "fire_egress": 2, "fire": 1.6, "golden": 1.6,
        "design": 1.4, "hvac3": 1.4, "levels": 1.4, "plant": 1.2, "checks": 1.2, "brief": 1,
        "eval": 1, "landscape": 1, "anygeo": 0.8, "freeform": 0.7, "basement": 0.6,
        "hvac2": 0.6, "foundation": 0.4, "curve": 0.3, "mep5": 0.3, "place": 0.3,
        "apartment_counts": 0.1, "block": 0.1, "bridge_approach": 0.1, "gap_kinds": 0.1,
        "h05_defaults": 0.1, "hangar": 0.1, "longspan": 0.1,
    },
    "ddc-app": {
        # a lib unit carries 3 min for building the lib tests; an entry for a tests/<dir>/main.rs
        # binary replaces the sum of its members; lib:ai_tower has tests only with the feature generator
        "lib:qa": 14.7, "lib:layout": 12.5, "lib:ai": 15, "lib:ai_eval": 8, "lib:ai_tower": 0.5, "lib:rest": 9, "lib:tools": 5, "lib:shell": 5,
        "filtered": 48, "app_ai_b:h01_tower": 37, "app_ai_b:h11_tower": 37,
        "app_ai_a": 1, "app_ai_b": 3, "app_ai_c": 1.5, "app_ai_d": 3, "app_ai_e": 1.5,
        "app_ai_f": 3.4, "app_ai_g": 6, "app_e2e_a": 0.6, "app_e2e_b": 4.6, "app_e2e_c": 1.6,
        "command_invariants": 3, "e2e_ai_project": 5, "e2e_goal": 1, "e2e_ai_checkpoints": 0.6,
        "e2e_ai_invariants": 0.6, "e2e_ai_live": 0.4, "e2e_ai_flow": 0.3, "ai_contract": 0.1, "aifam_eval": 0.1, "big_bodies": 0.1,
        "ai_limits_commands": 0.1, "big_model": 0.1, "big_model_rows": 0.1, "conn_bench": 0.1,
        "detail_bench": 0.1, "e2e_ai_erp_brief": 0.2, "e2e_ai_palette": 0.1, "e2e_ai_script": 0.1,
        "e2e_ai_stepped": 0.1, "e2e_ix_scripts": 0.1, "frame_budget": 0.1, "fuzz_units": 0.1,
        "idle_repaint": 0.1, "offscreen_3d": 0.2, "perf_gate": 0.1, "plan_hover_cost": 0.1,
        "qa_app_input": 0.1, "release_budgets": 0.1, "session_teardown": 0.1, "view_only_reads": 0.1,
        "link_erp": 0.3, "link_live": 0.1, "web_draft": 0.2,
        "link_erp_revisions": 0.1,
    },
}
# crates whose lib tests are one long binary: ci_archive.py cuts it by test module over jobs of their own
CUT = {"ddc-render": 2}
DEFAULT_MIN = {"ddc-gen": 3.0, "ddc-app": 1.5}

# Measured seconds and test counts per unit of the last green gate (tools/ci_timing.py writes it);
# a unit listed there weighs its measured minutes, any other unit its entry in WEIGHTS above.
TIMING_FILE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ci_timing.json")
# A unit measured above SPLIT_MIN minutes is cut into parts of about that size (at most MAX_PARTS)
# when the shards of an archive are planned; tools/ci_archive.py cuts it by test module.
SPLIT_MIN, MAX_PARTS = 4.0, 4
SPLIT_KINDS = ("lib", "lib-rest", "test")


TESTS = "/tests"  # ci_timing.json key suffix: {test name: seconds} of the tests of a second or more


def test_timing(crate):
    """{test name: seconds} measured for a crate's slower tests; empty without the file."""
    return timing(crate + TESTS)


def timing(crate):
    """{unit key: {"s": seconds, "tests": count}} measured for a crate; empty without the file."""
    try:
        with open(TIMING_FILE, encoding="utf-8") as f:
            return json.load(f).get(crate, {})
    except OSError:
        return {}

# Lib test-name filters (substring match, as libtest does); one unit per group plus a rest unit.
# A group skips the filters of other groups that are longer forms of its own.
LIB_GROUPS = {
    "ddc-app": {
        "lib:qa": ["qa_app_layout::"],
        "lib:layout": ["layout_contract::", "layout_fold::", "layout_looks_tests::"],
        "lib:ai": ["ai::"],
        "lib:ai_eval": ["ai::eval::"],
        "lib:ai_tower": ["ai::eval::tests_h01::"],
        "lib:tools": ["tools::"],
        "lib:shell": ["shell::"],
    },
}

# Tests that need most of a runner's memory, each a unit and so a process of its own: what one leaves in
# its process is not there for the next. {crate: {test binary: {unit key: full test name}}}
SOLO = {
    "ddc-app": {
        "app_ai_b": {
            "app_ai_b:h01_tower": "e2e_ai_h01_tower::h01_tower_through_the_tools_meets_every_oracle",
            "app_ai_b:h11_tower": "e2e_ai_h01_tower::h11_russian_tower_through_the_tools_meets_every_oracle",
        },
    },
}


def metadata(crate):
    out = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
                         capture_output=True, check=True).stdout
    for pkg in json.loads(out)["packages"]:
        if pkg["name"] == crate:
            return pkg
    sys.exit(f"ci_shard: no package {crate}")


def default_features(pkg):
    feats, on, todo = pkg.get("features", {}), set(), ["default"]
    while todo:
        f = todo.pop()
        if f in on or f not in feats:
            continue
        on.add(f)
        todo.extend(x for x in feats[f] if "/" not in x and not x.startswith("dep:"))
    return on


def lib_args(groups, g):
    """libtest arguments of one group: its filters, minus the groups cut out of it."""
    inner = [s for o, f in groups.items() if o != g for s in f if any(a in s for a in groups[g])]
    return (*groups[g], *(x for s in inner for x in ("--skip", s)))


def solo_args(kind, arg):
    """libtest arguments of a test of SOLO, or of the rest of its binary."""
    return [arg[1], "--exact"] if kind == "solo" else [x for t in arg[1:] for x in ("--skip", t)]


def units(pkg):
    """Every unit plain `cargo test -p <crate>` runs: (key, kind, arg)."""
    crate, on, out = pkg["name"], default_features(pkg), []
    for t in sorted(pkg["targets"], key=lambda t: (t["kind"], t["name"])):
        if not set(t.get("required-features", [])) <= on:
            continue  # the default run skips these too
        kind = t["kind"][0]
        if kind in ("lib", "rlib", "cdylib", "staticlib", "dylib", "proc-macro"):
            if t.get("test", True):
                groups = LIB_GROUPS.get(crate)
                if groups:
                    out += [(g, "lib", lib_args(groups, g)) for g in groups]
                    out.append(("lib:rest", "lib-rest", tuple(s for f in groups.values() for s in f)))
                else:
                    out.append(("lib", "lib", None))
            if t.get("doctest", True):
                out.append(("doc", "doc", None))
        elif kind == "bin" and t.get("test", True):
            out.append((f"bin:{t['name']}", "bin", t["name"]))
        elif kind == "test" and t.get("test", True):
            solo = SOLO.get(crate, {}).get(t["name"])
            if solo:
                out.append((t["name"], "test-rest", (t["name"], *solo.values())))
                out += [(key, "solo", (t["name"], test)) for key, test in solo.items()]
            else:
                out.append((t["name"], "test", t["name"]))
        elif kind == "example":
            out.append(("examples", "examples", None))
    return list(dict.fromkeys(out))  # one examples unit however many examples


def tier_units(pkg, tier):
    """The units of one CI tier; the filtered unit runs the name filters of tests/<tier>.txt."""
    crate, all_units = pkg["name"], units(pkg)
    if tier == "all":
        return all_units
    if crate in ci_tiers.GENERATOR_CRATES:
        return all_units if tier == "generator" else []
    heavy = ci_tiers.HEAVY_UNITS.get(crate, set())
    if tier == "fast":
        return [u for u in all_units if u[0] not in heavy]
    out = [u for u in all_units if tier == "heavy" and u[0] in heavy]
    names = ci_tiers.filters(crate, tier)
    return out + ([("filtered", "filtered", tuple(names))] if names else [])


def members(src):
    """Module files of a `tests/<dir>/main.rs` binary; each must be declared there exactly once.
    A `#[path]` module is a shared helper from outside the directory: neither a member nor weighed."""
    if os.path.basename(src) != "main.rs":
        return None
    d = os.path.dirname(src)
    with open(src, encoding="utf-8") as f:
        mods = [m for p, m in re.findall(r"^(#\[path[^\n]*\n)?mod (\w+);", f.read(), re.M) if not p]
    files = sorted(x[:-3] for x in os.listdir(d) if x.endswith(".rs") and x != "main.rs")
    assert sorted(mods) == files, f"{src}: mod lines {sorted(mods)} differ from files {files}"
    return mods


def parts_of(minutes):
    return min(MAX_PARTS, math.ceil(minutes / SPLIT_MIN)) if minutes > SPLIT_MIN else 1


def base_key(key):
    """`lib:rest#2/4` -> `lib:rest`."""
    return key.partition("#")[0]


def assign(pkg, n, tier="all", split=False):
    """Shards of n: units largest first onto the least loaded shard. With split, a unit measured
    long is replaced by parts `key#i/p` of equal weight (units run whole otherwise)."""
    crate, w = pkg["name"], WEIGHTS.get(pkg["name"], {})
    default, measured = DEFAULT_MIN.get(crate, 1.0), timing(crate)
    groups = {t["name"]: m for t in pkg["targets"] if "test" in t["kind"]
              for m in [members(t["src_path"])] if m}
    def weight(key):
        key, _, part = key.partition("#")
        div = int(part.split("/")[1]) if part else 1
        if key in measured:
            return measured[key]["s"] / 60 / div
        if key in groups and key not in w:
            return sum(w.get(m, default) for m in groups[key]) / div
        return w.get(key, 10 if key == "filtered" else 0.2 if key in ("doc", "examples") or key.startswith("bin:") else default) / div
    todo = []
    for u in tier_units(pkg, tier):
        p = parts_of(weight(u[0])) if split and u[1] in SPLIT_KINDS and u[0] in measured else 1
        todo += [(f"{u[0]}#{i}/{p}", u[1], u[2]) for i in range(1, p + 1)] if p > 1 else [u]
    shards = [[] for _ in range(n)]
    load = [0.0] * n
    for u in sorted(todo, key=lambda u: (-weight(u[0]), u[0])):
        i = min(range(n), key=lambda j: (load[j], j))
        shards[i].append(u)
        load[i] += weight(u[0])
    return shards, load


def commands(crate, shard, build, tier="all"):
    base = ["cargo", "test", "-p", crate, "--locked", "--no-fail-fast"]
    cut = ci_tiers.skips(crate, tier)  # a fast run leaves out the tests of the other tiers
    cmds, targets, alone = [], [], []
    for _, kind, arg in shard:
        if kind == "lib":
            cmds.append(base + ["--lib"] + (["--", *arg, *cut] if arg else ["--", *cut] if cut else []))
        elif kind == "lib-rest":
            cmds.append(base + ["--lib", "--"] + [x for s in arg for x in ("--skip", s)] + cut)
        elif kind in ("test-rest", "solo"):
            cmds.append(base + ["--test", arg[0], "--", *solo_args(kind, arg), *cut])
            alone += ["--test", arg[0]] if arg[0] not in alone else []
        elif kind == "filtered":
            cmds.append(base + ["--tests", "--", *arg])
        elif kind == "doc":
            cmds.append(base + ["--doc"])
        elif kind == "examples":
            cmds.append(["cargo", "build", "-p", crate, "--locked", "--examples"])
        else:
            targets += [f"--{kind}", arg]
    if targets:
        cmds.append(base + targets + (["--", *cut] if cut else []))
    if build:
        libs = any(k in ("lib", "lib-rest") for _, k, _ in shard)
        tgt = ["--tests"] if any(k == "filtered" for _, k, _ in shard) else (["--lib"] if libs else []) + targets + alone
        cmds = [c for c in cmds if c[1] == "build"]
        if tgt:
            cmds.insert(0, ["cargo", "test", "-p", crate, "--locked", "--no-run"] + tgt)
    return cmds


def check(pkg, n):
    all_units = units(pkg)
    shards, load = assign(pkg, n)
    got = [u for s in shards for u in s]
    assert sorted(got) == sorted(all_units) and len(got) == len(set(got)), "shards differ from targets"
    cut, _ = assign(pkg, n, "all", split=True)
    cut = [u for s in cut for u in s]
    assert len(cut) == len(set(cut)), "a part runs twice"
    whole = {}
    for key, kind, arg in cut:
        whole.setdefault((base_key(key), kind, arg), []).append(key.partition("#")[2])
    for (key, kind, arg), ps in whole.items():
        want = [f"{i}/{len(ps)}" for i in range(1, len(ps) + 1)] if ps != [""] else [""]
        assert sorted(ps) == sorted(want), f"{key}: parts {ps}"
    assert sorted(whole) == sorted(all_units), "split shards differ from targets"
    groups = LIB_GROUPS.get(pkg["name"], {})
    rest = [u for u in all_units if u[1] == "lib-rest"]
    assert not groups or (len(rest) == 1 and sorted(rest[0][2]) == sorted(s for f in groups.values() for s in f))
    for i, s in enumerate(shards):
        print(f"shard {i + 1}/{n}: {load[i]:5.1f} min, {len(s)} units")


def main(argv):
    tier = "all"
    if "--tier" in argv:
        i = argv.index("--tier")
        tier = argv[i + 1] if i + 1 < len(argv) else ""
        argv = argv[:i] + argv[i + 2:]
        if tier not in ci_tiers.TIERS:
            sys.exit(f"ci_shard: bad tier {tier!r}")
    if len(argv) != 4 or argv[1] not in ("plan", "build", "run", "check"):
        sys.exit(__doc__)
    mode, crate, spec = argv[1:]
    pkg = metadata(crate)
    if mode == "check":
        check(pkg, int(spec))
        return 0
    k, n = (int(x) for x in spec.split("/"))
    if not 1 <= k <= n:
        sys.exit(f"ci_shard: bad shard {spec}")
    check(pkg, n)
    shards, load = assign(pkg, n, tier)
    shard = shards[k - 1]
    print(f"shard {k}/{n} of {crate}, about {load[k - 1]:.0f} min: " + " ".join(u[0] for u in shard))
    if mode == "plan":
        return 0
    unfinished, timing = known_tests.load(known_tests.UNFINISHED), known_tests.load(known_tests.TIMING)
    failed, tests = [], known_tests.Outcome()
    for cmd in commands(crate, shard, mode == "build", tier):
        if mode == "run" and cmd[1] == "test":
            tests.run(cmd)
            continue
        print("+ " + " ".join(cmd), flush=True)
        if subprocess.run(cmd).returncode != 0:
            failed.append(" ".join(cmd))
    for f in failed:
        print(f"FAILED: {f}")
    red = mode == "run" and known_tests.report(crate, tests, unfinished, timing)
    return 1 if failed or red else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
