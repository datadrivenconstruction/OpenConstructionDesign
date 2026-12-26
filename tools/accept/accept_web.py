# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Browser edition acceptance: py -3 accept_web.py 1.6.1-web.1 DIR_WITH_RELEASE_FILES [SHOTS_DIR]
DIR is an unpacked bundle (manifest.json in it; the signature check is left out), or holds OpenConstructionDesign-v<version>-web.zip, its .minisig and latest-web.json. Nothing leaves localhost.
One json line per check: results/web_<version>.jsonl. Exit 1 when a check failed."""
import base64, hashlib, io, json, math, os, shutil, struct, sys, threading, time, zipfile
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "web"))
from opens import opens
from serve import serve
from settle import wait_model_loaded
from nacl.signing import VerifyKey
from PIL import Image
from playwright.sync_api import Error, sync_playwright
sys.stdout.reconfigure(encoding="utf-8", errors="replace")

VER, REL = sys.argv[1].lstrip("v"), Path(sys.argv[2])
SHOTS = Path(sys.argv[3]) if len(sys.argv) > 3 else HERE / "work" / f"shots_{VER}"
SHOTS.mkdir(parents=True, exist_ok=True)
WORK = HERE / "work" / f"web_{VER}"
shutil.rmtree(WORK, ignore_errors=True)
WORK.mkdir(parents=True)
(HERE / "results").mkdir(exist_ok=True)
RES = (HERE / "results" / f"web_{VER}.jsonl").open("w", encoding="utf-8")
PUB = "RWRQEsHei00Jv06/bIbP+9IlcrI3E27xptCjoSaZ294rMpY+bhmkGiP/"  # from web-erp-release.yml
bad = 0
MESH_EXPORT = {"STL": (992, 608), "STEP": (992, 688), "3MF": (992, 716)}  # the Export button of the options dialog
# name: (row of the export submenu, file name ending, first bytes)
EXPORTS = {
    "IFC 4.3": (0, ".ifc", b"ISO-10303-21"), "IFC 2x3": (1, ".ifc", b"ISO-10303-21"), "glTF": (2, ".glb", b"glTF"),
    "Render scene": (3, ".glb", b"glTF"), "Render scene instanced": (4, ".glb", b"glTF"),
    "STL": (5, ".stl", None),  # binary STL has a free 80 byte header: stl_is_the_wall() reads the body
    "OBJ": (6, ".obj.zip", b"PK"), "STEP": (7, ".step", b"ISO-10303-21"), "3MF": (8, ".3mf", b"PK"),
}
ASKS_OPTIONS = ("STL", "OBJ", "STEP", "3MF")


def glb_json(b):
    return json.loads(b[20:20 + struct.unpack("<I", b[12:16])[0]])


def stl_is_the_wall(b):
    """Binary STL of the one wall, 5 x 0.2 x 3 m, written in millimetres; raises when it is not."""
    assert not b.startswith((b"glTF", b"PK", b"ISO-10303", b"solid")), "another format"
    n = struct.unpack("<I", b[80:84])[0]
    assert n >= 12 and len(b) == 84 + 50 * n, f"size does not fit {n} triangles"
    v = [struct.unpack_from("<3f", b, 84 + 50 * t + 12 + 12 * k) for t in range(n) for k in range(3)]
    assert all(math.isfinite(c) for p in v for c in p), "vertex not finite"
    size = sorted(max(p[i] for p in v) - min(p[i] for p in v) for i in range(3))
    assert abs(size[0] - 200) < 1 and abs(size[1] - 3000) < 1 and abs(size[2] - 5000) < 50, f"size {size}"
    return f"{n} triangles, {[round(x) for x in size]} mm"


def is_that_export(name, b):
    """What tells the three glTF exports and the STL apart from one another; raises on a wrong file."""
    if name == "STL":
        return stl_is_the_wall(b)
    if name in ("glTF", "Render scene", "Render scene instanced"):
        j = glb_json(b)
        view = bool(j.get("cameras")) and any(x.get("name") == "View" for x in j["nodes"])
        assert view == (name != "glTF"), f"camera of the view: {view}"
        assert view or "cameras" not in j, "a camera in the plain export"
        need = j.get("extensionsRequired", [])
        assert not need, f"requires {need}"  # one wall: nothing to instance
        return "with the view camera" if view else "no camera"
    if name.startswith("IFC"):
        schema = b[:2000].split(b"FILE_SCHEMA", 1)[1][:30]
        assert (b"IFC4X3" if name == "IFC 4.3" else b"IFC2X3") in schema, f"schema {schema}"
    return ""


class Stuck(Exception):
    """A state the next step needs did not come within the limit."""


def rec(check, ok, evidence):
    global bad
    bad += ok is False
    r = {"version": VER, "platform": "browser", "check": check, "result": {True: "pass", False: "fail", None: "info"}[ok], "evidence": str(evidence)[:700]}
    RES.write(json.dumps(r, ensure_ascii=False) + "\n")
    RES.flush()
    print(r["result"].upper(), check, "|", r["evidence"], flush=True)


bundle = WORK / "bundle"
if (REL / "manifest.json").exists():
    shutil.copytree(REL, bundle)
    rec("plain bundle from a branch run: no zip, no signature", None, REL)
else:
    z = REL / f"OpenConstructionDesign-v{VER}-web.zip"
    data = z.read_bytes()
    feed = json.loads((REL / "latest-web.json").read_text(encoding="utf-8"))
    h = hashlib.sha256(data).hexdigest()
    rec("zip matches latest-web.json", feed["version"] == VER and feed["zip"]["sha256"] == h and feed["zip"]["bytes"] == len(data), h)
    try:
        ln = Path(str(z) + ".minisig").read_text().splitlines()
        pk, sg = base64.b64decode(PUB), base64.b64decode(ln[1])
        assert sg[2:10] == pk[2:10], "other key"
        vk = VerifyKey(pk[10:])
        vk.verify(hashlib.blake2b(data, digest_size=64).digest() if sg[:2] == b"ED" else data, sg[10:])
        vk.verify(sg[10:] + ln[2].removeprefix("trusted comment: ").encode(), base64.b64decode(ln[3]))
        rec("minisign signature valid", True, ln[2])
    except Exception as e:
        rec("minisign signature valid", False, repr(e))
    zipfile.ZipFile(z).extractall(bundle)
man = json.loads((bundle / "manifest.json").read_text(encoding="utf-8"))
wrong = [f["path"] for f in man["files"] if hashlib.sha256((bundle / f["path"]).read_bytes()).hexdigest() != f["sha256"]]
rec("every file matches manifest.json", not wrong, wrong or f"{len(man['files'])} files")

srv, port = serve(bundle, WORK / "store")
threading.Thread(target=srv.serve_forever, daemon=True).start()
with sync_playwright() as p:
    c = p.chromium.launch_persistent_context(str(WORK / "profile"), channel="chrome", headless=True, accept_downloads=True,
        viewport={"width": 1600, "height": 1000}, args=["--use-angle=swiftshader", "--enable-unsafe-swiftshader",
        "--ignore-gpu-blocklist", "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"])
    g = c.pages[0]
    g.add_init_script("window.__linked = 0; const link = WebGL2RenderingContext.prototype.linkProgram; WebGL2RenderingContext.prototype.linkProgram = function (p) { window.__linked++; return link.call(this, p); }")
    errs, downloads, outside = [], [], []
    g.on("console", lambda m: m.type == "error" and "favicon" not in str(m.location) and errs.append(m.text[:200]))
    g.on("pageerror", lambda e: errs.append("pageerror " + str(e)[:200]))
    g.on("download", lambda d: downloads.append(d))
    g.on("request", lambda r: not r.url.startswith((f"http://127.0.0.1:{port}/", "data:", "blob:")) and outside.append(r.url))
    ev = g.evaluate
    cpu = float(os.environ.get("ACCEPT_CPU", "1"))
    c.new_cdp_session(g).send("Emulation.setCPUThrottlingRate", {"rate": cpu})
    rec("CPU throttling of the page", None, f"{cpu:g}x")

    # every step waits for what the editor shows, never for time: slow frames only make it slower
    def frames(n=3):
        ev("n => new Promise(r => { const f = () => --n ? requestAnimationFrame(f) : r(); requestAnimationFrame(f) })", n)

    def state():
        return json.loads(ev("T.ed.input_state()"))

    def until(what, pred, limit=60):
        t0 = time.monotonic()
        while not pred():
            if time.monotonic() - t0 > limit:
                raise Stuck(what)
            frames(2)

    def changed(what, act):
        before = g.screenshot()
        act()
        until(what, lambda: g.screenshot() != before)
        frames()

    def load():
        g.goto(f"http://127.0.0.1:{port}/host.html")
        g.wait_for_function("window.T && (T.ready || T.error)", timeout=180000)
        until("the first picture", lambda: ev("!!T.error || T.ed.first_frame_ms() > 0"))
        until("the host's draft read", lambda: ev("!!T.error || !!T.draftSent || !T.log.some(x => x.startsWith('read_file'))"))
        frames(5)

    def move(x, y):
        g.mouse.move(x, y); frames()

    def click(x, y):
        move(x, y); g.mouse.down(); g.mouse.up(); frames()  # held over slow frames it is a long press, not a click

    def key(k):
        g.keyboard.press(k); frames()

    def shot(n):
        g.screenshot(path=str(SHOTS / f"{n}.png"))

    def walls():
        return ev("JSON.parse(T.ed.counts()).wall")

    def loaded_walls():
        """Walls after a reload, read once, after the model has settled."""
        c = wait_model_loaded(lambda: (json.loads(ev("T.ed.counts()")), ev("T.log.length"), ev("!!T.draftSent")))
        return c["wall"]

    def line(i=1):
        return json.loads(ev(f"T.ed.wall_line({i})"))

    def two_clicks(y):
        click(570, y); until("the first point of the wall", lambda: state()["points"] >= 1)
        n = walls()
        move(800, y); click(970, y)
        until("the second point of the wall", lambda: state()["points"] >= 2 or walls() > n)
        key("Escape"); until("the wall in the model", lambda: walls() > n)
        key("Escape"); until("no tool armed", lambda: not state()["armed"])

    def draw():
        click(792, 534)  # "Start with a wall" on the start card
        until("the wall tool armed by the start card", lambda: state()["armed"])
        two_clicks(753)

    # the 3D picture: a card instead of the model, or a blank canvas, must not pass
    VIEW_3D = (270, 275, 1320, 770)  # the 3D canvas between the view bar and the floating bars

    def linked():
        return ev("window.__linked")

    def texts():
        return json.loads(ev("T.ed.screen()") or "{}").get("texts", [])

    def on_canvas(part):
        return [t for t in texts() if part in t["t"]]

    def still():
        """The picture of the page once two looks at it are the same."""
        last = [b""]
        def same():
            now = g.screenshot()
            ok, last[0] = now == last[0], now
            return ok
        until("the picture to stand still", same)
        return Image.open(io.BytesIO(last[0])).convert("RGB").crop(VIEW_3D)

    def wall_share(name):
        """Share of the canvas that turns blue when everything is selected: the wall that is drawn."""
        a = still()
        key("Control+a"); until("the wall selected in 3D", lambda: len(json.loads(ev("T.ed.selection()"))) == 1)
        b = still()
        b.save(SHOTS / f"{name}_selected.png")
        key("Escape"); until("nothing selected", lambda: not json.loads(ev("T.ed.selection()")))
        blue = sum(1 for p, q in zip(a.getdata(), b.getdata()) if q[2] - q[0] > 40 and p[2] - p[0] <= 40)
        return blue / (a.width * a.height)

    def look(name, label):
        shot(name)
        im = still()
        colours = len(im.getcolors(1 << 22))
        card = [t["t"] for t in on_canvas("unavailable")]
        share = wall_share(name)
        rec(label, not card and colours >= 12 and share > .05, f"wall pixels {share:.1%}, {colours} colours, card {card}; console {errs}")
        return share

    def palette(command):
        ev("T.ed.run_command('app.palette')"); frames(5)
        g.keyboard.type(command); frames(5); key("Enter"); frames(5)

    def check_3d():
        ev("T.ed.watch_screen(true)")
        key("Control+3"); until("the 3D view", lambda: json.loads(ev("T.ed.screen()") or "{}").get("view3d"))
        full = look("3d_1_wall", "3D shows the drawn wall")
        before = linked()
        palette("section box"); until("the section box panel", lambda: on_canvas("To (X, Y, Z)"))
        label = on_canvas("To (X, Y, Z)")[0]
        x_field = min((t for t in texts() if abs(t["y"] - label["y"]) < 6 and t["x"] > label["x"] + 5), key=lambda t: t["x"])
        click(x_field["x"] + x_field["w"] / 2, x_field["y"] + x_field["h"] / 2); frames(5)
        key("Control+a"); g.keyboard.type("2500"); frames(); key("Enter"); frames(10)
        cut = look("3d_2_section_cut", "a section cut in 3D keeps drawing the wall")
        rec("the section box takes off the wall beyond it", cut < .85 * full, f"wall pixels {full:.1%} whole, {cut:.1%} cut")
        rec("GL programs linked by the section cut", None, f"{linked() - before} more, {linked()} in all")
        palette("realistic"); frames(30)
        boxed = look("3d_3_realistic_cut", "a realistic section cut keeps drawing the wall")
        palette("section box"); until("the section box gone", lambda: not on_canvas("To (X, Y, Z)")); frames(30)
        frames(30)
        whole = look("3d_4_shadows", "3D with shadows on shows the wall")
        rec("the section box takes off the wall in the realistic style", boxed < .85 * whole, f"wall pixels {whole:.1%} whole, {boxed:.1%} cut")
        probe = ev("T.ed.shadow_probe()")
        rec("the sun shadow is drawn", "on: true" in probe and "drawn: 0" not in probe, probe)
        section_by_pointer()

    def grips():
        frames(8)
        return json.loads(ev("T.ed.section_grips()") or "{}")

    def pull(a, b):
        g.mouse.move(*a); frames(3); g.mouse.down(); frames(3)
        for k in range(1, 9):
            g.mouse.move(a[0] + (b[0] - a[0]) * k / 8, a[1] + (b[1] - a[1]) * k / 8); frames(2)
        g.mouse.up(); frames(10)

    def changed_pixels(a, b):
        return sum(1 for p, q in zip(a.getdata(), b.getdata()) if max(abs(i - j) for i, j in zip(p, q)) > 24)

    def section_by_pointer():
        """The handles pulled with the mouse, as a person does it; each pull must change the picture."""
        palette("section box"); until("the section box panel", lambda: on_canvas("To (X, Y, Z)"))
        here = grips()
        shot("sec_1_box_on")
        rec("six section handles are on the canvas", len([n for n in here if n != "plane"]) == 6, here)
        for n in ("x-", "x+", "y-", "y+", "z-", "z+"):
            here = grips()
            if n not in here:
                continue
            a, other = here[n], here[n[0] + ("+" if n[1] == "-" else "-")]
            before = still()
            pull(a, (a[0] + (other[0] - a[0]) * .6, a[1] + (other[1] - a[1]) * .6))
            after = still()
            if n == "x-":
                shot("sec_2_side_pulled")
            moved = changed_pixels(before, after)
            rec(f"the pull of the {n} handle cuts", moved > 300, f"{moved} pixels changed")
            key("Control+z"); frames(10)
        palette("section box"); until("the section box gone", lambda: not on_canvas("To (X, Y, Z)"))
        a = still()
        key("Control+a"); until("the wall selected", lambda: len(json.loads(ev("T.ed.selection()"))) == 1)
        b = still()
        key("Escape"); until("nothing selected", lambda: not json.loads(ev("T.ed.selection()")))
        blue = [k for k, (p, q) in enumerate(zip(a.getdata(), b.getdata())) if q[2] - q[0] > 40 and p[2] - p[0] <= 40]
        if not blue:
            rec("the section plane on a face", False, "no wall to click")
            return
        k = blue[len(blue) // 2]
        palette("section on a face"); click(VIEW_3D[0] + k % a.width, VIEW_3D[1] + k // a.width); frames(15)
        here = grips()
        shot("sec_3_plane_on_wall")
        rec("a clicked face takes the section plane", "plane" in here, here)
        if "plane" in here:
            before = still()
            x, y = here["plane"]
            pull((x, y), (x - 90, y + 90))
            one = changed_pixels(before, still())
            if one <= 300:
                here = grips()
                x, y = here["plane"]
                pull((x, y), (x + 90, y - 90))
            shot("sec_4_plane_pulled")
            moved = changed_pixels(before, still())
            rec("the pull of the face plane cuts", moved > 300, f"{moved} pixels changed")

    try:
        load()
        first = ev("T.ed.first_frame_ms()")
        shot("01_loaded")
        info = ev("""(()=>{const x=document.createElement('canvas').getContext('webgl2'),d=x&&x.getExtension('WEBGL_debug_renderer_info');return x?x.getParameter(d.UNMASKED_RENDERER_WEBGL):'no webgl2'})()""")
        rec("loads, no console errors", ev("T.error || null") is None and not errs, f"first picture {first:.0f} ms; errors {errs}")
        rec("headless renderer (software, so timing is not a product number)", None, info)
        rec("GL programs linked at the start", None, ev("window.__linked"))
        draw()
        w = walls()
        shot("02_wall_drawn")
        rec("draw a wall by hand", w == 1 and abs(abs(line()[2] - line()[0]) - 5) < .05, f"walls {w}, line {line() if w else None}")
        click(770, 753); until("the wall selected", lambda: len(json.loads(ev("T.ed.selection()"))) == 1)
        changed("the Length field opened", lambda: click(1470, 471))  # below the Weight block (2.0.3)
        was = line()
        key("Control+a"); g.keyboard.type("6000"); frames(); key("Enter")
        until("the new length", lambda: line() != was)
        l = line()
        shot("03_length_6000")
        rec("edit length to 6000 mm", abs(((l[2] - l[0]) ** 2 + (l[3] - l[1]) ** 2) ** .5 - 6) < .01, l)
        sel = json.loads(ev("T.ed.selection()"))
        click(570, 600); click(970, 600); frames(5)  # with the Wall tool on these two clicks would draw a wall
        rec("Enter in the length field only commits", len(sel) == 1 and walls() == 1, f"selected after Enter {sel}, walls after two clicks {walls()}")
        key("Escape"); key("Escape")
        n6 = line(); key("Control+z"); until("undo of the length", lambda: line() != n6); lu = line()
        key("Control+y"); until("redo of the length", lambda: line() != lu); lr = line()
        n = lambda q: round(((q[2] - q[0]) ** 2 + (q[3] - q[1]) ** 2) ** .5, 3)
        rec("undo and redo the length edit", n(lu) == 5.0 and n(lr) == 6.0 and walls() == 1, f"after undo {n(lu)} m, after redo {n(lr)} m, walls {walls()}")
        until("the autosaved draft", lambda: ev("T.saves > 0 && T.log[T.log.length - 1] === 'dirty:false'"))
        log = ev("T.log")
        rec("autosave sends the draft", ev("T.saves") > 0 and log[-1] == "dirty:false", f"saves {ev('T.saves')}, last messages {log[-3:]}")
        shot("04_saved")
        before = line()
        load()
        after = line() if loaded_walls() else None
        shot("05_reloaded")
        rec("reload keeps the wall and its length", after is not None and before == after, f"before {before}, after {after}")
        # a second, clean run for undo of a drawn wall: the store is emptied
        for f in (WORK / "store").iterdir():
            f.unlink()
        load(); draw()
        steps = [walls()]
        for k, want in (("Control+z", 0), ("Control+y", 1), ("Control+z", 0), ("Control+y", 1)):
            key(k); until(f"{k} to leave {want} walls", lambda: walls() == want); steps.append(walls())
        shot("06_undo_redo_wall")
        rec("undo and redo a drawn wall", steps == [1, 0, 1, 0, 1], f"walls after draw, undo, redo, undo, redo: {steps}; expected [1, 0, 1, 0, 1]")
        until("the autosaved draft", lambda: ev("T.log[T.log.length - 1] === 'dirty:false'"))
        load()
        try:
            nw = loaded_walls()
            rec("no duplicate walls after reload", nw == 1, f"walls after reload {nw}")
        except TimeoutError as e:
            rec("no duplicate walls after reload", False, str(e))
        shot("07_after_undo_reload")
        for f in (WORK / "store").iterdir():
            f.unlink()
        load(); draw()
        downloads.clear()
        def got(a, name):
            out = []
            for d in downloads[a:]:
                f = WORK / d.suggested_filename
                d.save_as(str(f)); b = f.read_bytes()
                _, ending, magic = EXPORTS[name]
                try:
                    assert d.suggested_filename.endswith(ending), f"file name is not {ending}"
                    assert magic is None or b.startswith(magic), f"starts with {b[:12]!r}"
                    say = opens(f)
                    say = "; ".join(x for x in (say, is_that_export(name, b)) if x)
                    ok = len(b) > 100
                except Exception as e:
                    say, ok = "WRONG FILE " + repr(e)[:150], False
                out.append((d.suggested_filename, len(b), ok, say))
            return out

        def export(name):
            a = len(downloads)
            row = 190 + 28 * EXPORTS[name][0]
            changed("the file menu", lambda: click(246, 20))
            changed("the export list", lambda: click(290, 190))
            if name == "IFC 4.3":
                shot("08_export_menu")
            changed(f"an answer to the {name} row", lambda: click(600, row))
            shot(f"09_{name.replace(' ', '')}")
            if name in ASKS_OPTIONS and len(downloads) == a:
                click(*MESH_EXPORT.get(name, MESH_EXPORT["STL"]))
            until(f"the {name} file", lambda: len(downloads) > a)
            frames(30)
            key("Escape"); key("Escape")
            out = got(a, name)
            rec(f"export {name} gives a file", len(out) == 1 and out[0][2], out or "no file")

        # file menu "Save as / Export" submenu; the mesh formats ask for options first
        for name in EXPORTS:
            export(name)
        # the status bar promises "two letters run a command": W, A with no tool on arms a straight wall tool
        # (it also gives the second wall that instancing needs)
        key("Escape"); key("Escape")
        click(570, 650); move(800, 650); click(970, 650); frames(5)
        idle = walls()
        key("Escape"); g.keyboard.type("w"); frames(); g.keyboard.type("a"); frames()
        until("the wall tool armed by typing WA", lambda: state()["armed"])
        arc = state()["arc"]
        if not arc:
            two_clicks(650)
        else:
            key("Escape")
        two = walls()
        lengths = [abs(line(i)[2] - line(i)[0]) for i in (1, 2)] if two == 2 else []
        shot("13_second_wall")
        rec("typed WA arms the straight wall tool", not arc and idle == 1 and two == 2 and all(abs(x - 5) < .05 for x in lengths),
            f"arc {arc}, walls before typing {idle}, after {two}, lengths {lengths}")
        said = "not checked: no second wall"
        if two == 2:
            a = len(downloads)
            changed("the file menu", lambda: click(246, 20))
            changed("the export list", lambda: click(290, 190))
            click(600, 190 + 28 * EXPORTS["Render scene instanced"][0])
            until("the instanced render scene file", lambda: len(downloads) > a)
            key("Escape"); key("Escape")
            said = "no file"
            if len(downloads) == a + 1:
                f = WORK / "instanced_two.glb"
                downloads[a].save_as(str(f))
                try:
                    opens(f)
                    said = glb_json(f.read_bytes()).get("extensionsRequired", [])
                except Exception as e:
                    said = "WRONG FILE " + repr(e)[:150]
        rec("instanced render scene of two walls requires GPU instancing", said == ["EXT_mesh_gpu_instancing"],
            f"{said}; wall lengths {lengths}")
        # what the browser cannot make must be grey or say why: looked at in the pictures
        changed("the file menu", lambda: click(246, 20))
        changed("the export list", lambda: click(290, 190))
        changed("the hover hint of the PDF row", lambda: move(600, 190 + 28 * 9)); shot("11_pdf_row")
        key("Escape"); key("Escape")
        changed("the XLSX window", lambda: key("Control+e")); shot("12_xlsx")
        key("Escape"); key("Escape")
        rec("PDF and XLSX: see pictures 11 and 12", None, "grey row or a reason in the status line")
        shot("10_after_exports")
        for f in (WORK / "store").iterdir():
            f.unlink()
        load(); draw(); check_3d()
    except (Stuck, Error) as e:
        last = log = "unknown"
        try:
            shot("99_stuck")
            log = ev("T.log.slice(-3)")
            last = state()
        except Exception as x:
            last = repr(x)[:200]
        what = f"waited for {e}" if isinstance(e, Stuck) else f"browser error {str(e)[:200]}"
        rec(what, False, f"picture 99_stuck; last state and status line: {last}; log {log}")
    rec("no request left localhost", not outside, outside[:3] or "none")
    rec("no console errors in the whole run", not errs, errs[:5])
    c.close()
srv.shutdown()
shutil.rmtree(WORK, ignore_errors=True)
sys.exit(1 if bad else 0)
