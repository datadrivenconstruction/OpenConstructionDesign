#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""py -3 assemble.py BUNDLE OUT : the site folder OUT/app = page files of ./app + the editor bundle (manifest.json in BUNDLE, or a web zip inside it) without .br/.gz."""
import hashlib, json, shutil, sys, zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
src, out = Path(sys.argv[1]), Path(sys.argv[2])
if not (src / "manifest.json").exists():
    zips = sorted(src.glob("OpenConstructionDesign-v*-web.zip"))
    assert zips, "no manifest.json and no web zip in " + str(src)
    src = src / "unzipped"
    zipfile.ZipFile(zips[-1]).extractall(src)
app = out / "app"
shutil.copytree(HERE / "app", app, dirs_exist_ok=True)
man = json.loads((src / "manifest.json").read_text(encoding="utf-8"))
ed = app / "editor"
for f in man["files"] + [{"path": "manifest.json"}]:
    dst = ed / f["path"]
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src / f["path"], dst)
bad = [f["path"] for f in man["files"] if hashlib.sha256((ed / f["path"]).read_bytes()).hexdigest() != f["sha256"]]
assert not bad, bad
page = (app / "index.html").read_text(encoding="utf-8")
assert f'const V = "{man["version"]}"' in page, "page pins another version than the bundle " + man["version"]
print("assembled", app, man["version"], len(man["files"]), "bundle files")
