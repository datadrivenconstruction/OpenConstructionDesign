# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The browser editor keeps running where a desktop call would stop it, warns before unsaved work is
left, and says so when it does stop. One line per check, exit 1 when one fails.

usage: python tools/web/stop_test.py PKG [--shots DIR] [--channel chrome]   (PKG has ddc_web_editor.js)
The page clock is pushed past the autosave interval, so nothing waits for minutes."""
import argparse
import functools
import http.server
import pathlib
import sys
import threading

from playwright.sync_api import sync_playwright

PAGE = b"""<!doctype html><meta charset=utf-8>
<style>html,body{margin:0;height:100%;overflow:hidden}canvas{display:block;width:100%;height:100%}</style>
<canvas id=ddc></canvas><script>
const real = performance.now.bind(performance); window.SHIFT = 0; performance.now = () => real() + window.SHIFT;
</script><script type=module>
import init, { WebEditor } from "/pkg/ddc_web_editor.js";
await init(); const ed = new WebEditor(); await ed.start("ddc", true, false); ed.set_view_only(false); ed.set_locale("en");
window.ED = ed;
</script>"""
NOTICE = "#ddc-editor-stopped"
MINUTES = 60_000


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript"}

    def translate_path(self, path):
        return super().translate_path(path.split("?")[0].removeprefix("/pkg"))

    def do_GET(self):
        if self.path != "/":
            return super().do_GET()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *a):
        pass


class Page:
    def __init__(self, browser, url):
        self.errs, self.asked = [], []
        self.g = browser.new_page(viewport={"width": 1400, "height": 900})
        self.g.on("pageerror", lambda e: self.errs.append(str(e)[:120]))
        self.g.on("console", lambda m: m.type == "error" and "panicked" in m.text and self.errs.append(m.text.split("\n\nStack")[0][:300]))
        self.g.on("dialog", lambda d: (self.asked.append(d.type), d.accept()))
        self.g.goto(url)
        self.started()

    def started(self):
        self.g.wait_for_function("window.ED && ED.first_frame_ms() > 0", timeout=180_000)
        self.g.wait_for_timeout(1000)

    def edit(self, n=1):
        """`n` wall moves; how many took."""
        return self.g.evaluate("""(n) => { let ok = 0; for (let k = 0; k < 40 * n && ok < n; k++) {
            ED.select_wall(k % 40); if (ED.move_selection(k % 2 ? 0.01 : -0.01, 0) === "") ok++; } return ok; }""", n)

    def later(self, ms):
        self.g.evaluate("(ms) => { window.SHIFT += ms }", ms)
        self.g.mouse.move(700, 500)
        self.g.wait_for_timeout(1500)

    def command(self, name):
        self.g.keyboard.press("Escape")
        self.g.mouse.move(700, 500)
        self.g.keyboard.press("Control+k")
        self.g.wait_for_timeout(800)
        self.g.keyboard.type(name, delay=20)
        self.g.wait_for_timeout(1200)
        self.g.keyboard.press("Enter")
        self.g.wait_for_timeout(2500)

    def alive(self):
        """The editor still takes an edit and draws."""
        try:
            return not self.errs and self.edit() == 1 and not self.g.locator(NOTICE).count()
        except Exception as e:  # "editor not started" after a stop
            self.errs.append(str(e)[:120])
            return False


def past_the_interval(p):
    took = p.edit(3)
    for _ in range(3):
        p.later(6 * MINUTES)
        p.edit()
    p.later(40 * MINUTES)
    return took == 3 and p.alive(), p.errs


def a_hundred_edits(p):
    took = p.edit(130)
    p.g.mouse.move(650, 450)
    p.g.wait_for_timeout(2500)
    return took == 130 and p.alive(), [took, *p.errs]


def an_edit_under_an_open_sheet(p):
    before = p.g.evaluate("ED.revision()")
    p.command("Plan sheets for all levels")
    made = p.g.evaluate("ED.revision()") > before
    for _ in range(3):
        p.edit()
        p.g.wait_for_timeout(1200)
    return made and p.alive(), [f"sheets made {made}", *p.errs]


def unsaved_work_asks_before_leaving(p):
    p.g.mouse.click(700, 860)  # browsers ask only after the person has touched the page
    p.edit()
    p.g.reload()
    p.started()
    return p.asked == ["beforeunload"] and p.alive(), [f"asked {p.asked}", *p.errs]


def a_stop_is_said(p):
    # a broken font stops the text layout; the page's own loader checks each file before this call
    p.edit()
    p.g.evaluate("ED.add_asset('fonts/NotoSansSC.ttf', new Uint8Array(100).fill(7)); ED.set_locale('zh')")
    p.g.wait_for_timeout(2500)
    panic, box = list(p.errs), p.g.locator(NOTICE)
    said = box.count() == 1 and box.get_attribute("lang") == "zh" and "编辑器已停止" in box.inner_text()
    if said:
        p.errs.clear()
        box.locator("button").click()
        p.g.wait_for_timeout(1500)
        p.started()
    return bool(panic) and said and p.alive(), [f"notice {said}", *(p.errs or panic[:1])]


def main():
    a = argparse.ArgumentParser()
    a.add_argument("pkg")
    a.add_argument("--shots")
    a.add_argument("--channel")
    a.add_argument("--browser", default="chromium", choices=("chromium", "firefox", "webkit"))
    o = a.parse_args()
    h = functools.partial(Handler, directory=str(pathlib.Path(o.pkg).resolve()))
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), h)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    bad = 0
    with sync_playwright() as pw:
        if o.browser == "chromium":
            b = pw.chromium.launch(channel=o.channel, args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
        elif o.browser == "firefox":
            b = pw.firefox.launch(headless=False, firefox_user_prefs={"webgl.force-enabled": True})
        else:
            b = pw.webkit.launch(headless=False)
        for check in (past_the_interval, a_hundred_edits, an_edit_under_an_open_sheet, unsaved_work_asks_before_leaving, a_stop_is_said):
            p = Page(b, f"http://127.0.0.1:{srv.server_address[1]}/")
            try:
                ok, say = check(p)
            except Exception as e:
                ok, say = False, [*p.errs, str(e)[:300]]
            if o.shots:
                pathlib.Path(o.shots).mkdir(parents=True, exist_ok=True)
                p.g.screenshot(path=f"{o.shots}/stop_{check.__name__}.png")
            bad += not ok
            print("PASS" if ok else "FAIL", check.__name__, say, flush=True)
            p.g.close()
        b.close()
    srv.shutdown()
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
