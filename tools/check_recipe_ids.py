# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""F2: every work id of every recipe in a .ddcf library exists in the works DB id map.

usage: py -3 tools/check_recipe_ids.py <library.ddcf> <work_ids.csv>
ids: `cwicr:<rate_code>` (old code alias) or `<source_id>.<6 digits>`; resources are not checked.
Exit 1 and a list when an id is unknown.
"""
import csv, re, sys

def main(lib, ids):
    with open(ids, newline="", encoding="utf-8") as f:
        rows = [r for r in csv.DictReader(f) if r["status"] == "active"]
    work_ids = {r["work_id"] for r in rows}
    codes = {r["rate_code"] for r in rows}
    bad = []
    n = 0
    for no, line in enumerate(open(lib, encoding="utf-8"), 1):
        m = re.match(r'work\s+"[^"]*"\s+(\S+)', line)
        if not m:
            continue
        n += 1
        wid = m.group(1)
        ok = wid in work_ids or (wid.startswith("cwicr:") and wid[6:] in codes)
        if not ok:
            bad.append(f"{lib}:{no}: unknown work id {wid}")
    print(f"{n} work ids checked, {len(bad)} unknown")
    print("\n".join(bad))
    return 1 if bad else 0

if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:3]))
