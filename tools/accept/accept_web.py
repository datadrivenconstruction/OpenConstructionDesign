# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Browser edition acceptance: py -3 accept_web.py 1.6.1-web.1 DIR_WITH_RELEASE_FILES [SHOTS_DIR]
DIR is an unpacked bundle (manifest.json in it; the signature check is left out), or holds OpenConstructionDesign-v<version>-web.zip, its .minisig and latest-web.json. Nothing leaves localhost.
One json line per check: results/web_<version>.jsonl. Exit 1 when a check failed."""
import base64, hashlib, json, shutil, sys, threading, time, zipfile
from pathlib import Path
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "web"))
from opens import opens
from serve import serve
from settle import wait_model_loaded
from nacl.signing import VerifyKey
from playwright.sync_api import sync_playwright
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
    errs, downloads, outside = [], [], []
    g.on("console", lambda m: m.type == "error" and "favicon" not in str(m.location) and errs.append(m.text[:200]))
    g.on("pageerror", lambda e: errs.append("pageerror " + str(e)[:200]))
    g.on("download", lambda d: downloads.append(d))
    g.on("request", lambda r: not r.url.startswith((f"http://127.0.0.1:{port}/", "data:", "blob:")) and outside.append(r.url))
    ev = g.evaluate

    def load(wait=5):
        g.goto(f"http://127.0.0.1:{port}/host.html")
        g.wait_for_function("window.T && (T.ready || T.error)", timeout=180000)
        time.sleep(wait)

    def click(x, y):
        g.mouse.move(x, y); time.sleep(.3); g.mouse.down(); time.sleep(.12); g.mouse.up(); time.sleep(.7)

    def key(k, s=1.0):
        g.keyboard.press(k); time.sleep(s)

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

    def draw():
        click(792, 534)  # "Start with a wall" on the start card
        click(570, 753); g.mouse.move(800, 753); click(970, 753)
        key("Escape", .4); key("Escape", .4)

    load()
    first = ev("T.ed.first_frame_ms()")
    shot("01_loaded")
    info = ev("""(()=>{const x=document.createElement('canvas').getContext('webgl2'),d=x&&x.getExtension('WEBGL_debug_renderer_info');return x?x.getParameter(d.UNMASKED_RENDERER_WEBGL):'no webgl2'})()""")
    rec("loads, no console errors", ev("T.error || null") is None and not errs, f"first picture {first:.0f} ms; errors {errs}")
    rec("headless renderer (software, so timing is not a product number)", None, info)
    draw()
    w = walls()
    shot("02_wall_drawn")
    rec("draw a wall by hand", w == 1 and abs(abs(line()[2] - line()[0]) - 5) < .05, f"walls {w}, line {line() if w else None}")
    click(770, 753); time.sleep(.5); click(1470, 471); time.sleep(.5)  # Length field, below the Weight block (2.0.3)
    key("Control+a", .4); g.keyboard.type("6000", delay=60); key("Enter", 1.5)
    l = line()
    shot("03_length_6000")
    rec("edit length to 6000 mm", abs(((l[2] - l[0]) ** 2 + (l[3] - l[1]) ** 2) ** .5 - 6) < .01, l)
    sel = json.loads(ev("T.ed.selection()"))
    click(570, 600); click(970, 600)  # with the Wall tool on these two clicks would draw a wall
    rec("Enter in the length field only commits", len(sel) == 1 and walls() == 1, f"selected after Enter {sel}, walls after two clicks {walls()}")
    key("Escape", .4); key("Escape", .4)
    key("Control+z", 1.5); lu = line()
    key("Control+y", 1.5); lr = line()
    n = lambda q: round(((q[2] - q[0]) ** 2 + (q[3] - q[1]) ** 2) ** .5, 3)
    rec("undo and redo the length edit", n(lu) == 5.0 and n(lr) == 6.0 and walls() == 1, f"after undo {n(lu)} m, after redo {n(lr)} m, walls {walls()}")
    time.sleep(4)
    log = ev("T.log")
    rec("autosave sends the draft", ev("T.saves") > 0 and log[-1] == "dirty:false", f"saves {ev('T.saves')}, last messages {log[-3:]}")
    shot("04_saved")
    before = line()
    load()
    after = line() if walls() else None
    shot("05_reloaded")
    rec("reload keeps the wall and its length", after is not None and before == after, f"before {before}, after {after}")
    # a second, clean run for undo of a drawn wall: the store is emptied
    for f in (WORK / "store").iterdir():
        f.unlink()
    load(); draw(); time.sleep(3)
    steps = [walls()]
    for k in ("Control+z", "Control+y", "Control+z", "Control+y"):
        key(k, 2); steps.append(walls())
    shot("06_undo_redo_wall")
    rec("undo and redo a drawn wall", steps == [1, 0, 1, 0, 1], f"walls after draw, undo, redo, undo, redo: {steps}; expected [1, 0, 1, 0, 1]")
    time.sleep(3)
    load()
    try:
        nw = loaded_walls()
        rec("no duplicate walls after reload", nw == 1, f"walls after reload {nw}")
    except TimeoutError as e:
        rec("no duplicate walls after reload", False, str(e))
    shot("07_after_undo_reload")
    for f in (WORK / "store").iterdir():
        f.unlink()
    load(); draw(); time.sleep(3)
    downloads.clear()
    START = {"IFC 4.3": b"ISO-10303-21", "IFC 2x3": b"ISO-10303-21", "glTF": b"glTF", "STL": b"", "OBJ": b"PK", "STEP": b"ISO-10303-21", "3MF": b"PK"}

    def got(a, name):
        out = []
        for d in downloads[a:]:
            f = WORK / d.suggested_filename
            d.save_as(str(f)); b = f.read_bytes()
            try:
                say = opens(f)
            except Exception as e:
                say = "DOES NOT OPEN " + repr(e)[:150]
            out.append((d.suggested_filename, len(b), len(b) > 100 and b.startswith(START[name]) and not say.startswith("DOES NOT"), say))
        return out

    tried = {}
    # file menu "Save as / Export" submenu, in the order shown; the mesh formats ask for options first
    # a click can fall into a long frame of the software renderer and be lost: one retry, named in the evidence
    for i, name in enumerate(START):
        a = len(downloads)
        for attempt in (1, 2):
            click(246, 20); click(290, 190)
            if i == 0 and attempt == 1:
                shot("08_export_menu")
            click(600, 190 + 28 * (i + 2 * (i >= 3)))
            time.sleep(2)
            shot(f"09_{name.replace(' ', '')}" + ("_retry" if attempt == 2 else ""))
            if i >= 3 and len(downloads) == a:
                click(*MESH_EXPORT.get(name, MESH_EXPORT["STL"])); time.sleep(3)
                shot(f"09_{name}_pressed" + ("_retry" if attempt == 2 else ""))
            key("Escape", .4); key("Escape", .4)
            if len(downloads) > a:
                break
        tried[name] = got(a, name)
        if attempt == 2:
            tried[name] = [(f + " (second try)", n, ok, say) for f, n, ok, say in tried[name]]
    for name, v in tried.items():
        rec(f"export {name} gives a file", len(v) == 1 and v[0][2], v or "no file")
    # what the browser cannot make must be grey or say why: looked at in the pictures
    click(246, 20); click(290, 190); g.mouse.move(600, 190 + 28 * 9); time.sleep(1.5); shot("11_pdf_row")
    key("Escape", .4); key("Escape", .4)
    key("Control+e", 1.5); shot("12_xlsx")
    key("Escape", .4); key("Escape", .4)
    rec("PDF and XLSX: see pictures 11 and 12", None, "grey row or a reason in the status line")
    shot("10_after_exports")
    rec("no request left localhost", not outside, outside[:3] or "none")
    rec("no console errors in the whole run", not errs, errs[:5])
    c.close()
srv.shutdown()
shutil.rmtree(WORK, ignore_errors=True)
sys.exit(1 if bad else 0)
