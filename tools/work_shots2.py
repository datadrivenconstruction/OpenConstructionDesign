# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the ERP answer list as pictures."""
import json
import os
import shutil
import sqlite3
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
EX = json.load(open("crates/app/data/erp_return/erp-return.example.json", encoding="utf8"))
KEYS = ["wall/ext#1", "wall/ext#2", "door/d#2", "window/w#4"]


def ui(name, body, demo=""):
    f = f"shots/{name}.txt"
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


ui("make", "size 1200x800\nscale 1\nlang en\ntheme light\nfit\nmode wall\nat 0,0\nat 6,0\nat 6,4\nat 0,4\nkey escape\nframes 4\nsave House.ddc\nshot make.png\n")
for p in ("House", "Other"):
    shutil.copy("shots/House.ddc", f"shots/{p}.ddc") if p != "House" else None
db = sqlite3.connect("shots/House.ddc")
walls = [r[0] for r in db.execute("SELECT id FROM wall ORDER BY id")]
print("walls", walls, flush=True)
for i, k in zip(walls, KEYS):
    db.execute("DELETE FROM prop WHERE kind='wall' AND ref=? AND key='DDC_Identity.ElementKey'", (i,))
    db.execute("INSERT INTO prop(kind,ref,key,value,unit) VALUES ('wall',?,'DDC_Identity.ElementKey',?,'')", (i, k))
db.commit()
db.close()
LONG = json.loads(json.dumps(EX))
name = "Brickwork of the outer wall with a very long description " * 12
LONG["works"] = [dict(LONG["works"][0], id=f"w{i}", text=f"{i} {name}", state=s)
                 for i, s in enumerate(["planned", "ready", "in_work", "done", "accepted", "blocked"] * 10)]


def scene(tag, lang, theme, size, demo, answer=EX, model="House"):
    m = f"shots/{tag}.ddc"
    shutil.copy(f"shots/{model}.ddc", m)
    if answer is not None:
        json.dump(answer, open(m + ".erp-answer.json", "w", encoding="utf8"))
    ui(tag, f"size {size}\nscale 1\nlang {lang}\ntheme {theme}\nopen {tag}.ddc\nframes 6\nrun erp.answer\nframes 30\nquiet\nframes 4\nshot {tag}.png\n", demo)


STATES = ["works", "schedule", "questions", "requests", "answers", "changes", "documents", "products"]
for lang, theme in (("en", "light"), ("de", "dark"), ("es", "light"), ("ar", "dark"), ("ja", "light")):
    scene(f"{lang}_empty", lang, theme, "1280x800", "", None)
    scene(f"{lang}_works", lang, theme, "1280x800", "works,tint,pick")
    scene(f"{lang}_refused", lang, theme, "1280x800", "works,refused")
    scene(f"{lang}_narrow", lang, theme, "900x700", "questions,pick")
    scene(f"{lang}_changes", lang, theme, "1280x800", "changes,pick")
for v in STATES:
    scene(f"en_{v}_dark", "en", "dark", "1280x800", f"{v},pick")
    scene(f"de_{v}", "de", "light", "1280x800", f"{v},pick")
    scene(f"ar_{v}", "ar", "light", "1280x800", f"{v},pick")
scene("en_only", "en", "light", "1280x800", "works,tint,only,pick")
scene("en_hidden", "en", "light", "1280x800", "works,hide")
scene("en_long", "en", "light", "1280x800", "works,tint,pick", LONG)
scene("ar_long", "ar", "light", "1280x800", "works,tint,pick", LONG)
scene("de_long", "de", "dark", "1280x800", "works,tint,pick", LONG)
NONE = {k: v for k, v in EX.items() if k != "works"}
scene("en_untold", "en", "light", "1280x800", "works", NONE)
scene("en_none", "en", "light", "1280x800", "works", dict(EX, works=[]))
for f in os.listdir("shots"):
    if f.endswith(".ddc"):
        os.remove(f"shots/{f}")
