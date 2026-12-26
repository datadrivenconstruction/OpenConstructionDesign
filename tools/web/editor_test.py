# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The browser editor bundle in a real Chromium: the demo project loads, an element opens its
properties, plan and 3D switch, the project tree and the AI panel open, a big file asks first.

The editor draws on one canvas, so the checks read what the frame painted (`WebEditor.screen`, text
with its place) and drive it with real mouse and keyboard events. Output is cargo's format, one
`test NAME ... ok|FAILED` line per check under a `==== tests of ddc-web-editor ====` header, so the
CI comparison names a red check (tools/ci_archive.py groups its logs the same way).

usage: python tools/web/editor_test.py PKG [--shots DIR] [--channel chrome] [--only NAME,NAME]
  PKG is the bundle folder (dist/web-editor). Needs `pip install playwright pillow` and chromium."""
import argparse
import http.server
import io
import json
import pathlib
import re
import shutil
import sys
import tempfile
import threading
import time
import traceback

from playwright.sync_api import sync_playwright

WEB = pathlib.Path(__file__).resolve().parent
ROOT = WEB.parent.parent
VIEW = {"width": 1400, "height": 900}
# from 1500 points on, a new profile starts with the project tree open; below, folded to a rail
WIDE = {"width": 1600, "height": 900}


class Server(http.server.SimpleHTTPRequestHandler):
    """Serves `routes`: URL prefix -> folder (or one file when the prefix is a full path)."""
    routes = {}
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".wasm": "application/wasm", ".js": "text/javascript"}

    def translate_path(self, path):
        path = path.split("?")[0].split("#")[0]
        for prefix, target in sorted(self.routes.items(), key=lambda r: -len(r[0])):
            if path == prefix or (prefix.endswith("/") and path.startswith(prefix)):
                target = pathlib.Path(target)
                return str(target if target.is_file() else target / path[len(prefix):])
        return str(WEB / "_none_")

    def handle(self):
        try:
            super().handle()
        except ConnectionError:  # the page closed while the wasm was still streaming
            pass

    def log_message(self, *a):
        pass


def serve(routes):
    handler = type("H", (Server,), {"routes": routes})
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, f"http://127.0.0.1:{srv.server_port}"


class Page:
    """One tab with its console, its failed requests and every request that left the machine."""

    def __init__(self, ctx, url, ext):
        self.g = ctx.new_page()
        self.errors, self.ext, self.dialogs = [], ext, []
        self.g.on("console", lambda m: self.errors.append(f"console.{m.type}: {m.text}"[:300]) if m.type == "error" else None)
        self.g.on("pageerror", lambda e: self.errors.append(f"pageerror: {e}"[:300]))
        self.g.on("dialog", self._dialog)
        self.g.goto(url)

    def _dialog(self, d):
        self.dialogs.append(d.message)
        d.dismiss()

    def ev(self, js, arg=None):
        """`js` is an expression, or an arrow function when `arg` is given."""
        return self.g.evaluate(js, arg) if arg is not None else self.g.evaluate(js)

    # ---- the canvas as text
    def screen(self):
        raw = self.ev("window.ddc.ed.screen()")
        return json.loads(raw) if raw else {"frame": 0, "texts": [], "walls": []}

    def settle(self, quiet=0.7, limit=30):
        """Waits until no frame has been painted for `quiet` seconds, then returns that frame."""
        end, last, since = time.time() + limit, -1, time.time()
        while time.time() < end:
            s = self.screen()
            if s["frame"] != last:
                last, since = s["frame"], time.time()
            elif time.time() - since >= quiet and s["texts"]:
                return s
            self.g.wait_for_timeout(120)
        raise AssertionError(f"the editor kept painting for {limit}s\n{self.dump(self.screen())}")

    def act(self, do, quiet=0.8, limit=40):
        """Does one input, waits for a frame painted after it, then for the picture to settle."""
        f0 = self.screen()["frame"]
        do()
        end = time.time() + limit
        while self.screen()["frame"] <= f0:
            if time.time() > end:
                raise AssertionError(f"no frame was painted after the input\n{self.dump(self.screen())}")
            self.g.wait_for_timeout(100)
        return self.settle(quiet)

    @staticmethod
    def dump(s, n=400):
        rows = [f"    ({t['x']:.0f},{t['y']:.0f}) {t['t'][:70]!r}" for t in s["texts"][:n]]
        return f"  painted {len(s['texts'])} texts, view3d={s.get('view3d')}, selected={s.get('selected')}, walls={len(s['walls'])}\n" + "\n".join(rows)

    def find(self, s, text):
        hit = [t for t in s["texts"] if t["t"] == text]
        return hit[0] if hit else None

    def click_text(self, text):
        t = self.find(self.screen(), text)
        assert t, f"no painted text {text!r}\n{self.dump(self.screen())}"
        self.click_at(t["x"] + t["w"] / 2, t["y"] + t["h"] / 2)

    def click_at(self, x, y):
        self.g.mouse.move(x, y)
        self.g.wait_for_timeout(150)
        self.g.mouse.click(x, y)

    def key(self, combo):
        self.ev("document.getElementById('ddc')?.focus()")
        self.g.keyboard.press(combo)

    def counts(self):
        return json.loads(self.ev("window.ddc.ed.counts()"))


class T:
    def __init__(self, browser, pkg, shots, only):
        self.browser, self.pkg, self.shots, self.only = browser, pathlib.Path(pkg), shots, only
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="ddc_web_"))
        self.ext = []  # URLs asked of any host but ours
        self.srv, self.base = serve({"/": WEB, "/pkg/": self.pkg})
        self.fails = []
        self._sample = None

    # ---- fixtures
    def context(self, view=VIEW):
        ctx = self.browser.new_context(viewport=view, accept_downloads=True)

        def route(r):
            if r.request.url.startswith(("http://127.0.0.1", "data:", "blob:")):
                return r.continue_()
            self.ext.append(r.request.url)
            return r.abort()

        ctx.route("**/*", route)
        return ctx

    def demo(self, ctx=None):
        """The editor page with the DE example (`?demo=1`), watched, painted once."""
        p = Page(ctx or self.context(), f"{self.base}/index.html?demo=1", self.ext)
        p.g.wait_for_function("window.ddc && (window.ddc.error || window.ddc.started)", timeout=240_000)
        err = p.ev("window.ddc.error || null")
        assert not err, f"the editor did not start: {err}"
        p.ev("window.ddc.ed.watch_screen(true)")
        p.settle()
        return p

    def sample(self):
        """A project file the editor itself wrote from the demo: what the app page opens."""
        if self._sample is None:
            p = self.demo()
            data = bytes(p.ev("Array.from(window.ddc.ed.save_model())"))
            self._sample = (self.tmp / "housing.ddc", p.counts())
            self._sample[0].write_bytes(data)
            p.g.context.close()
        return self._sample

    def shot(self, p, name):
        if self.shots:
            p.g.screenshot(path=str(self.shots / f"{name}.png"))

    def png_is_drawn(self, p):
        """The canvas shows more than a flat colour: distinct colours and no colour over 97 % of the middle."""
        from PIL import Image

        im = Image.open(io.BytesIO(p.g.screenshot())).convert("RGB")
        w, h = im.size
        mid = im.crop((w // 5, h // 5, w * 4 // 5, h * 4 // 5))
        colours = mid.getcolors(maxcolors=1 << 22) or [(1 << 22, None)]
        top = max(c for c, _ in colours) / (mid.size[0] * mid.size[1])
        return len(colours), top

    # ---- the checks
    def web_1a_demo_project_loads_with_progress_to_the_end(self):
        path, want = self.sample()
        ctx = self.context()
        site = self.tmp / "site"
        site.mkdir(exist_ok=True)
        version = json.loads((self.pkg / "manifest.json").read_text(encoding="utf-8"))["version"]
        (site / "index.html").write_text((WEB / "site.html").read_text(encoding="utf-8").replace("__VERSION__", str(version)), encoding="utf-8")
        srv, base = serve({"/": site, "/editor/": self.pkg, "/samples/housing.ddc": path})
        g = ctx.new_page()
        errors = []
        g.on("console", lambda m: errors.append(m.text[:300]) if m.type == "error" else None)
        g.on("pageerror", lambda e: errors.append(str(e)[:300]))
        # a slow line, so the bar has time to move: the editor's wasm is read in many pieces
        cdp = ctx.new_cdp_session(g)
        cdp.send("Network.enable")
        cdp.send("Network.emulateNetworkConditions", {"offline": False, "latency": 20, "downloadThroughput": 12 * 1024 * 1024, "uploadThroughput": -1})
        g.goto(f"{base}/?project=samples/housing.ddc")
        seen, bars, end = [], [], time.time() + 240
        while time.time() < end:
            st = g.evaluate("""() => ({ttl: document.getElementById('ttl')?.textContent ?? null,
                bar: document.querySelector('#bar i')?.style.width ?? null, up: !!(window.ddc && window.ddc.started)})""")
            if st["ttl"] and st["ttl"] not in seen:
                seen.append(st["ttl"])
            if st["bar"]:
                bars.append(float(st["bar"].rstrip("%")))
            if st["up"]:
                break
            g.wait_for_timeout(60)
        assert g.evaluate("!!(window.ddc && window.ddc.started)"), f"never started; card said {seen}"
        pcts = [int(m[1]) for s in seen if (m := re.search(r"(\d+)%", s))]
        assert len(pcts) >= 3, f"the percentage did not move: {seen}"
        assert pcts == sorted(pcts) and pcts[-1] >= 85, f"progress not climbing to the end: {pcts}"
        assert bars == sorted(bars) and bars[-1] >= 90, f"bar not climbing to the end: {bars[-6:]}"
        assert g.locator("#load").count() == 0, "the loading card is still there"
        got = json.loads(g.evaluate("window.ddc.ed.counts()"))
        assert got == want and got.get("wall", 0) > 0, (got, want)
        assert not errors, errors
        srv.shutdown()
        ctx.close()

    def web_1b_demo_model_is_drawn_without_console_errors(self):
        p = self.demo()
        s = p.screen()
        counts = p.counts()
        assert counts.get("wall", 0) > 0 and counts.get("slab", 0) > 0, counts
        assert p.ev("window.ddc.ed.first_frame_ms()") > 0
        assert len(s["walls"]) > 0, f"no wall painted in the plan\n{p.dump(s)}"
        assert len(s["walls"]) <= counts["wall"], (len(s["walls"]), counts)
        colours, top = self.png_is_drawn(p)
        assert colours >= 12 and top < 0.97, f"the canvas looks flat: {colours} colours, {top:.2f} one colour"
        self.shot(p, "demo_plan")
        p.settle()
        assert not p.errors, p.errors

    def web_2_click_on_an_element_opens_its_properties(self):
        p = self.demo()
        s = p.screen()
        assert s["selected"] == 0 and json.loads(p.ev("window.ddc.ed.selection_keys()")) == []
        before = {t["t"] for t in s["texts"]}
        def length(w):
            a = json.loads(p.ev("id => window.ddc.ed.wall_line(id)", w["id"]))
            return ((a[2] - a[0]) ** 2 + (a[3] - a[1]) ** 2) ** 0.5
        # a partition of 3.2 m with no opening at its middle; the long outer walls have windows there
        wall = next((w for w in s["walls"] if w["id"] == 16), None)
        assert wall and abs(length(wall) - 3.2) < 1e-6, f"wall #16 of the example is not on the plan: {s['walls']}"
        s2 = p.act(lambda: p.click_at(wall["x"], wall["y"]))
        picked = json.loads(p.ev("window.ddc.ed.selection_keys()"))
        assert s2["selected"] >= 1 and picked, f"the click selected nothing\n{p.dump(s2)}"
        new = [t for t in s2["texts"] if t["t"] not in before]
        assert new, f"no panel text appeared for {picked}\n{p.dump(s2)}"
        self.shot(p, "click_properties")
        # one wall: its number and its length as the panel writes them (millimetres, thousands grouped)
        ids = json.loads(p.ev("window.ddc.ed.selection()"))
        assert len(ids) == 1, f"the click should pick one wall, got {ids}\n{p.dump(s2)}"
        mm = round(length({"id": ids[0]}) * 1000)
        shown = {t["t"] for t in new}
        for want in (f"#{ids[0]}", f"{mm:,}", "Walls: 1"):
            assert want in shown, f"the properties lack {want!r}: {sorted(shown)}"

    def web_3_plan_3d_switch_and_the_project_tree(self):
        p = self.demo(self.context(WIDE))
        s = p.screen()
        assert s["view3d"] is False, "the demo does not start in the plan"
        levels = {n: i for i, n, _ in json.loads(p.ev("window.ddc.ed.levels()"))["levels"]}
        assert len(levels) >= 3, levels
        tree = lambda sc: {t["t"] for t in sc["texts"] if t["x"] < 360}
        want = {"Project browser", "LEVELS", "VIEWS", *levels}
        assert want <= tree(s), f"the project tree lacks {sorted(want - tree(s))}\n{p.dump(s)}"
        # 3D by the keyboard, then back to the plan by the button
        s3 = p.act(lambda: p.key("Control+3"))
        assert s3["view3d"] is True, f"Ctrl+3 did not open 3D\n{p.dump(s3)}"
        assert s3["scene_meshes"] > 0, "3D is open but no mesh was built"
        assert not s3["walls"], "plan walls are still reported in 3D"
        colours, top = self.png_is_drawn(p)
        assert colours >= 12 and top < 0.97, f"the 3D canvas looks flat: {colours} colours, {top:.2f}"
        self.shot(p, "view_3d")
        s2 = p.act(lambda: p.click_text("Plan"))
        assert s2["view3d"] is False and s2["walls"], f"the Plan button did not bring the plan back\n{p.dump(s2)}"
        # the tree folds and opens with Ctrl+B
        s4 = p.act(lambda: p.key("Control+b"))
        assert not (set(levels) & tree(s4)) and "Project browser" not in tree(s4), f"Ctrl+B left the tree\n{p.dump(s4)}"
        self.shot(p, "project_tree_folded")
        s5 = p.act(lambda: p.key("Control+b"))
        assert want <= tree(s5), f"the second Ctrl+B did not bring the tree back\n{p.dump(s5)}"
        # a level row of the tree shows that level
        s6 = p.act(lambda: p.click_text("Level 3"))
        cur = json.loads(p.ev("window.ddc.ed.levels()"))["current"]
        assert cur == levels["Level 3"], f"level {cur} is shown, wanted {levels['Level 3']}\n{p.dump(s6)}"
        assert any(t["t"] == "Plan: Level 3" for t in s6["texts"]), p.dump(s6)
        self.shot(p, "project_tree_level3")
        p.g.context.close()
        # a narrow window starts with the rail: Ctrl+B opens the whole tree over the view
        n = self.demo()
        everything = lambda sc: {t["t"] for t in sc["texts"]}
        assert not {"Project browser", "LEVELS", "VIEWS"} & everything(n.screen()), f"the tree is open on a narrow window\\n{n.dump(n.screen())}"
        s7 = n.act(lambda: n.key("Control+b"))
        assert want <= everything(s7), f"Ctrl+B did not open the project tree: {sorted(want - everything(s7))}\\n{n.dump(s7)}"
        self.shot(n, "project_tree_from_rail")
        s8 = n.act(lambda: n.click_text("Level 3"))
        cur = json.loads(n.ev("window.ddc.ed.levels()"))["current"]
        assert cur == levels["Level 3"], f"level {cur} is shown, wanted {levels['Level 3']}\\n{n.dump(s8)}"

    def web_4_ai_panel_without_a_key_has_links_to_the_app_and_to_keys(self):
        p = self.demo()
        asked, reqs = len(self.ext), []
        p.g.on("request", lambda r: reqs.append(r.url))
        s = p.act(lambda: p.click_text("Ask AI"))
        texts = [t["t"] for t in s["texts"]]
        for want in ("AI assistant", "AI assistant not connected", "AI needs the desktop program or a connected host. Open your project there to use it."):
            assert want in texts, f"the AI panel lacks {want!r}\n{p.dump(s)}"
        self.shot(p, "ai_panel_not_connected")
        # a ready question must not go anywhere
        s2 = p.act(lambda: p.click_text("How many doors are on each level?"))
        assert "AI assistant not connected" in [t["t"] for t in s2["texts"]]
        assert p.ev("window.ddc.ed.ai_open()") == 0, "an AI request is waiting for a host"
        assert reqs == [] and self.ext[asked:] == [], f"the page made requests: {reqs} {self.ext[asked:]}"
        # links to the desktop program and to the official key pages, each opening its own page
        links = {"Download OpenConstructionDesign": "https://github.com/datadrivenconstruction/OpenConstructionDesign/releases",
                 "Get a key · OpenRouter": "https://openrouter.ai/keys",
                 "Get a key · Anthropic": "https://platform.claude.com/keys/api-keys"}
        for text in links:
            assert p.find(p.screen(), text), f"the AI panel lacks the link {text!r}\n{p.dump(p.screen())}"
        self.shot(p, "ai_panel_links")
        for text, url in links.items():
            n = len(self.ext)
            p.click_text(text)
            end = time.time() + 20
            while time.time() < end and len(self.ext) == n:
                p.g.wait_for_timeout(200)
            assert len(self.ext) == n + 1 and self.ext[n].startswith(url), f"{text!r} went to {self.ext[n:]}, wanted {url}"
            p.g.bring_to_front()
        # Ctrl+J closes the panel again
        s3 = p.act(lambda: p.key("Control+j"))
        assert "AI assistant not connected" not in [t["t"] for t in s3["texts"]], p.dump(s3)

    def web_5_big_file_asks_about_memory_before_it_reads(self):
        p = self.demo()
        before = p.counts()
        big = self.tmp / "big.ifc"
        with open(big, "wb") as f:
            f.truncate(160 * 1024 * 1024)
        p.g.locator("input[type=file]").set_input_files(str(big))
        p.g.wait_for_timeout(1500)
        assert len(p.dialogs) == 1, f"expected one question, got {p.dialogs}"
        msg = p.dialogs[0]
        assert "large file" in msg and "memory" in msg and "MB" in msg, msg
        assert p.g.locator("#ddcs-progress").count() == 0, "it started reading although the question was dismissed"
        assert p.counts() == before
        big.unlink()
    def web_6_a_every_map_drawn(self):
        self.turned_view(1)

    def web_6_b_near_map_never_drawn_again(self):
        self.turned_view(2)

    def web_6_c_kept_map_cleared(self):
        self.turned_view(3)

    def turned_view(self, broken):
        """WebGL2: while the view turns only the near shadow map is drawn, over a cleared part of the
        atlas; the picture at rest is the one with every map drawn anew."""
        # small: this level on a software adapter pays per pixel, and a screenshot waits for the queue
        ctx = self.context({"width": 900, "height": 620})
        ctx.add_init_script("localStorage.setItem('ddc.prefs', 'gfx_level=balanced\\n')")
        p = self.demo(ctx)
        # a screen this low is taken for a tablet, which only shows the model
        p.ev("window.ddc.ed.set_view_only(false)")
        p.act(lambda: p.key("Control+3"))

        def edit(js, want):
            got = p.ev(js)
            assert got == want, f"{js}: {got!r}"

        def maps():
            t = p.ev("window.ddc.ed.shadow_probe()")
            assert "on: true" in t and "effects: true" in t, f"no sun shadow: {t}"
            return [int(re.search(rf"\b{k}: (\d+)", t)[1]) for k in ("drawn", "maps")]

        def exact():
            """`maps` leaves out the frame it is read in: a selection come and gone draws no map."""
            p.act(lambda: p.ev("window.ddc.ed.select_wall(0)"))
            p.act(lambda: p.key("Escape"))
            return maps()

        def middle():
            from PIL import Image

            p.g.mouse.move(5, 5)
            # the message about the undo lies over the model until it runs out
            for _ in range(120):
                if not any(t["t"].startswith("Undone") for t in p.screen()["texts"]):
                    break
                p.g.wait_for_timeout(500)
            else:
                raise AssertionError("the message about the undo stays")
            p.settle()
            return Image.open(io.BytesIO(p.g.screenshot(timeout=240_000))).convert("RGB").crop((300, 200, 640, 460))

        x, y = 450, 330

        def turned(name, turns):
            """`(redraws, single maps)` of the turns and of two edits, the picture checked against fresh maps."""
            start, before = middle(), exact()
            for _ in range(turns):
                # short: a long turn on a slow adapter gives up its shadows until it ends
                p.g.mouse.move(x, y)
                p.g.keyboard.down("Shift")
                p.g.mouse.down(button="middle")
                for k in range(1, 5):
                    f0 = p.screen()["frame"]
                    p.g.mouse.move(x + 12 * k, y)
                    for _ in range(100):
                        if p.screen()["frame"] > f0:
                            break
                        p.g.wait_for_timeout(30)
                p.g.mouse.up(button="middle")
                p.g.keyboard.up("Shift")
                p.settle()
            got, after = middle(), exact()
            # an edit and its undo draw every map anew, for the same model
            for _ in range(2):
                # in one call: a frame in between may drop the selection
                p.act(lambda: edit("(window.ddc.ed.select_wall(0), window.ddc.ed.move_selection(0.5, 0.5))", ""))
                p.act(lambda: edit("window.ddc.ed.run_command('edit.undo')", True))
                p.key("Escape")
            want, fresh = middle(), exact()
            print(f"    {name}: (redraws, maps) {before} turned {after} edited {fresh}", flush=True)
            if self.shots:
                for k, i in (("before", start), ("turned", got), ("turned_anew", want)):
                    i.save(self.shots / f"view_3d_{name}{broken}_{k}.png")
            assert got.tobytes() != start.tobytes(), f"{name}: the view did not turn"
            assert fresh[0] >= after[0] + 3, f"{name}: the edits did not draw the maps anew"
            off = sum(a != b for a, b in zip(got.getdata(), want.getdata()))
            assert off == 0, f"{name}: {off} pixels differ from the picture with fresh shadows"
            return [b - a for a, b in zip(before + after, after + fresh)]

        # the whole model in view: one map over all of it serves every angle, none is due
        p.g.mouse.move(x, y)
        for _ in range(5):
            p.act(lambda: p.g.mouse.wheel(0, -100))
        # close up the near map follows the view beside a far one that stays
        p.ev("n => window.ddc.ed.break_maps(n)", broken)
        frames, singles, edits, edited = turned("near", 6)
        print(f"    counts {frames} {singles} {edits} {edited}", flush=True)
        assert edited == 2 * edits, f"{edited} maps in {edits} edits: this view has no near map"
        assert frames >= 5, f"only {frames} frames drew shadows"
        assert singles < 2 * frames, f"{singles} maps in {frames} frames: none was kept"
        assert not p.errors, p.errors

    # ---- run
    def run(self):
        names = sorted(n for n in dir(self) if re.match(r"web_\d", n))
        print("==== tests of ddc-web-editor ====", flush=True)
        for n in names:
            if self.only and n not in self.only:
                continue
            t0 = time.time()
            try:
                getattr(self, n)()
                print(f"test {n} ... ok  # {time.time() - t0:.0f}s", flush=True)
            except Exception as e:  # noqa: BLE001 - one failed check must not stop the others
                self.fails.append(n)
                print(f"test {n} ... FAILED  # {time.time() - t0:.0f}s", flush=True)
                msg = str(e) or traceback.format_exc()
                print("\n".join("    " + l for l in msg.splitlines()[:140]), flush=True)
            for c in self.browser.contexts:
                c.close()
        ran = len([n for n in names if not self.only or n in self.only])
        print(f"\ntest result: {'FAILED' if self.fails else 'ok'}. {ran - len(self.fails)} passed; {len(self.fails)} failed")
        return 1 if self.fails else 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pkg")
    ap.add_argument("--shots")
    ap.add_argument("--channel")
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    shots = pathlib.Path(a.shots) if a.shots else None
    if shots:
        shots.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as p:
        b = p.chromium.launch(channel=a.channel, args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"])
        t = T(b, a.pkg, shots, set(filter(None, a.only.split(","))))
        code = t.run()
        b.close()
    shutil.rmtree(t.tmp, ignore_errors=True)
    sys.exit(code)


if __name__ == "__main__":
    main()
