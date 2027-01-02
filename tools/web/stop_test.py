# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The browser editor keeps running where a desktop call would stop it, keeps and offers back unsaved
work, warns before it is lost, and says so when it does stop. One line per check, exit 1 when one fails.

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
    def __init__(self, browser, url, check=None, shots=None, ctx=None):
        self.errs, self.asked, self.name, self.shots = [], [], getattr(check, "__name__", "page"), shots
        self.g = ctx.new_page() if ctx else browser.new_context(viewport={"width": 1400, "height": 900}).new_page()
        if hasattr(check, "script"):
            self.g.add_init_script(check.script)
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


def walls(p):
    return p.g.evaluate("JSON.parse(ED.counts()).wall")


def cut(p, n):
    """Deletes `n` walls: a difference a reload shows."""
    p.g.evaluate("(n) => { while (n--) { ED.select_wall(0); ED.delete_selection(); } }", n)


KEPT = """() => new Promise((yes) => { const r = indexedDB.open("ddc-editor-work"); r.onerror = () => yes([]);
    r.onupgradeneeded = () => r.transaction.abort();
    r.onsuccess = () => { const d = r.result, q = d.transaction("heads").objectStore("heads").getAll();
        q.onsuccess = () => { d.close(); yes(q.result.map((h) => JSON.parse(h))); }; }; })"""


def copies(p, want=lambda got: got, ms=60_000):
    """The copies in the browser's storage, as soon as `want` holds for them."""
    for _ in range(ms // 500):
        got = p.g.evaluate(KEPT)
        if want(got):
            break
        p.g.mouse.move(700, 500)
        p.g.wait_for_timeout(500)
    return got


def back(p):
    """Walls after a reload, and after Enter took the offer."""
    p.asked.clear()
    p.g.reload()
    p.started()
    p.g.wait_for_timeout(1500)
    fresh = walls(p)
    if p.shots:
        p.g.screenshot(path=f"{p.shots}/stop_offer.png")
    p.g.keyboard.press("Enter")
    for _ in range(60):
        if walls(p) != fresh:
            break
        p.g.wait_for_timeout(500)
    return fresh, walls(p)


def an_untouched_page_keeps_nothing(p):
    p.g.mouse.click(700, 860)
    p.later(MINUTES)
    p.g.wait_for_timeout(3000)
    n = len(p.g.evaluate(KEPT))
    p.g.reload()
    p.started()
    return n == 0 and not p.asked and p.alive(), [f"copies {n}", f"asked {p.asked}", *p.errs]


def work_survives_a_reload(p):
    p.g.mouse.click(700, 860)
    all_ = walls(p)
    times = []
    for _ in range(3):  # two copies stay, the newest is offered
        cut(p, 1)
        p.later(MINUTES)
        got = copies(p, lambda g: g and max(h["at"] for h in g) > max(times, default=0))
        times.append(max((h["at"] for h in got), default=0))
    n = len(copies(p, lambda g: len(g) == 2))
    fresh, again = back(p)
    asked = list(p.asked)
    own = copies(p, lambda g: g and g[0]["session"] != got[0]["session"])
    ok = n == 2 and (fresh, again) == (all_, all_ - 3) and not asked and own[0]["session"] != got[0]["session"]
    return ok and p.alive(), [f"walls {all_}, 3 cut, after reload {fresh}, opened {again}", f"copies {n}, then {len(own)}", f"asked {asked}", *p.errs]


PUT_NEWER = """() => new Promise((yes, no) => { const r = indexedDB.open("ddc-editor-work"); r.onerror = no;
    r.onsuccess = () => { const d = r.result, t = d.transaction(["heads", "parts"], "readwrite");
        t.objectStore("heads").put(JSON.stringify({ v: 2, session: "next", at: 1 }), "next/1");
        t.objectStore("parts").put(new Uint8Array(3).fill(7), "next/1/000000");
        t.objectStore("parts").put(new Uint8Array(3).fill(7), "cut/1/000000");
        t.oncomplete = () => { d.close(); yes(); }; }; })"""
PART_KEYS = """() => new Promise((yes) => { const r = indexedDB.open("ddc-editor-work");
    r.onsuccess = () => { const d = r.result, q = d.transaction("parts").objectStore("parts").getAllKeys();
        q.onsuccess = () => { d.close(); yes(q.result); }; }; })"""


def a_copy_of_a_newer_page_stays(p):
    p.g.evaluate(PUT_NEWER)
    p.g.reload()
    p.started()
    p.g.wait_for_timeout(3000)
    heads, parts = [h["session"] for h in p.g.evaluate(KEPT)], p.g.evaluate(PART_KEYS)
    return heads == ["next"] and parts == ["next/1/000000"] and p.alive(), [f"heads {heads}, parts {parts}", *p.errs]


PUT_ODD = """() => new Promise((yes, no) => { const r = indexedDB.open("ddc-editor-work"); r.onerror = no;
    r.onsuccess = () => { const d = r.result, t = d.transaction(["heads", "parts"], "readwrite");
        t.objectStore("heads").put(JSON.stringify({ session: "odd" }), "odd/1");
        t.objectStore("parts").put(new Uint8Array(3).fill(7), "odd/1/000000");
        t.oncomplete = () => { d.close(); yes(); }; }; })"""


def an_unreadable_copy_is_downloaded_and_asked_about_once(p):
    p.g.evaluate(PUT_ODD)
    p.g.reload()
    p.started()
    p.g.wait_for_timeout(3000)
    with p.g.expect_download(timeout=20_000) as d:
        p.g.keyboard.press("Enter")
    got = pathlib.Path(d.value.path()).read_bytes()
    p.g.reload()
    p.started()
    p.g.wait_for_timeout(3000)
    # an open question would hold back the copies of this page
    p.edit()
    p.later(MINUTES)
    n = len(copies(p, lambda g: len(g) == 2))
    parts = p.g.evaluate(PART_KEYS)
    told = p.g.evaluate('Object.keys(localStorage).filter(k => k.startsWith("ddc-editor-work:told:"))')
    return told == ["ddc-editor-work:told:odd/1"] and got == b"\x07\x07\x07" and n == 2 and "odd/1/000000" in parts and p.alive(), [f"file {got}, heads {n}", *p.errs]


def copies_nobody_can_open_go_after_the_answer(p):
    p.g.evaluate(PUT_NEWER)
    p.g.evaluate(PUT_ODD)
    p.g.evaluate("""() => { const t = String(Date.now() - 31 * 86400e3);
        localStorage.setItem("ddc-editor-work:left:next/1", t); localStorage.setItem("ddc-editor-work:told:odd/1", t); }""")
    p.g.reload()
    p.started()
    p.g.wait_for_timeout(3000)
    heads, parts = p.g.evaluate(KEPT), p.g.evaluate(PART_KEYS)
    return not heads and not parts and p.alive(), [f"heads {heads}, parts {parts}", *p.errs]


PUT_FULL = """() => new Promise((yes, no) => { const r = indexedDB.open("ddc-editor-work"); r.onerror = no;
    r.onsuccess = () => { const d = r.result, t = d.transaction(["heads", "parts"], "readwrite"), at = Date.now() - 3600e3;
        for (const session of ["done", "mine"]) {
            const key = session + "/" + String(at).padStart(15, "0");
            t.objectStore("heads").put(JSON.stringify({ v: 1, session, at, parts: 1, bytes: 1e9, when: "12:00", name: null }), key);
            t.objectStore("parts").put(new Uint8Array(3).fill(7), key + "/000000");
            if (session === "done") localStorage.setItem("ddc-editor-work:got:" + key, String(at));
        }
        t.oncomplete = () => { d.close(); window.FULL = "done/" + String(at).padStart(15, "0") + "/000000"; yes(); }; }; })"""


def a_full_storage_gives_up_downloaded_work_only(p):
    p.g.evaluate(PUT_FULL)
    p.edit()
    p.later(MINUTES)
    got = {h["session"] for h in copies(p, lambda g: "done" not in [h["session"] for h in g] and len(g) > 1)}
    return "mine" in got and "done" not in got and len(got) == 2 and p.alive(), [f"sessions {sorted(got)}", *p.errs]


a_full_storage_gives_up_downloaded_work_only.script = """{ const put = IDBObjectStore.prototype.put, del = IDBObjectStore.prototype.delete;
    IDBObjectStore.prototype.put = function (...a) {
        if (window.FULL && this.name === "parts") throw new DOMException("full", "QuotaExceededError");
        return put.apply(this, a); };
    IDBObjectStore.prototype.delete = function (r) {
        if (window.FULL && this.name === "parts" && r.includes(window.FULL)) window.FULL = null;
        return del.call(this, r); }; }"""


def a_late_sample_does_not_replace_the_work(p):
    sample = "ED.load_model(window.SAMPLE)"
    all_ = walls(p)
    cut(p, 2)
    n = len(copies(p))
    fresh, again = back(p)
    p.g.evaluate("window.SAMPLE = ED.save_model()")
    cut(p, 1)
    p.g.evaluate(sample)  # the page's first model, late
    late = walls(p)
    p.g.evaluate(sample)  # asked for later: taken
    return n and (again, late, walls(p)) == (all_ - 2, all_ - 3, all_ - 2) and p.alive(), [f"copies {n}, opened {again}, after the sample {late}, loaded again {walls(p)}", *p.errs]


def work_survives_a_stop(p):
    all_ = walls(p)
    cut(p, 2)
    n = len(copies(p))
    p.g.evaluate("ED.add_asset('fonts/NotoSansSC.ttf', new Uint8Array(100).fill(7)); ED.set_locale('zh')")
    p.g.wait_for_timeout(2500)
    box = p.g.locator(NOTICE)
    text = box.inner_text() if box.count() else ""
    p.errs.clear()
    fresh, again = back(p)
    ok = n and "最后的副本" in text and (fresh, again) == (all_, all_ - 2)
    return bool(ok) and p.alive(), [f"copies {n}, after reload {fresh}, opened {again}", text[:160], *p.errs]


NO_LOCKS = "Object.defineProperty(Navigator.prototype, 'locks', { get() { return undefined; } });"


def another_open_tab_keeps_its_copies(p):
    """Over plain http a page cannot ask which tabs are open (no navigator.locks)."""
    all_ = walls(p)
    cut(p, 2)
    n = len(copies(p))
    q = Page(p.g.context.browser, p.g.url, another_open_tab_keeps_its_copies, ctx=p.g.context)
    q.g.wait_for_timeout(1500)
    q.g.keyboard.press("Enter")
    q.g.wait_for_timeout(3000)
    open_tab = walls(q)
    # the first tab sleeps: its last stamp gets old, yet it may still count on its copies
    p.g.evaluate("""() => { for (let i = 1; i < 100000; i++) clearInterval(i); }""")
    session = p.g.evaluate(KEPT)[0]["session"]
    p.g.evaluate("(s) => localStorage.setItem('ddc-editor-work:seen:' + s, String(Date.now() - 600000))", session)
    q.g.reload()
    q.started()
    q.g.wait_for_timeout(1500)
    q.g.mouse.click(874, 488)  # Discard
    q.g.wait_for_timeout(2000)
    left = [h["session"] for h in q.g.evaluate(KEPT)]
    said_no = q.g.evaluate("(s) => localStorage.getItem('ddc-editor-work:no:' + s) !== null", session)
    q.g.reload()
    q.started()
    q.g.wait_for_timeout(1500)
    q.g.keyboard.press("Enter")
    q.g.wait_for_timeout(3000)
    again = walls(q)
    q.g.close()
    ok = n and said_no and (open_tab, again) == (all_, all_) and session in left
    return bool(ok) and p.alive(), [f"other tab offered {open_tab != all_}, offered once silent and refused {said_no}, after Discard kept {session in left}, offered again {again != all_}", *p.errs, *q.errs]


another_open_tab_keeps_its_copies.script = NO_LOCKS


def without_locks_work_survives_a_reload(p):
    all_ = walls(p)
    cut(p, 2)
    n = len(copies(p))
    fresh, again = back(p)
    return n and (fresh, again) == (all_, all_ - 2) and p.alive(), [f"copies {n}, after reload {fresh}, opened {again}", *p.errs]


without_locks_work_survives_a_reload.script = NO_LOCKS


def no_storage(p):
    p.g.mouse.click(700, 860)
    cut(p, 1)
    p.later(MINUTES)
    p.g.wait_for_timeout(3000)
    if p.shots:
        p.g.screenshot(path=f"{p.shots}/stop_{p.name}_said.png")
    ok = p.alive()
    p.asked.clear()
    p.g.reload()
    p.started()
    return ok and p.asked == ["beforeunload"] and p.alive(), [f"asked {p.asked}", *p.errs]


def a_copy_is_enough_without_persistent_storage(p):
    p.g.mouse.click(700, 860)
    p.edit()
    p.later(MINUTES)
    n = len(copies(p, lambda g: g))
    p.g.reload()
    p.started()
    return n > 0 and not p.asked and p.alive(), [f"copies {n}", f"asked {p.asked}", *p.errs]


a_copy_is_enough_without_persistent_storage.script = """Object.assign(navigator.storage, { persisted: async () => false, persist: async () => false });"""


def a_full_storage_asks_before_leaving(p):
    return no_storage(p)


a_full_storage_asks_before_leaving.script = """IDBObjectStore.prototype.put = function () { throw new DOMException("full", "QuotaExceededError"); }"""


def a_closed_storage_asks_before_leaving(p):
    return no_storage(p)


a_closed_storage_asks_before_leaving.script = """Object.defineProperty(window, "indexedDB", { get() { throw new DOMException("closed", "SecurityError"); } })"""


def undo_under_another_alphabet(p):
    p.g.mouse.click(700, 860)
    all_ = walls(p)
    cut(p, 1)
    p.g.evaluate("""() => { for (const t of ["keydown", "keyup"]) document.getElementById("ddc").dispatchEvent(
        new KeyboardEvent(t, { key: "\u044f", code: "KeyZ", ctrlKey: true, bubbles: true, cancelable: true })); }""")
    p.g.wait_for_timeout(2000)
    return walls(p) == all_ and p.alive(), [f"walls {all_}, 1 cut, after Ctrl+Z {walls(p)}", *p.errs]


def a_lost_graphics_context_is_said(p):
    p.edit()
    lost = p.g.evaluate("""() => { const x = document.getElementById("ddc").getContext("webgl2")
        ?.getExtension("WEBGL_lose_context"); x?.loseContext(); return !!x; }""")
    p.g.wait_for_timeout(2500)
    box = p.g.locator(NOTICE)
    said = box.count() == 1
    if said:
        p.errs.clear()
        box.locator("button").click()
        p.g.wait_for_timeout(1500)
        p.started()
    return lost and said and p.alive(), [f"context lost {lost}, notice {said}", *p.errs]


CHECKS = (
    past_the_interval, a_hundred_edits, an_edit_under_an_open_sheet, unsaved_work_asks_before_leaving, a_stop_is_said,
    an_untouched_page_keeps_nothing, a_copy_of_a_newer_page_stays,
    an_unreadable_copy_is_downloaded_and_asked_about_once, copies_nobody_can_open_go_after_the_answer,
    a_full_storage_gives_up_downloaded_work_only, work_survives_a_reload, work_survives_a_stop,
    a_late_sample_does_not_replace_the_work, another_open_tab_keeps_its_copies, without_locks_work_survives_a_reload, a_full_storage_asks_before_leaving, a_closed_storage_asks_before_leaving,
    a_copy_is_enough_without_persistent_storage,
    undo_under_another_alphabet,
    a_lost_graphics_context_is_said,
)


def main():
    a = argparse.ArgumentParser()
    a.add_argument("pkg")
    a.add_argument("--shots")
    a.add_argument("--channel")
    a.add_argument("--browser", default="chromium", choices=("chromium", "firefox", "webkit"))
    a.add_argument("--only", help="part of a check's name")
    o = a.parse_args()
    if o.shots:
        pathlib.Path(o.shots).mkdir(parents=True, exist_ok=True)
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
        for check in CHECKS:
            if o.only and o.only not in check.__name__:
                continue
            p = Page(b, f"http://127.0.0.1:{srv.server_address[1]}/", check, o.shots)
            try:
                ok, say = check(p)
            except Exception as e:
                ok, say = False, [*p.errs, str(e)[:300]]
            if o.shots:
                p.g.screenshot(path=f"{o.shots}/stop_{check.__name__}.png")
            bad += not ok
            print("PASS" if ok else "FAIL", check.__name__, say, flush=True)
            p.g.context.close()
        b.close()
    srv.shutdown()
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
