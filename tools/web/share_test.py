# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Share links and "open your own IFC" (share.js) in a real browser: a link opens the same model
read-only, a model too big for a link goes out as a file, an IFC is read in a worker with phases,
Cancel and clear errors. One line per check, exit 1 when one fails.

usage: python tools/web/share_test.py PKG --ifc FILE [--shots DIR] [--channel chrome]"""
import argparse
import functools
import http.server
import pathlib
import sys
import tempfile
import threading

from playwright.sync_api import sync_playwright

PAGE = b"""<!doctype html><meta charset=utf-8>
<style>html,body{margin:0;height:100%;overflow:hidden}canvas{display:block;width:100%;height:100%}</style>
<canvas id=ddc></canvas><script type=module>
import init, { WebEditor } from "/pkg/ddc_web_editor.js";
import { mount } from "/pkg/share.js";
const q = new URLSearchParams(location.search);
await init(); const ed = new WebEditor();
await ed.start("ddc", !location.hash.startsWith("#m="), false); ed.set_locale(q.get("lang") || "en");
if (q.has("view")) ed.set_view_only(true); else ed.set_view_only(false);
window.ASKED = [];
const o = { drop: true, lang: q.get("lang") || "en", confirm: (m) => (window.ASKED.push(m), q.has("yes")) };
if (q.has("linkMax")) o.linkMax = +q.get("linkMax");
if (q.has("ifcWarn")) o.ifcWarn = +q.get("ifcWarn");
window.SHARE = await mount(ed, o);
window.ED = ed;
</script>"""


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript"}

    def translate_path(self, path):
        return super().translate_path(path.split("?")[0].split("#")[0].removeprefix("/pkg"))

    def do_GET(self):
        if self.path.split("?")[0].split("#")[0] != "/":
            return super().do_GET()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *a):
        pass


def counts(g):
    return g.evaluate("JSON.parse(window.ED.counts())")


class T:
    def __init__(self, browser, base, shots, ifc):
        self.b, self.base, self.shots, self.ifc, self.fails = browser, base, shots, ifc, []

    def page(self, query="", hash_=""):
        ctx = self.b.new_context(viewport={"width": 1400, "height": 900}, accept_downloads=True)
        ctx.grant_permissions(["clipboard-read", "clipboard-write"])
        g = ctx.new_page()
        g.errs = []
        g.on("pageerror", lambda e: g.errs.append(str(e)[:160]))
        g.goto(f"{self.base}/{query}{hash_}")
        g.wait_for_function("window.SHARE && window.ED", timeout=180_000)
        return g

    def shot(self, g, name):
        if self.shots:
            g.screenshot(path=str(self.shots / f"{name}.png"))

    def check(self, name, fn):
        try:
            fn()
            print(f"ok   {name}")
        except Exception as e:  # noqa: BLE001 - every failure is one line
            print(f"FAIL {name}: {str(e)[:300]}")
            self.fails.append(name)

    def link_opens_the_same_model_read_only(self):
        g = self.page()
        before = counts(g)
        url = g.evaluate("window.SHARE.share().then(s => s.url)")
        assert "#m=" in url and "?view" in url, url
        assert g.locator(".ddcs-toast").is_visible()
        self.shot(g, "share_copied")
        v = self.page(url[url.index("?"):url.index("#")], url[url.index("#"):])
        assert v.evaluate("window.SHARE.shared") is True
        assert v.evaluate("window.ED.view_only()") is True
        assert counts(v) == before, (counts(v), before)
        assert v.locator("#ddcs-view").is_visible()
        assert v.locator("#ddcs-share").count() == 0
        refused = v.evaluate("(() => { try { window.ED.select_wall(0); window.ED.delete_selection(); return false } catch (e) { return true } })()")
        assert refused and counts(v) == before
        assert not v.errs, v.errs
        self.shot(v, "share_viewer")

    def big_model_goes_out_as_a_file(self):
        g = self.page("?linkMax=10")
        with g.expect_download() as d:
            g.locator("#ddcs-share").click()
        assert d.value.suggested_filename.endswith(".ddc")
        assert "#m=" not in g.evaluate("navigator.clipboard.readText()")
        g.wait_for_selector(".ddcs-toast")
        self.shot(g, "share_file")

    def damaged_link_says_so(self):
        g = self.page("?view", "#m=AAAA")
        g.wait_for_selector(".ddcs-toast")
        assert g.locator("#ddcs-view").count() == 0
        self.shot(g, "share_damaged")

    def ifc_opens_with_phases(self):
        g = self.page()
        before = counts(g)
        g.evaluate("""() => { window.SEEN = new Set(); new MutationObserver(() => {
            const li = document.querySelector('#ddcs-progress li.now'); if (li) window.SEEN.add(li.textContent) })
            .observe(document.body, {subtree: true, childList: true, attributes: true}) }""")
        g.locator("input[type=file]").set_input_files(str(self.ifc))
        g.wait_for_selector("#ddcs-progress", state="detached", timeout=180_000)
        c = counts(g)
        assert c != before and c.get("level", 0) > 0 and c.get("slab", 0) > 0, c
        seen = g.evaluate("[...window.SEEN]")
        assert "Reading IFC entities" in seen, seen
        assert "elements" in g.locator(".ddcs-toast").inner_text()
        assert not g.errs, g.errs
        self.shot(g, "ifc_opened")

    def not_an_ifc_is_named(self):
        g = self.page("?lang=de")
        g.locator("input[type=file]").set_input_files(files=[{"name": "notes.ifc", "mimeType": "text/plain", "buffer": b"hello"}])
        g.wait_for_selector(".ddcs-err:not([hidden])")
        assert "ISO-10303-21" in g.locator(".ddcs-err").inner_text()
        assert g.locator("#ddcs-retry").is_visible()
        self.shot(g, "ifc_not_ifc_de")
        g.locator("#ddcs-cancel").click()
        assert g.locator("#ddcs-progress").count() == 0

    def broken_ifc_fails_cleanly(self):
        g = self.page("?lang=ar")
        body = b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCWALL(;\n"
        g.locator("input[type=file]").set_input_files(files=[{"name": "broken.ifc", "mimeType": "application/octet-stream", "buffer": body}])
        g.wait_for_selector(".ddcs-err:not([hidden])", timeout=60_000)
        assert g.evaluate("window.ED.view_only()") is False
        self.shot(g, "ifc_broken_ar")

    def cancel_stops_and_keeps_the_model(self):
        g = self.page("?yes")
        before = counts(g)
        pad = b"/*" + b" " * (200 * 1024 * 1024) + b"*/\n"
        big = pathlib.Path(tempfile.gettempdir()) / "padded.ifc"
        big.write_bytes(self.ifc.read_bytes().replace(b"HEADER;", pad + b"HEADER;", 1))
        g.locator("input[type=file]").set_input_files(str(big))
        g.wait_for_selector("#ddcs-progress li.now", timeout=60_000)
        self.shot(g, "ifc_progress")
        g.locator("#ddcs-cancel").click()
        g.wait_for_selector(".ddcs-err:not([hidden])")
        assert "Stopped" in g.locator(".ddcs-err").inner_text()
        assert counts(g) == before
        big.unlink()

    def large_file_asks_first(self):
        g = self.page("?ifcWarn=1000")
        g.locator("input[type=file]").set_input_files(str(self.ifc))
        g.wait_for_function("window.ASKED.length > 0")
        assert "MB" in g.evaluate("window.ASKED[0]")
        assert g.locator("#ddcs-progress").count() == 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pkg")
    ap.add_argument("--ifc", required=True)
    ap.add_argument("--shots")
    ap.add_argument("--channel")
    a = ap.parse_args()
    shots = pathlib.Path(a.shots) if a.shots else None
    if shots:
        shots.mkdir(parents=True, exist_ok=True)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=a.pkg))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    with sync_playwright() as p:
        b = p.chromium.launch(channel=a.channel, args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader"])
        t = T(b, f"http://127.0.0.1:{srv.server_port}", shots, pathlib.Path(a.ifc))
        for name in ["link_opens_the_same_model_read_only", "big_model_goes_out_as_a_file", "damaged_link_says_so",
                     "ifc_opens_with_phases", "not_an_ifc_is_named", "broken_ifc_fails_cleanly",
                     "cancel_stops_and_keeps_the_model", "large_file_asks_first"]:
            t.check(name, getattr(t, name))
        b.close()
    srv.shutdown()
    print(f"{len(t.fails)} failed" if t.fails else "all passed")
    sys.exit(1 if t.fails else 0)


if __name__ == "__main__":
    main()
