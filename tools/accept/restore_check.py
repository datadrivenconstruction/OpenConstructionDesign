# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Work of a person is offered back after a reload: py -3 restore_check.py BUNDLE_DIR [SHOTS_DIR] [minutes to push the clock]
The host refuses every save, so only the copy in the browser's storage is left."""
import sys, tempfile, threading, time
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "web"))
from serve import serve
from playwright.sync_api import sync_playwright
SHOTS = Path(sys.argv[2]) if len(sys.argv) > 2 else HERE / "shots"
SHOTS.mkdir(parents=True, exist_ok=True)
LATER = float(sys.argv[3]) if len(sys.argv) > 3 else 6
srv, port = serve(Path(sys.argv[1]), Path(tempfile.mkdtemp()) / "store")
threading.Thread(target=srv.serve_forever, daemon=True).start()
with sync_playwright() as p:
    b = p.chromium.launch(channel="chrome", args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
    g = b.new_context(viewport={"width": 1600, "height": 1000}).new_page()
    errs = []
    g.on("pageerror", lambda e: errs.append(str(e)[:200]))
    g.add_init_script("const r=performance.now.bind(performance);window.SHIFT=0;performance.now=()=>r()+window.SHIFT")
    g.route("**/draft", lambda r: r.fulfill(status=500))
    walls = lambda: g.evaluate("JSON.parse(T.ed.counts()).wall")

    def load():
        g.goto(f"http://127.0.0.1:{port}/host.html")
        g.wait_for_function("window.T && (T.ready || T.error)", timeout=180000)
        time.sleep(5)

    def click(x, y):
        g.mouse.move(x, y); time.sleep(.3); g.mouse.down(); time.sleep(.12); g.mouse.up(); time.sleep(.7)

    load()
    click(808, 551); click(570, 753); g.mouse.move(800, 753); click(970, 753)
    g.keyboard.press("Escape"); g.keyboard.press("Escape"); time.sleep(6)
    drawn = walls()
    g.evaluate("(m) => { window.SHIFT += m * 60000 }", LATER); g.mouse.move(700, 600); time.sleep(3)
    try:
        still = walls()
    except Exception as e:
        still = str(e)[:80]
    load()
    empty, box = walls(), g.locator("[data-act=restore]")
    g.screenshot(path=str(SHOTS / "restore_offer.png"))
    offered = box.count() == 1
    if offered:
        box.click(); time.sleep(4)
    back = walls()
    g.screenshot(path=str(SHOTS / "restore_done.png"))
    ok = (drawn, still, empty, offered, back) == (1, 1, 0, True, 1) and not errs
    print("PASS" if ok else "FAIL", f"drawn {drawn}, after {LATER:g} min {still}, after reload {empty}, offered {offered}, restored {back}, errors {errs}")
    b.close()
sys.exit(0 if ok else 1)
