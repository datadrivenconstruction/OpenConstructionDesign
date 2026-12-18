#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""py -3 test_site.py BUILD_DIR SHOTS_DIR : serve BUILD_DIR as the site root (/app/...), drive /app/?demo=1 in headless Chrome."""
import json, sys, threading, time, mimetypes, hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from functools import partial
from pathlib import Path
from playwright.sync_api import sync_playwright
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT, SHOTS = Path(sys.argv[1]).resolve(), Path(sys.argv[2]); SHOTS.mkdir(parents=True, exist_ok=True)
SUB = sys.argv[3] if len(sys.argv) > 3 else "app"   # folder name under the root that the page is served from
bad = 0
def rec(c, ok, ev):
    global bad; bad += ok is False
    print({True: "PASS", False: "FAIL", None: "INFO"}[ok], c, "|", str(ev)[:400], flush=True)
class H(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript", ".json": "application/json"}
    def end_headers(self): self.send_header("Cache-Control", "no-store"); super().end_headers()
    def log_message(self, *a): pass
srv = ThreadingHTTPServer(("127.0.0.1", 0), partial(H, directory=str(ROOT))); port = srv.server_address[1]
threading.Thread(target=srv.serve_forever, daemon=True).start()
base = f"http://127.0.0.1:{port}"
with sync_playwright() as p:
    c = p.chromium.launch(channel="chrome", headless=True, args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist", "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"]).new_context(viewport={"width": 1600, "height": 1000})
    g = c.new_page(); errs, outside, urls, fails = [], [], [], []
    g.on("console", lambda m: m.type == "error" and "favicon" not in str(m.location) and not str(m.location).endswith("favicon.ico") and errs.append(m.text[:200]))
    g.on("pageerror", lambda e: errs.append("pageerror " + str(e)[:200]))
    g.on("request", lambda r: (urls.append(r.url), not r.url.startswith((base + "/", "data:", "blob:")) and outside.append(r.url)))
    g.on("requestfailed", lambda r: fails.append(r.url))
    ev = g.evaluate
    t0 = time.time()
    g.goto(f"{base}/{SUB}/?demo=1&project=samples/housing.ddc")
    widths = []
    for _ in range(600):
        w = ev("(()=>{const i=document.querySelector('#bar i');return i?i.style.width:'gone'})()")
        if not widths or widths[-1] != w: widths.append(w)
        if ev("!!(window.ddc&&window.ddc.started)") or "could not start" in ev("document.getElementById('msg')?.textContent||''"): break
        time.sleep(.5)
    ok = ev("!!(window.ddc&&window.ddc.started)")
    rec("page loads and the editor starts", ok, f"{time.time()-t0:.0f} s; bar widths seen {widths[:12]}; msg {ev('document.getElementById(\"msg\")?.textContent||\"\"')[:80]}")
    rec("loading progress moves", len([w for w in widths if w not in ('0px', '', 'gone')]) >= 2, widths[:12])
    time.sleep(8); g.screenshot(path=str(SHOTS / "01_loaded.png"))
    cnt = json.loads(ev("window.ddc.ed.counts()")); rec("sample opens", cnt.get("wall", 0) > 0, cnt)
    rec("view-only on a wide desktop is off", ev("window.ddc.ed.view_only()") is False, ev("window.ddc.ed.view_only()"))
    cv = ev("(()=>{const r=document.getElementById('ddc').getBoundingClientRect();return [r.width,r.height]})()")
    g.mouse.move(800, 600); time.sleep(1.5); g.screenshot(path=str(SHOTS / "01b_pointer_moved.png"))
    man = json.load(open(ROOT / SUB / "editor" / "manifest.json"))["version"]; ver = ev("fetch(location.href).then(r=>r.text()).then(t=>/const V = \"([^\"]+)\"/.exec(t)[1])")
    rec("page version pin equals bundle version", man == ver, f"manifest {man}, page {ver}")
    rec("language stays English", ev("document.documentElement.lang") == "en", "see picture 01")
    def pic(n): g.screenshot(path=str(SHOTS / f"{n}.png")); return (SHOTS / f"{n}.png").read_bytes()
    def click(x, y): g.mouse.move(x, y); time.sleep(.3); g.mouse.down(); time.sleep(.12); g.mouse.up(); time.sleep(.8)
    walls = lambda: json.loads(ev("window.ddc.ed.counts()"))["wall"]
    w0 = walls()
    click(42, 95); click(740, 300); g.mouse.move(820, 300); time.sleep(.5); click(900, 300)
    g.keyboard.press("Escape"); time.sleep(.4); g.keyboard.press("Escape"); time.sleep(.6)
    w1 = walls(); pic("04_wall_drawn")
    rec("draw a wall", w1 == w0 + 1, f"walls {w0} -> {w1}")
    g.keyboard.press("Control+z"); time.sleep(1.5); w2 = walls(); pic("05_undone")
    rec("undo the wall", w2 == w0, f"walls {w2}")
    g.keyboard.press("Control+y"); time.sleep(1.5); rec("redo the wall", walls() == w1, f"walls {walls()}")
    g.keyboard.press("Control+z"); time.sleep(1.0)
    click(714, 226); time.sleep(10)
    a = pic("06_3d_before_orbit")
    g.mouse.move(700, 650); g.mouse.down()
    for i in range(25): g.mouse.move(700 + i * 12, 650 - i * 3); time.sleep(.05)
    g.mouse.up(); time.sleep(3)
    b = pic("07_3d_after_orbit")
    rec("orbit changes the 3D view", hashlib.md5(a).digest() != hashlib.md5(b).digest(), "pictures 06 vs 07")
    json.dump({"cv": cv}, open(SHOTS / "meta.json", "w"))
    rec("no console errors", not errs, errs[:5])
    rec("no request to other hosts", not outside, outside[:3] or "none")
    rec("no failed request", not fails, fails[:5])
    rec("requests", None, sorted({u.replace(base, "") for u in urls}))
    c.close()
srv.shutdown(); sys.exit(1 if bad else 0)
