# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""keep_speed.py PKG MODEL: how long the page is held while a copy of a big model is kept; one JSON line"""
import json, re, sys, threading
from http.server import ThreadingHTTPServer
from pathlib import Path
from playwright.sync_api import sync_playwright
sys.argv, (pkg, model) = sys.argv[:1], (Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
sys.path.insert(0, "tools/web")
import stop_test as T
class H(T.Handler):
    def translate_path(s, p): return str(model) if p == "/m.ddc" else super().translate_path(p)
    def __init__(s, *a): super().__init__(*a, directory=str(pkg))
srv = ThreadingHTTPServer(("127.0.0.1", 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start()
def check(p): pass
check.script = """const F = window.F = [], P = window.P = [], raf = window.requestAnimationFrame.bind(window), now = performance.now.bind(performance);
window.requestAnimationFrame = (f) => raf((t) => { const a = now(); f(t); F.push([a, now() - a]); });
const put = IDBObjectStore.prototype.put; IDBObjectStore.prototype.put = function (v, k) { P.push([now(), v.byteLength || 0, String(k)]); return put.call(this, v, k); };"""
with sync_playwright() as pw:
    b = pw.chromium.launch(args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
    p = T.Page(b, f"http://127.0.0.1:{srv.server_address[1]}/", check); p.g.set_default_timeout(300000)
    p.g.evaluate("(async () => { ED.load_model(new Uint8Array(await (await fetch('/m.ddc')).arrayBuffer())); })()")
    p.g.wait_for_timeout(15000); rows = []
    cdp = p.g.context.new_cdp_session(p.g); cdp.send("Profiler.enable"); cdp.send("Profiler.setSamplingInterval", {"interval": 1000})
    for i in range(3):
        p.edit(); p.g.wait_for_timeout(1300); p.g.evaluate("window.F.length = 0; window.P.length = 0"); cdp.send("Profiler.start"); p.g.mouse.move(700 + i, 500); p.g.wait_for_timeout(4000)
        prof = cdp.send("Profiler.stop")["profile"]; nodes = {n["id"]: n for n in prof["nodes"]}; par = {c: n["id"] for n in prof["nodes"] for c in n.get("children", [])}
        t, kept, mark = prof["startTime"], [], None
        for sid, dt in zip(prof["samples"], prof["timeDeltas"]):
            t += dt; st = []; x = sid
            while x: st.append(nodes[x]["callFrame"]["functionName"]); x = par.get(x)
            if mark is None and any("with_file_bytes" in f or "web_keep" in f and "write" in f for f in st): mark = t
            kept.append((t, dt, st))
        for name, lo, hi in (("edit", None, 0), ("copy", 0, 150000), ("after", 150000, 1300000)):
            tot = {}
            for (t, dt, st) in kept:
                if not mark or (t < mark if lo == 0 else t >= mark if lo is None else not mark + lo <= t < mark + hi) or lo == 0 and t >= mark + hi: continue
                for f in {f[:150] for f in st}: tot[f] = tot.get(f, 0) + dt
            print("PROF", i, name, "mark", mark is not None, flush=True)
            for f, v in sorted(tot.items(), key=lambda x: -x[1])[:75]: print("PROF", round(v / 1000), f, flush=True)
        p.later(T.MINUTES)
    rows = []
    print("KEEP", json.dumps({"counts": json.loads(p.g.evaluate("ED.counts()")).get("wall"), "rows": rows, "errs": p.errs}), flush=True); b.close()
