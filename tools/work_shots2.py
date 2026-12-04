# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the revisions of the ERP page as pictures. Exits red when a picture is missing."""
import json
import os
import shutil
import sqlite3
import subprocess
import sys

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/release/ddc-app.exe")
KEYS = ["wall/ext#1", "wall/ext#2"]
want = []


def ui(name, body, demo=""):
    f = f"shots/{name}.txt"
    want.append(f"shots/{name}.png")
    open(f, "w", encoding="utf8").write(body)
    env = dict(os.environ, DDC_ERP_DEMO=demo)
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True,
                           timeout=240, encoding="utf8", errors="replace", env=env)
        if r.returncode:
            open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        print(name, r.returncode, flush=True)
    except subprocess.TimeoutExpired:
        print(name, "timeout", flush=True)


ui("make", "size 1200x800\nscale 1\nlang en\ntheme light\nfit\n"
   "frames 4\nsave House.ddc\nshot make.png\n", "walls")
db = sqlite3.connect("shots/House.ddc")
walls = [r[0] for r in db.execute("SELECT id FROM wall ORDER BY id")]
print("walls", walls, flush=True)
if len(walls) != 2:
    sys.exit("no walls")
for i, k in zip(walls, KEYS):
    db.execute("DELETE FROM prop WHERE kind='wall' AND ref=? AND key='DDC_Identity.ElementKey'", (i,))
    db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?,'DDC_Identity.ElementKey',?,'')", (i, k))
UID = int(db.execute("SELECT value FROM meta WHERE key='project_uid'").fetchone()[0])
db.commit()
db.close()
json.dump({"erp_url": "https://erp.example", "project_id": "00000000-0000-4000-8000-000000000002", "project_uid": UID},
          open("shots/link.json", "w", encoding="utf8"))


def scene(tag, lang, theme, size, demo):
    shutil.copy("shots/House.ddc", f"shots/{tag}.ddc")
    ui(tag, f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nopen {tag}.ddc\nfit\nframes 6\nrun erp.panel\nframes 30\n"
       f"quiet\nframes 4\nshot {tag}.png\n", demo)


STATES = {"fresh": "x", "busy": "busy", "failed": "failed", "empty": "empty", "told": "list,pick,tint",
          "gone": "list,gone", "only": "list,tint,only", "untold": "list,untold", "without": "list,without",
          "none": "list,none", "hidden": "list,hide", "long": "list,long,pick", "end": "list,long,end", "ask": "ask", "askdiff": "list,untold,askdiff"}
for lang in ("en", "de", "es", "ar"):
    for st, demo in STATES.items():
        for theme in ("light", "dark"):
            scene(f"{lang}_{st}_{theme}", lang, theme, "1280x1400", demo)
for st in ("fresh", "told", "untold", "ask"):
    scene(f"ja_{st}", "ja", "light", "1280x1400", STATES[st])
for lang in ("en", "de", "ar"):
    scene(f"{lang}_narrow", lang, "light", "1024x1400", STATES["told"])
for f in os.listdir("shots"):
    if f.endswith(".ddc"):
        os.remove(f"shots/{f}")
lost = [w for w in want if not os.path.exists(w)]
print("missing", lost, flush=True)
sys.exit(1 if lost else 0)
