# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Files, languages and printing in the browser editor, on the site page (site.html): save, reload and
open give the same model; a drawing and a model file come in by dialog and by drop; the chosen
language is loaded; a sheet set is printed. One line per check, exit 1 when one fails.

usage: python tools/web/files_test.py PKG [--shots DIR] [--channel chrome] [--only NAME] [--angle d3d11]
(PKG has ddc_web_editor.js)"""
import argparse
import base64
import functools
import http.server
import pathlib
import re
import sqlite3
import sys
import tempfile
import threading
import time

from playwright.sync_api import sync_playwright

HERE = pathlib.Path(__file__).resolve().parent
TMP = pathlib.Path(tempfile.mkdtemp(prefix="ddc_web_files_"))
SEEN = []

DXF = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n" + "".join(
    f"0\nLINE\n8\nA-WALL\n10\n{a}\n20\n{b}\n30\n0\n11\n{c}\n21\n{d}\n31\n0\n"
    for a, b, c, d in [(0, 0, 9000, 0), (9000, 0, 9000, 6000), (9000, 6000, 0, 6000), (0, 6000, 0, 0)]) + "0\nENDSEC\n0\nEOF\n"

# a browser with the File System Access API, without its dialog: what is written lands in window.DISK
DISK = """window.DISK = { asked: 0, writes: [] };
window.showSaveFilePicker = async (o) => { DISK.asked++; DISK.name = o.suggestedName; return { name: "Picked.ddc",
  createWritable: async () => ({ write: async (b) => { DISK.part = b.length }, close: async () => { DISK.writes.push(DISK.part) } }) } };"""
NO_DISK = "delete window.showSaveFilePicker; delete Window.prototype.showSaveFilePicker;"


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript"}

    def translate_path(self, path):
        return super().translate_path(path.split("?")[0].removeprefix("/app/editor"))

    def do_GET(self):
        SEEN.append(self.path.split("?")[0])
        if self.path.split("?")[0] != "/app/":
            return super().do_GET()
        page = (HERE / "site.html").read_text(encoding="utf-8").replace("__VERSION__", "test").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(page)

    def log_message(self, *a):
        pass


def rows(data):
    """The element rows of a project file, whatever its ids of the day are."""
    f = TMP / f"{time.time_ns()}.ddc"
    f.write_bytes(data)
    db = sqlite3.connect(f)
    try:
        return {t: db.execute(f"SELECT count(*) FROM {t}").fetchone()[0] for t in ("wall", "level", "opening")}, \
            sorted(db.execute("SELECT ax, ay, bx, by FROM wall").fetchall())
    finally:
        db.close()


class Page:
    def __init__(self, browser, url, shots, init=NO_DISK):
        self.errs, self.url, self.shots = [], url, shots
        self.ctx = browser.new_context(viewport={"width": 1440, "height": 900}, accept_downloads=True)
        self.ctx.add_init_script(init)
        self.g = self.ctx.new_page()
        self.g.on("pageerror", lambda e: self.errs.append(str(e)[:200]))
        self.g.on("console", lambda m: m.type == "error" and "panicked" in m.text and self.errs.append(m.text.split("\n\nStack")[0][:300]))
        self.g.on("dialog", lambda d: d.accept())
        self.open("?new")

    def open(self, query):
        self.g.goto(self.url + query)
        self.g.wait_for_function("window.ddc?.started && ddc.ed.first_frame_ms() > 0", timeout=240_000)
        self.g.evaluate("window.ED = ddc.ed")
        self.g.wait_for_timeout(1500)

    def command(self, name, wait=2500):
        self.g.keyboard.press("Escape")
        self.g.mouse.move(720, 500)
        self.g.keyboard.press("Control+k")
        self.g.wait_for_timeout(800)
        self.g.keyboard.type(name, delay=20)
        self.g.wait_for_timeout(1200)
        self.g.keyboard.press("Enter")
        self.g.wait_for_timeout(wait)

    def key(self, keys):
        self.g.mouse.move(720, 500)
        self.g.keyboard.press(keys)

    def model(self):
        data = self.g.evaluate("""() => { const b = ED.save_model(); let s = ""; for (let i = 0; i < b.length; i += 32768)
            s += String.fromCharCode(...b.subarray(i, i + 32768)); return btoa(s); }""")
        return rows(base64.b64decode(data))

    def draw(self):
        """A house outline, drawn with the mouse."""
        self.g.keyboard.press("Escape")
        self.g.mouse.click(42, 98)  # Wall on the ribbon
        self.g.wait_for_timeout(1000)
        for x, y in [(560, 560), (980, 560), (980, 760), (560, 760), (560, 560)]:
            self.g.mouse.move(x - 8, y - 8)
            self.g.mouse.move(x, y, steps=4)
            self.g.wait_for_timeout(250)
            self.g.mouse.click(x, y)
            self.g.wait_for_timeout(350)
        self.g.keyboard.press("Escape")
        self.g.keyboard.press("Escape")
        self.g.wait_for_timeout(800)
        walls = self.model()[0]["wall"]
        self.shot("drawn")
        assert walls >= 3, f"{walls} walls drawn"

    def move(self):
        return self.g.evaluate("ED.select_wall(0); ED.move_selection(0.5, 0)") == ""

    def until(self, ok, seconds=90):
        end = time.time() + seconds
        while time.time() < end:
            if ok():
                return True
            self.g.wait_for_timeout(500)
        return False

    def shot(self, name):
        if self.shots:
            self.g.screenshot(path=str(self.shots / f"{name}.png"))


def saved_reloaded_and_opened_the_same(p):
    p.draw()
    moved = p.move()
    before = p.model()
    with p.g.expect_download(timeout=60_000) as d:
        p.key("Control+s")
    file = TMP / d.value.suggested_filename
    d.value.save_as(file)
    p.g.wait_for_timeout(1500)
    p.shot("save")
    same_file = rows(file.read_bytes()) == before
    p.open("?new")
    empty = p.model()[0]["wall"] == 0
    with p.g.expect_file_chooser(timeout=20_000) as c:
        p.key("Control+o")
    c.value.set_files(file)
    back = p.until(lambda: p.model() == before)
    p.g.wait_for_timeout(1500)
    p.shot("open")
    return all([moved, same_file, empty, back]), [file.name, f"moved {moved} file {same_file} empty {empty} back {back}", before[0]]


def the_picked_file_is_written_again(p):
    p.draw()
    p.key("Control+s")
    first = p.until(lambda: len(p.g.evaluate("DISK.writes")) == 1, 30)
    p.move()
    p.key("Control+s")
    again = p.until(lambda: len(p.g.evaluate("DISK.writes")) == 2, 30)
    disk = p.g.evaluate("DISK")
    p.shot("save_picked")
    return first and again and disk["asked"] == 1 and min(disk["writes"]) > 10_000, [disk]


def drop(p, name, text):
    p.g.evaluate("""([name, text]) => { const c = document.getElementById("ddc"), d = new DataTransfer();
        d.items.add(new File([text], name)); const at = { dataTransfer: d, bubbles: true, cancelable: true, clientX: 700, clientY: 450 };
        for (const t of ["dragenter", "dragover", "drop"]) c.dispatchEvent(new DragEvent(t, at)); }""", [name, text])


def a_model_file_comes_in(p):
    p.draw()
    walls = p.model()[0]["wall"]
    with p.g.expect_download(timeout=120_000) as d:
        p.command("Export IFC", 500)
    ifc = TMP / "house.ifc"
    d.value.save_as(ifc)
    p.open("?new")
    p.g.mouse.click(894, 487)  # Discard: the drawn walls were kept, the next page offers them
    p.g.wait_for_timeout(1500)
    with p.g.expect_file_chooser(timeout=20_000) as c:
        p.key("Control+o")
    c.value.set_files(ifc)
    p.g.wait_for_timeout(700)
    p.shot("ifc_reading")
    chosen = p.until(lambda: p.model()[0]["wall"] > 0)
    got = p.model()[0]["wall"]
    p.g.wait_for_timeout(2000)
    p.shot("ifc_open")
    p.open("?new")
    drop(p, "house.ifc", ifc.read_text(encoding="utf-8"))
    dropped = p.until(lambda: p.model()[0]["wall"] > 0) and p.model()[0]["wall"] == got
    p.shot("ifc_drop")
    return chosen and dropped, [f"{walls} walls out, {got} in, dropped {dropped}"]


def a_drawing_comes_in(p):
    drop(p, "plan.dxf", DXF)
    p.g.wait_for_timeout(5000)
    p.shot("dxf")
    p.g.mouse.click(910, 684)  # Place in the form the drop opened
    p.g.wait_for_timeout(3000)
    p.shot("dxf_placed")
    with p.g.expect_download(timeout=60_000) as d:
        p.key("Control+s")
    file = TMP / "with_drawing.ddc"
    d.value.save_as(file)
    db = sqlite3.connect(file)
    kept = db.execute("SELECT count(*) FROM underlay").fetchone()[0]
    db.close()
    return kept == 1, [f"{kept} drawing in the saved project"]


def only_the_chosen_language_is_loaded(p):
    got = {}
    for code in ["de", "ar", "he", "ja", "zh", "ko", "th", "hi"]:
        SEEN.clear()
        p.g.evaluate("(c) => ED.set_locale(c)", code)
        p.g.wait_for_timeout(3500)
        p.shot(f"lang_{code}")
        got[code] = sorted({m[1] for s in SEEN if (m := re.search(r"/((?:i18n|help|fonts)/[^/]+)$", s))})
    texts = all([f"i18n/{c}.json" in v and sum(x.startswith("i18n/") for x in v) == 1 for c, v in got.items()])
    fonts = all(any(x.startswith("fonts/") for x in v) for c, v in got.items() if c != "de") and not any(x.startswith("fonts/") for x in got["de"])
    p.g.evaluate("ED.set_locale('de')")
    p.open("?new")
    kept = p.g.evaluate("ED.locale()") == "de"
    return texts and fonts and kept, [got, f"kept {kept}"]


def sheets_print_to_a_pdf(p):
    p.draw()
    p.command("Plan sheets for all levels")
    p.command("Export sheets to PDF")
    p.g.wait_for_timeout(3000)
    p.shot("print")
    with p.g.expect_download(timeout=120_000) as d:
        p.g.mouse.click(578, 576)  # Save 1 sheet
    file = TMP / d.value.suggested_filename
    d.value.save_as(file)
    p.g.wait_for_timeout(1500)
    p.shot("printed")
    data = file.read_bytes()
    return data.startswith(b"%PDF") and len(data) > 5000, [file.name, f"{len(data)} bytes"]


def realistic_does_not_hold_the_page(p):
    p.draw()
    p.command("3D view", 15_000)
    p.g.evaluate("""() => { let last = performance.now(); window.GAP = 0;
        const on = () => { const t = performance.now(); GAP = Math.max(GAP, t - last); last = t; requestAnimationFrame(on); };
        requestAnimationFrame(on); }""")
    # no picture while the programs are linked: taking one waits for them
    p.command("Realistic", 30_000)
    gap = p.g.evaluate("GAP")
    p.shot("realistic")
    return gap < 3000, [f"longest standstill {gap / 1000:.1f} s"]


def ai_without_a_host_says_so(p):
    p.command("AI assistant")
    p.shot("ai")
    return not p.errs, []


CHECKS = [saved_reloaded_and_opened_the_same, the_picked_file_is_written_again, a_model_file_comes_in, a_drawing_comes_in,
          only_the_chosen_language_is_loaded, sheets_print_to_a_pdf, realistic_does_not_hold_the_page, ai_without_a_host_says_so]


def main():
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser()
    ap.add_argument("pkg")
    ap.add_argument("--shots")
    ap.add_argument("--channel")
    ap.add_argument("--only", default="")
    ap.add_argument("--angle", default="swiftshader", help="d3d11: the graphics card of a Windows PC")
    a = ap.parse_args()
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=a.pkg))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{srv.server_address[1]}/app/"
    shots = pathlib.Path(a.shots) if a.shots else None
    if shots:
        shots.mkdir(parents=True, exist_ok=True)
    bad = 0
    with sync_playwright() as p:
        b = p.chromium.launch(channel=a.channel, args=[f"--use-angle={a.angle}", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
        for check in CHECKS:
            if a.only not in check.__name__:
                continue
            page = None
            try:
                page = Page(b, url, shots, DISK if check is the_picked_file_is_written_again else NO_DISK)
                ok, why = check(page)
                ok = ok and not page.errs
                why = [*why, *page.errs]
            except Exception as e:  # noqa: BLE001 - one broken check must not hide the others
                ok, why = False, [str(e)[:300], *(page.errs if page else [])]
                if page:
                    page.shot(f"failed_{check.__name__}")
            bad += not ok
            print("PASS" if ok else "FAIL", check.__name__, *why, flush=True)
            if page:
                page.ctx.close()
        b.close()
    srv.shutdown()
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
