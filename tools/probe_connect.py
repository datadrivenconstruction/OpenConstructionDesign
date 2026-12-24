"""Adds timings and counts around connect_members to one source tree, and times the H01/H11 tests
on v2.1.0 and on this branch in turns (probe branch only, never to be merged)."""
import os
import re
import subprocess
import sys
import time

V210 = "cc89bfbf6"
REPAIR = "93892346"


def sub(root, path, old, new):
    full = os.path.join(root, path)
    text = open(full, encoding="utf-8", newline="").read()
    if "\r\n" in text:
        old, new = old.replace("\n", "\r\n"), new.replace("\n", "\r\n")
    assert text.count(old) == 1, f"{root} {path}: {text.count(old)} x {old!r}"
    open(full, "w", encoding="utf-8", newline="").write(text.replace(old, new))


def patch(root):
    p = "crates/app/src/ai/tool_progress.rs"
    sub(root, p, "pub fn time_of(tool: &str) -> Duration {\n",
        "pub fn time_of(tool: &str) -> Duration {\n    // probe: the stop is off for this call\n"
        "    if tool == \"connect_members\" {\n        return Duration::from_secs(3600);\n    }\n")
    sub(root, p, "pub fn begin(slot: &Slot, tool: &str) -> Arc<Progress> {\n",
        "pub fn begin(slot: &Slot, tool: &str) -> Arc<Progress> {\n    if tool == \"connect_members\" {\n"
        "        ddc_model::perf::enable(true);\n        let _ = ddc_model::perf::take();\n    }\n")
    sub(root, p, "            let took = t0.elapsed();\n",
        "            let took = t0.elapsed();\n            if tool == \"connect_members\" {\n"
        "                eprintln!(\"PROBE connect_members {} ms, refused {refused}\", took.as_millis());\n"
        "                for x in ddc_model::perf::take() {\n"
        "                    eprintln!(\"PROBE phase {} {:.0} ms x{}\", x.name, x.ms, x.calls);\n"
        "                }\n                ddc_model::perf::enable(false);\n            }\n")
    p = "crates/app/tests/app_ai_b/e2e_ai_h01_tower.rs"
    sub(root, p, "const LONG: Duration = Duration::from_secs(1800);", "const LONG: Duration = Duration::from_secs(7200);")
    p = "crates/app/src/editor.rs"
    sub(root, p, "        self.reload_model()?;\n        self.scoped_key = scoped::key(self);\n        self.struct_reload();\n"
        "        self.big.plan_sync(&self.model, self.level);\n",
        "        let s = ddc_model::perf::span(\"reload.model\");\n        self.reload_model()?;\n"
        "        self.scoped_key = scoped::key(self);\n        drop(s);\n"
        "        let s = ddc_model::perf::span(\"reload.struct\");\n        self.struct_reload();\n        drop(s);\n"
        "        let s = ddc_model::perf::span(\"reload.plan_sync\");\n"
        "        self.big.plan_sync(&self.model, self.level);\n        drop(s);\n")
    p = "crates/app/src/editor/structx.rs"
    sub(root, p, "        let core = crate::tools::core_footprints(m, level);\n        let own = m.struct_footprints(level).unwrap_or_default();\n",
        "        let s = ddc_model::perf::span(\"fp.core\");\n        let core = crate::tools::core_footprints(m, level);\n        drop(s);\n"
        "        let s = ddc_model::perf::span(\"fp.struct\");\n        let own = m.struct_footprints(level).unwrap_or_default();\n        drop(s);\n")
    sub(root, p, "        for (key, rings) in crate::elem::fitting::footprints(m, level) {\n",
        "        let s_rest = ddc_model::perf::span(\"fp.fitting_hosted\");\n"
        "        for (key, rings) in crate::elem::fitting::footprints(m, level) {\n")
    sub(root, p, "        // a solid is picked in plan by the hull of its body\n        for (id, _) in m.solids(Some(level)).unwrap_or_default() {\n"
        "            let Ok(mesh) = m.solid_mesh(id) else { continue };\n",
        "        drop(s_rest);\n        let s = ddc_model::perf::span(\"fp.solids\");\n        let (mut bodies, mut tris) = (0usize, 0usize);\n"
        "        // a solid is picked in plan by the hull of its body\n        for (id, _) in m.solids(Some(level)).unwrap_or_default() {\n"
        "            let Ok(mesh) = m.solid_mesh(id) else { continue };\n"
        "            bodies += 1;\n            tris += mesh.triangles.len();\n")
    sub(root, p, "        // terrains belong to the site: one outline on every level\n",
        "        drop(s);\n        eprintln!(\"PROBE fp level {level} solids {bodies} triangles {tris}\");\n"
        "        // terrains belong to the site: one outline on every level\n")
    p = "crates/model/src/steel_conn.rs"
    sub(root, p, "    CHECKED.with(|c| c.borrow_mut().clear());\n    Ok(inv)\n",
        "    CHECKED.with(|c| c.borrow_mut().clear());\n"
        "    let n = |q: &str| db.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap_or(-1);\n"
        "    eprintln!(\n        \"PROBE sync conns {} parts {} solids {} def bytes {}\",\n"
        "        n(\"SELECT count(*) FROM steel_conn\"),\n        n(\"SELECT count(*) FROM steel_conn_part\"),\n"
        "        n(\"SELECT count(*) FROM solid\"),\n        n(\"SELECT coalesce(sum(length(def)),0) FROM solid\")\n    );\n    Ok(inv)\n")
    sub(root, p, "    pub fn add_steel_conns(&mut self, ss: &[SteelConnSpec]) -> Result<Vec<i64>, Error> {\n",
        "    pub fn add_steel_conns(&mut self, ss: &[SteelConnSpec]) -> Result<Vec<i64>, Error> {\n"
        "        let _all = crate::perf::span(\"add_steel_conns\");\n        eprintln!(\"PROBE add_steel_conns {} specs\", ss.len());\n")
    sub(root, p, "        level: Option<i64>,\n    ) -> Result<Vec<SteelConnSpec>, Error> {\n",
        "        level: Option<i64>,\n    ) -> Result<Vec<SteelConnSpec>, Error> {\n"
        "        let _s = crate::perf::span(\"conn.candidates\");\n")
    p = "crates/app/src/ai/tools_write.rs"
    old = "    Ok(read_back(c, o.finish().into(), &json!({\"cat\": \"steel_conn\", \"items\": asked}), slot0..slot0 + n))\n"
    sub(root, p, old, "    let _s = ddc_model::perf::span(\"ai.readback\");\n" + old)
    p = "crates/model/src/regen.rs"
    sub(root, p, "            drop(plan_s);\n",
        "            drop(plan_s);\n            if let Some(rows) = crate::changes::dirty_after(tracker, since, covered) {\n"
        "                let mut by: Vec<(usize, &String)> = rows.iter().map(|(t, ids)| (ids.len(), t)).collect();\n"
        "                by.sort_by(|a, b| b.cmp(a));\n                let all: usize = by.iter().map(|x| x.0).sum();\n"
        "                by.truncate(8);\n                eprintln!(\"PROBE settle dirty {all} full {} {by:?}\", plan.is_none());\n"
        "            } else {\n                eprintln!(\"PROBE settle dirty unknown full {}\", plan.is_none());\n            }\n")


def table(label, out):
    """Total of the call and what no named phase covers, at each level of nesting."""
    total = re.findall(rb"PROBE connect_members (\d+) ms", out)
    writes = [w.decode() for w in re.findall(rb"apply timing: write (\d+) ms", out)]
    applied = f"{label} apply timing write ms: {' '.join(writes) or 'none'}"
    if not total:
        return [f"{label} no connect_members line", applied]
    ph = {n.decode(): int(v) for n, v in re.findall(rb"PROBE phase (\S+) (\d+) ms", out)}
    rows = [f"{label} total {total[0].decode()} ms", applied]
    for name, whole, parts in [
        ("call", int(total[0]), ["conn.candidates", "draft.compile", "ai.readback"]),
        ("draft.compile", ph.get("draft.compile", 0), ["add_steel_conns", "model.settle_derived", "draft.reload"]),
        ("settle", ph.get("model.settle_derived", 0), ["regen.plan", "regen.full", "regen.partial"]),
        ("draft.reload", ph.get("draft.reload", 0), ["reload.model", "reload.struct", "reload.plan_sync"]),
    ]:
        shown = " ".join(f"{x}={ph.get(x, 0)}" for x in parts)
        rows.append(f"{label} {name} {whole}: {shown} remainder={whole - sum(ph.get(x, 0) for x in parts)}")
    return rows


def run():
    subprocess.run(["git", "fetch", "origin", V210], check=False)
    subprocess.run(["git", "worktree", "add", "-f", "--detach", "../probe-base", V210], check=True)
    patch("../probe-base")
    subprocess.run(["git", "fetch", "origin", "fix/red211-conn-rows"], check=False)
    subprocess.run(["git", "worktree", "add", "-f", "--detach", "../probe-fix", REPAIR], check=True)
    patch("../probe-fix")
    patch(".")
    sides = [("v2.1.0", "../probe-base", dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-target"))),
             ("cand7", ".", dict(os.environ)),
             ("repair", "../probe-fix", dict(os.environ, CARGO_TARGET_DIR=os.path.abspath("../probe-target-fix")))]
    base = ["cargo", "test", "-p", "ddc-app", "--locked", "--no-fail-fast", "--test", "app_ai_b"]
    tests = [("H11", "e2e_ai_h01_tower::h11_russian_tower_through_the_tools_meets_every_oracle"),
             ("H01", "e2e_ai_h01_tower::h01_tower_through_the_tools_meets_every_oracle")]
    log = open("check.log", "ab")

    def say(text):
        print(text, flush=True)
        log.write((text + "\n").encode())
        log.flush()

    for name, cwd, env in sides:
        rc = subprocess.run(base + ["--no-run"], cwd=cwd, env=env).returncode
        say(f"PROBE built {name} exit {rc}")
    tables = []
    for round_ in (1, 2):
        for label, test in tests:
            for name, cwd, env in sides:
                began = time.time()
                p = subprocess.run(base + ["--", "--nocapture", "--exact", test], cwd=cwd, env=env,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                log.write(p.stdout)
                say(f"PROBE run {label} {round_} {name} exit {p.returncode} total {time.time() - began:.0f} s")
                for line in re.findall(rb"PROBE (?:connect|phase|sync|settle|fp|add_steel)[^\r\n]*", p.stdout):
                    say(f"PROBE {label} {round_} {name} | " + line.decode(errors="replace")[6:300])
                for row in table(f"{label} {round_} {name}", p.stdout):
                    tables.append("PROBE table " + row)
                    say(tables[-1])
    for row in tables:
        say(row)
    return 1


if __name__ == "__main__":
    sys.exit(patch(sys.argv[1]) if len(sys.argv) > 1 else run())
