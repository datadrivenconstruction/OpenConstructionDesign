# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the ERP revisions panel on a house that is in the model, at scale 2. Exits red when the picture is missing."""
import json
import os
import shutil
import sqlite3
import subprocess
import sys

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/release/ddc-app.exe")
SIZE = "3200x2000"
HOUSE = os.path.abspath("shots/House.ddc").replace("\\", "/")


def ui(name, body, demo=""):
    f = f"shots/{name}.txt"
    open(f, "w", encoding="utf8").write(body)
    r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=900,
                       encoding="utf8", errors="replace", env=dict(os.environ, DDC_ERP_DEMO=demo))
    open(f"shots/{name}.out", "w", encoding="utf8").write(str(r.returncode) + r.stdout[-2000:] + r.stderr[-2500:])
    print(name, r.returncode, flush=True)


ui("make", f"size 1600x1000\nscale 1\nlang en\ntheme light\nframes 12\nai-demo build\nai-wait 30\nai-apply\nframes 20\n"
   f"save {HOUSE}\nshot make.png\n")
db = sqlite3.connect("shots/House.ddc")
# the two longest walls of the ground floor stand for the added and the changed element of revision 3
rows = db.execute("SELECT id FROM wall WHERE level=(SELECT MIN(level) FROM wall) "
                  "ORDER BY (bx-ax)*(bx-ax)+(by-ay)*(by-ay) DESC LIMIT 2").fetchall()
if len(rows) != 2:
    sys.exit("no walls")
for (i,), k in zip(rows, ["wall/ext#1", "wall/ext#2"]):
    db.execute("DELETE FROM prop WHERE kind='wall' AND ref=? AND key='DDC_Identity.ElementKey'", (i,))
    db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?,'DDC_Identity.ElementKey',?,'')", (i, k))
uid = int(db.execute("SELECT value FROM meta WHERE key='project_uid'").fetchone()[0])
db.commit()
db.close()
json.dump({"erp_url": "https://erp.example", "project_id": "00000000-0000-4000-8000-000000000002", "project_uid": uid},
          open("shots/link.json", "w", encoding="utf8"))
for tag, demo in (("told", "list,pick,tint"), ("only", "list,tint,only")):
    shutil.copy("shots/House.ddc", f"shots/{tag}.ddc")
    ui(f"en_{tag}", f"size {SIZE}\nscale 2\nlang en\ntheme light\nopen {tag}.ddc\nfit\nframes 6\nrun erp.panel\n"
       f"frames 30\nquiet\nframes 4\nshot en_{tag}.png\n", demo)
    os.remove(f"shots/{tag}.ddc")
lost = [t for t in ("told", "only") if not os.path.exists(f"shots/en_{t}.png")]
print("missing", lost, flush=True)
sys.exit(1 if lost else 0)
