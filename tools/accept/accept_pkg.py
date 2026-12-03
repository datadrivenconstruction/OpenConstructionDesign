# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Acceptance of one released desktop package: accept_pkg.py --version v1.6.0 --platform linux-x64
 --archive FILE --digest sha256:HEX --lua house.lua --validator validate_ifc.py --out DIR [--window]
One json line per check goes to DIR/results.jsonl. Exit 1 when a check failed."""
import argparse, hashlib, json, os, platform, shutil, subprocess, sys, tarfile, time, zipfile
from pathlib import Path

ap = argparse.ArgumentParser()
for a in ("version", "platform", "archive", "digest", "lua", "validator", "out"):
    ap.add_argument("--" + a, required=True)
ap.add_argument("--window", action="store_true")
ap.add_argument("--label", default="")
A = ap.parse_args()
OUT = Path(A.out).resolve()
OUT.mkdir(parents=True, exist_ok=True)
RES = (OUT / "results.jsonl").open("a", encoding="utf-8")
bad = 0
sys.stdout.reconfigure(encoding="utf-8", errors="replace")


def rec(check, ok, evidence):
    """ok: True, False, or None for a fact with no pass rule."""
    global bad
    bad += ok is False
    row = {"version": A.version, "platform": A.platform, "runner": A.label or platform.platform(),
           "check": check, "result": {True: "pass", False: "fail", None: "info"}[ok],
           "evidence": str(evidence)[:700]}
    RES.write(json.dumps(row, ensure_ascii=False) + "\n")
    RES.flush()
    print(row["result"].upper(), check, "|", row["evidence"], flush=True)


def run(*cmd, timeout=120):
    try:
        p = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, encoding="utf-8",
                           errors="replace", timeout=timeout, cwd=OUT)
        return p.returncode, p.stdout, p.stderr
    except Exception as e:  # a binary that cannot start is a result, not a crash of the test
        return -999, "", f"{type(e).__name__}: {e}"


def tail(e):
    return " ".join(e.split())[-400:]


arc = Path(A.archive)
h = hashlib.sha256(arc.read_bytes()).hexdigest()
rec("sha256 equals the digest GitHub lists", A.digest == f"sha256:{h}", h)

work = OUT / "pkg"
shutil.rmtree(work, ignore_errors=True)
if arc.suffix == ".zip":
    zipfile.ZipFile(arc).extractall(work)
else:
    with tarfile.open(arc) as t:
        t.extractall(work)
root = next(p for p in work.iterdir() if p.is_dir())
ext = ".exe" if os.name == "nt" else ""
ddc, app = root / f"ddc{ext}", root / f"ddc-app{ext}"
need = [ddc, app] + [root / n for n in ("LICENSE", "NOTICE", "README.md", "THIRD_PARTY_LICENSES.txt")]
rec("package files present", all(p.exists() for p in need), [p.name for p in sorted(root.iterdir())])
if ext == "":
    rec("binaries keep the run permission", all(os.access(p, os.X_OK) for p in (ddc, app)),
        [oct(p.stat().st_mode & 0o777) for p in (ddc, app)])
if sys.platform == "linux":
    f = OUT / "ldd_before.txt"  # written by the workflow before any package is installed
    t = f.read_text() if f.exists() else ""
    miss = [x.split()[0] for x in t.splitlines() if "not found" in x]
    rec("linked libraries found before installing anything", None if not t else not miss, miss or t[:60] or "not recorded")
if sys.platform == "darwin":
    for b in (ddc, app):
        c, o, e = run("codesign", "-dv", b)
        rec(f"{b.name}: code signature", None, tail(o + e))
        rec(f"{b.name}: file type", None, tail(run("file", b)[1]))

c, o, e = run(ddc, "--version")
rec("ddc --version", c == 0 and o.strip() == "ddc " + A.version.lstrip("v"), f"rc {c} {o.strip()} {tail(e)}")
c, o, e = run(ddc, "new", "empty.ddc", "--levels", "2", "--force")
rec("ddc new", c == 0 and (OUT / "empty.ddc").exists(), f"rc {c} {tail(e)}")
c, o, e = run(ddc, "run", "--new", Path(A.lua).resolve(), "--out", "house.ddc", "--force")
rec("ddc run builds the small house", c == 0 and (OUT / "house.ddc").exists(), f"rc {c} {tail(e)}")
for fmt in ("ifc", "ifc4", "ifc2x3"):
    f = f"house_{fmt}.ifc"
    c, o, e = run(ddc, "open", "house.ddc", "--export", fmt, f, "--force")
    ok = c == 0 and (OUT / f).exists()
    if ok:
        c2, o2, e2 = run(sys.executable, Path(A.validator).resolve(), f)
        ok = c2 == 0
        e = f"{(OUT / f).stat().st_size} bytes, validator rc {c2}: {tail(o2 + e2)[-160:]}"
    rec(f"export {fmt} and validate", ok, f"rc {c} {tail(e)}")
c, o, e = run(ddc, "open", "house.ddc", "--export", "pdf", "house.pdf", "--auto-sheets", "--force")
head = (OUT / "house.pdf").read_bytes()[:5] if (OUT / "house.pdf").exists() else b""
rec("export pdf (one plan sheet per level)", c == 0 and head == b"%PDF-", f"rc {c} {head!r} {tail(o + e)}")
c, o, e = run(ddc, "info", "house_ifc.ifc", "--json")
try:
    n = {k: v for k, v in json.loads(o)["levels"][0]["categories"].items()}
    cnt = {k: v["count"] for k, v in n.items()}
except Exception as x:
    cnt = f"{x}"
rec("reopen the IFC: 12 columns, 11 beams, 2 slabs", cnt == {"column": 12, "beam": 11, "slab": 2}, f"rc {c} {cnt} {tail(e)}")

c, o, e = run(app, "--help")
rec("ddc-app --help", c == 0, f"rc {c} {tail(e)}")
(OUT / "shot.txt").write_text("size 1600x1000\nlang en\ntheme light\nopen house.ddc\nfit\nshot offscreen_plan.png\n"
                              "run arch.wall\nshot offscreen_wall.png\nassert walls 0\n")
c, o, e = run(app, "--ui-shot", "shot.txt", "--no-recovery", timeout=300)
png = OUT / "offscreen_plan.png"
rec("offscreen editor picture (--ui-shot)", c == 0 and png.exists() and png.stat().st_size > 20000,
    f"rc {c} {png.stat().st_size if png.exists() else 0} bytes {tail(e)}")

if A.window:
    with (OUT / "window.log").open("wb") as lf:
        env = dict(os.environ, DDC_NO_RECOVERY="1", RUST_BACKTRACE="1")
        p = subprocess.Popen([str(app), "--no-recovery"], stdout=lf, stderr=subprocess.STDOUT, cwd=OUT, env=env)
        for t in range(30):
            time.sleep(1)
            if t == 24:
                shot = OUT / "window.png"
                if sys.platform == "linux":
                    r = run("import", "-window", "root", shot)
                    w = run("xwininfo", "-root", "-tree")[1]
                    (OUT / "windows.txt").write_text(w)
                elif sys.platform == "darwin":
                    r = run("screencapture", "-x", shot)
                else:
                    ps = ("Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[Windows.Forms.Screen]::PrimaryScreen.Bounds;"
                          "$i=New-Object Drawing.Bitmap $b.Width,$b.Height;[Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size);"
                          f"$i.Save('{shot}');Get-Process ddc-app | % {{ 'title=[' + $_.MainWindowTitle + '] responding=' + $_.Responding }}")
                    r = run("powershell", "-NoProfile", "-Command", ps)
                rec("window screenshot taken", shot.exists() and shot.stat().st_size > 20000, f"{r[0]} {r[1].strip()} {tail(r[2])}")
            if p.poll() is not None:
                break
        alive = p.poll() is None
        rc = p.poll()
        if alive:
            p.terminate()
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
    log = (OUT / "window.log").read_text(errors="replace")
    rec("app window runs 30 s", alive, f"exit {rc}; log: {tail(log)}")
    rec("no panic in the window log", "panicked" not in log, tail(log) or "empty log")
    if sys.platform == "linux":
        w = (OUT / "windows.txt").read_text() if (OUT / "windows.txt").exists() else ""
        rec("X window of the app exists", "ddc" in w.lower() or "openconstruction" in w.lower(), tail(w))
shutil.rmtree(work, ignore_errors=True)
sys.exit(1 if bad else 0)
