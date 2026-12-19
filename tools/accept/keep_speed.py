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
    for i in range(6):
        # a copy goes 1.5 s after the edit: what is drawn from 1.2 s on is the copy and the plain page
        p.edit(); p.g.wait_for_timeout(1200); p.g.evaluate("window.F.length = 0; window.P.length = 0"); p.g.mouse.move(700 + i, 500); p.g.wait_for_timeout(6000)
        rows.append(p.g.evaluate("""() => ({ mb: Math.round(P.reduce((n, x) => n + x[1], 0) / 1048576), put_ms: P.length ? Math.round(P[P.length - 1][0] - P[0][0]) : 0, frames: F.length,
            longest: Math.round(Math.max(0, ...F.map((x) => x[1]))), sum: Math.round(F.reduce((n, x) => n + x[1], 0)), over50: F.filter((x) => x[1] > 50).map((x) => [P.length ? Math.round(x[0] - P[0][0]) : null, Math.round(x[1])]) })"""))
        p.later(T.MINUTES)
    print("KEEP", json.dumps({"counts": json.loads(p.g.evaluate("ED.counts()")).get("wall"), "rows": rows, "errs": p.errs}), flush=True); b.close()
