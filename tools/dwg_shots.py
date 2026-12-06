# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the DWG export started from the AI card and from the sheets window, in en, de and ar."""
import json
import os
import subprocess

os.makedirs("shots", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
HEAD = "size 1280x800\nscale 1\nlang {l}\ntheme {t}\nframes 1\n"
for lang in ("en", "de", "ar"):
    tr = json.load(open(f"crates/ui/data/i18n/{lang}/dwg_export.json", encoding="utf8"))
    card = tr["ai.export_dwg.save"]
    allsh = json.load(open(f"crates/ui/data/i18n/{lang}/shv.json", encoding="utf8"))["shv.all_sheets"]
    btn = tr["sheets.print.dwg"].rstrip("…").strip()
    for theme in ("light", "dark"):
        body = {
            "card": f"sheet-demo canvas\ndwg-export many\nsave p_{lang}_{theme}.ddc\nai-demo pinned:dwg\nshot card_{lang}_{theme}_1.png\ntap-text {card}\nshot card_{lang}_{theme}_2.png\n",
            "sheets": f"sheet-demo print\ndwg-export many\nshot sheets_{lang}_{theme}_0.png\ntap-text {allsh}\nshot sheets_{lang}_{theme}_1.png\ntap-text {btn}\nshot sheets_{lang}_{theme}_2.png\n",
        }
        for kind, text in body.items():
            name = f"{kind}_{lang}_{theme}"
            f = f"shots/{name}.txt"
            open(f, "w", encoding="utf8").write(HEAD.format(l=lang, t=theme) + text)
            r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=200, encoding="utf8", errors="replace")
            print(name, r.returncode, flush=True)
            if True:
                open(f"shots/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
