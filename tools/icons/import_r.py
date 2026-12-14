# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Copies the two icon styles of the R toolbar set into `assets/icons_r/<style>/<master>/<app name>.svg`.

usage: python tools/icons/import_r.py <icons source dir> [<assets dir>]
Styles: lines (outline), lines_active (outline plus accent body), solid_light, solid_dark.
Control glyphs (chevrons, check) stay with the old set: widgets tint them as one ink.
Run tools/icons/polish_r.py afterwards (badge discs, centred plus and close, paper-clip attach)."""
import json
import shutil
import sys
from pathlib import Path

SKIP = ("chevron-", "check")


def main(src: Path, out: Path) -> None:
    names = {}
    for man in (src / "manifest.json", src / "extra" / "manifest_extra.json"):
        for i in json.loads(man.read_text(encoding="utf-8"))["icons"]:
            names.setdefault(i["name"], i.get("app_icon") or i["name"])
    aliases = {}
    for man in (src / "manifest.json", src / "extra" / "manifest_extra.json"):
        aliases.update(json.loads(man.read_text(encoding="utf-8")).get("aliases", {}))
    layouts = {
        "lines": [("outline", (16, 20, 24, 32))],
        "lines_active": [("active", (16, 20, 24, 32))],
        "solid_light": [("solid/light", (16, 24, 32))],
        "solid_dark": [("solid/dark", (16, 24, 32))],
    }
    if out.exists():
        shutil.rmtree(out)
    n = 0
    for style, [(sub, masters)] in layouts.items():
        for m in masters:
            if not any((b / sub / str(m)).is_dir() for b in (src, src / "extra")):
                continue  # an optional master the set does not draw yet
            dst = out / style / str(m)
            dst.mkdir(parents=True, exist_ok=True)
            for base in (src, src / "extra"):
                for f in sorted((base / sub / str(m)).glob("*.svg")):
                    app = names.get(f.stem, f.stem)
                    if app.startswith(SKIP):
                        continue
                    shutil.copyfile(f, dst / f"{app}.svg")
                    n += 1
    lines_ = "".join(a + "=" + b + chr(10) for a, b in sorted(aliases.items()))
    (out / "aliases.txt").write_text(lines_, encoding="utf-8")
    print(n, "files,", len(aliases), "aliases")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2] if len(sys.argv) > 2 else "assets/icons_r"))
