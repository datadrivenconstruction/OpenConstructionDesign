# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Repeat one timed test alone and among its CI shard neighbours; stop each pass at its result."""
import glob, json, os, subprocess, sys, tempfile, time

sys.path.insert(0, "tools")
import ci_shard

which = sys.argv[1]
NAME, UNIT = {
    "lens": ("edit3d::measure_saved::tests::lens_budget_10k_walls", "lib:rest"),
    "xlsx": ("shell::xlsx_win::tests::reload_runs_on_the_worker_and_applies_once", "lib:shell"),
}[which]
pkg = ci_shard.metadata("ddc-app")
unit = next(u for u in ci_shard.tier_units(pkg, "fast") if u[0] == UNIT)
args = ci_shard.commands("ddc-app", [unit], False, "fast")[0]
args = args[args.index("--") + 1:]
out = subprocess.run(["cargo", "test", "-p", "ddc-app", "--locked", "--lib", "--no-run", "--message-format=json"],
                     stdout=subprocess.PIPE, check=True).stdout.decode()
exe = [json.loads(l).get("executable") for l in out.splitlines() if l.startswith("{")]
exe = [e for e in exe if e][-1]
env = dict(os.environ, CARGO_MANIFEST_DIR=os.path.abspath("crates/app"))
start, slow = time.time(), 0


def one(tag, argv):
    log = os.path.join(tempfile.gettempdir(), "rep.log")
    if os.path.exists(log):
        os.remove(log)
    so = open("pass.txt", "w+", encoding="utf-8", errors="replace")
    p = subprocess.Popen([exe, *argv], cwd="crates/app", env=dict(env, REP_LOG=log), stdout=so, stderr=so)
    t0 = time.time()
    verdict = "none"
    while time.time() - t0 < 600:
        done = p.poll() is not None
        text = open("pass.txt", encoding="utf-8", errors="replace").read()
        line = [l for l in text.splitlines() if NAME + " ... " in l and l.rstrip().endswith(("ok", "FAILED"))]
        if line:
            verdict = line[0].split()[-1]
            break
        if done:
            break
        time.sleep(0.3)
    p.kill()
    p.wait()
    so.close()
    rows = open(log).read().splitlines() if os.path.exists(log) else []
    for r in rows:
        print(f"ROW {tag} {r}")
    print(f"PASS {tag} verdict={verdict} after={time.time() - t0:.0f}s rows={len(rows)}", flush=True)


for i in range(30):
    one(f"alone{i}", [NAME, "--exact"])
for i in range(20):
    if time.time() - start > 70 * 60:
        print(f"STOPPED at shard pass {i}: out of time")
        break
    one(f"shard{i}", args)
