# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Probe, not for merge: click selection (release) and the Tree validation (debug), main against
this branch, the same main binary run twice per round for the noise level."""
import json, os, re, statistics as st, subprocess, sys

HERE = os.getcwd()
BASE = os.path.join(HERE, "..", "probe-base")
CLICK = '''
    if let Ok(n) = std::env::var("DDC_CLICK_ROUNDS") {
        let rounds: Vec<f64> = (0..n.parse::<usize>().unwrap())
            .map(|_| {
                let all: Vec<f64> = points
                    .iter()
                    .map(|p| {
                        ed.selection.clear();
                        let t = Instant::now();
                        ed.handle(Event::Click(*p));
                        ms(t)
                    })
                    .collect();
                median(all) * 1000.0
            })
            .collect();
        println!("CLICK {rounds:?}");
        std::process::exit(0);
    }
'''
TREE = '''
#[test]
fn probe_tree_time() {
    use ddc_geom::component::validate::{validate, Limits};
    let s = library_sources().into_iter().find(|s| s.lines().any(|l| l.trim() == "family Tree")).unwrap();
    let ms: Vec<f64> = (0..15)
        .map(|_| {
            let t = web_time::Instant::now();
            std::hint::black_box(validate(s, &Limits::default()));
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    println!("TREE {ms:?}");
}
'''


def patch(root):
    p = os.path.join(root, "crates/app/src/elem/scale_budget.rs")
    s = open(p, encoding="utf-8").read()
    mark = "    let click: Vec<f64> = points\n"
    assert s.count(mark) == 1
    open(p, "w", encoding="utf-8", newline="").write(s.replace(mark, CLICK + mark))
    p = os.path.join(root, "crates/model/src/ddcf_library_tests.rs")
    open(p, "a", encoding="utf-8", newline="").write(TREE)


def build(root, tag, crate, *extra):
    env = dict(os.environ, CARGO_TARGET_DIR=os.path.join(HERE, "target", "probe-" + tag))
    cmd = ["cargo", "test", "--locked", "-p", crate, "--lib", "--no-run", "--message-format=json-render-diagnostics", *extra]
    out = subprocess.run(cmd, cwd=root, env=env, stdout=subprocess.PIPE, check=True).stdout.decode("utf-8", "replace")
    exe = [json.loads(l).get("executable") for l in out.splitlines() if l.startswith("{") and '"compiler-artifact"' in l]
    return [e for e in exe if e][-1]


def run(exe, root, crate, name, key, **env):
    r = subprocess.run([exe, name, "--exact", "--include-ignored", "--nocapture", "--test-threads=1"],
                       cwd=os.path.join(root, "crates", crate), env=dict(os.environ, **env), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    t = r.stdout.decode("utf-8", "replace")
    m = re.search(key + r" (\[[^\]]*\])", t)
    if not m:
        print(t[-3000:]); sys.exit(f"no {key}")
    return json.loads(m[1])


def table(what, arms, rounds, one):
    got = {a: [] for a in arms}
    for k in range(rounds):
        order = list(arms) if k % 2 == 0 else list(arms)[::-1]
        for a in order:
            got[a].append(one(a))
    ref = st.median([x for r in got["main-1"] for x in r])
    for a in arms:
        per = [st.median(r) for r in got[a]]
        al = sorted(x for r in got[a] for x in r)
        print(f"PROBE {what} {a}: median {st.median(al):.2f} ({100 * (st.median(al) / ref - 1):+.1f} %) "
              f"p10 {al[len(al) // 10]:.2f} p90 {al[len(al) * 9 // 10]:.2f} max {al[-1]:.2f} n {len(al)} "
              f"process medians {[round(x, 2) for x in per]}", flush=True)


patch(HERE); patch(BASE)
OPT = ("--config", "profile.dev.package.libm.opt-level=3")
t = {"main-1": build(BASE, "dbg-main", "ddc-model"), "branch": build(HERE, "dbg-branch", "ddc-model"),
     "branch-libm-opt3": build(HERE, "dbg-branch-opt", "ddc-model", *OPT)}
t["main-2"] = t["main-1"]
root = lambda a: BASE if a.startswith("main") else HERE
table("tree_ms_debug", t, 6, lambda a: run(t[a], root(a), "model", "ddcf_library_tests::probe_tree_time", "TREE"))
c = {"main-1": build(BASE, "rel-main", "ddc-app", "--release"), "branch": build(HERE, "rel-branch", "ddc-app", "--release")}
c["main-2"] = c["main-1"]
table("click_us", c, 6, lambda a: run(c[a], root(a), "app", "elem::scale_budget::scale_budget_line", "CLICK", DDC_CLICK_ROUNDS="300", DDC_SCALE_N="100000"))
