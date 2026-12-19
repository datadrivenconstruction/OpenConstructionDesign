# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""norms_speed.py PKG NAME: what one drawn frame of the open sample costs; one JSON line"""
import json, statistics as S, sys, threading
from http.server import ThreadingHTTPServer
from pathlib import Path
from playwright.sync_api import sync_playwright
sys.argv, (pkg, name) = sys.argv[:1], (Path(sys.argv[1]).resolve(), sys.argv[2])
sys.path.insert(0, "tools/web")
import stop_test as T
class H(T.Handler):
    def __init__(s, *a): super().__init__(*a, directory=str(pkg))
srv = ThreadingHTTPServer(("127.0.0.1", 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start()
def check(p): pass
check.script = """const F = window.F = [], raf = window.requestAnimationFrame.bind(window), now = performance.now.bind(performance);
window.requestAnimationFrame = (f) => raf((t) => { const a = now(); f(t); F.push(now() - a); });"""
with sync_playwright() as pw:
    b = pw.chromium.launch(args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
    p = T.Page(b, f"http://127.0.0.1:{srv.server_address[1]}/", check); p.g.set_default_timeout(300000)
    p.g.wait_for_timeout(8000)
    cdp = p.g.context.new_cdp_session(p.g); cdp.send("Profiler.enable"); cdp.send("Profiler.setSamplingInterval", {"interval": 1000})
    def moves(n):
        p.g.evaluate("window.F.length = 0")
        for i in range(n): p.g.mouse.move(500 + 7 * (i % 40), 400 + 3 * (i % 30)); p.g.wait_for_timeout(120)
        return [x for x in p.g.evaluate("window.F") if x > 4]
    plain = moves(80)
    cdp.send("Profiler.start"); seen = moves(80); prof = cdp.send("Profiler.stop")["profile"]
    nodes = {n["id"]: n for n in prof["nodes"]}; par = {c: n["id"] for n in prof["nodes"] for c in n.get("children", [])}; tot = {}
    for sid, dt in zip(prof["samples"], prof["timeDeltas"]):
        x, st = sid, set()
        while x: st.add(nodes[x]["callFrame"]["functionName"]); x = par.get(x)
        for k in ("PanelUi as core::default::Default", "PackSet::embedded", "EditorApp::ui::", "markers_in"):
            if any(k in f for f in st): tot[k] = tot.get(k, 0) + dt
    n = max(1, len(seen))
    print("NORMS", json.dumps({"build": name, "frames": len(plain), "median_ms": round(S.median(plain or [0]), 1), "mean_ms": round(S.mean(plain or [0]), 1),
        "profiled_frames": n, "per_frame_ms": {k: round(v / 1000 / n, 2) for k, v in tot.items()}, "errs": p.errs}), flush=True); b.close()
