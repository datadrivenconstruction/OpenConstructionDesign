# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Measured minutes of the CI test units: tools/ci_timing.json, read by tools/ci_shard.py.

  python tools/ci_timing.py <job log>... [--out tools/ci_timing.json] [--source TEXT]

Each log is the raw log of one `test ddc-app k/n` job of the gate (`gh api repos/<repo>/actions/jobs/<id>/logs`).
A unit is timed from the line `Running <kind> <name>` of its binary to its `test result:` line;
units are keyed as ci_shard.units names them, a lib unit by its first filter. Units of several
logs are added. Refresh the file from the shard logs of a green gate when the shards drift apart.
"""
import json
import os
import re
import sys
from datetime import datetime

import ci_shard

STAMP = re.compile(r"^\ufeff?(\d{4}-\d\d-\d\dT[\d:.]{8,17})Z ")


def stamp(line):
    m = STAMP.match(line)
    if not m:
        return None
    t = m.group(1)
    return datetime.fromisoformat(t[:26])


def parse(text):
    """{crate: {unit: {"s": seconds, "tests": passed}}} of one job log."""
    out, crate, cur = {}, None, None
    for line in text.splitlines():
        m = re.search(r"==== tests of (\S+) ====", line)
        if m:
            crate = m.group(1)
            continue
        m = re.search(r"Running (lib|test|bin) (\S+) ", line)
        if m:
            cur = {"kind": m.group(1), "name": m.group(2), "at": stamp(line), "args": None}
            continue
        if cur and cur["args"] is None and ".exe " in line and re.match(STAMP.pattern + r"\+ ", line):
            cur["args"] = line.split(".exe ", 1)[1].split()
            continue
        m = re.search(r"test result: \w+\. (\d+) passed.*finished in", line)
        if m and cur and crate in ci_shard.WEIGHTS and cur["at"] and stamp(line):
            args = cur["args"] or [""]
            # a split part starts with a sub-filter of its group (`ai::x::` of `ai::`): longest prefix wins
            hits = [(len(g[0]), k) for k, g in ci_shard.LIB_GROUPS.get(crate, {}).items() if args[0].startswith(g[0])]
            key = {"lib": max(hits)[1] if hits else "lib:rest", "bin": "bin:" + cur["name"]}.get(cur["kind"], cur["name"])
            u = out.setdefault(crate, {}).setdefault(key, {"s": 0, "tests": 0})
            u["s"] += round((stamp(line) - cur["at"]).total_seconds())
            u["tests"] += int(m.group(1))
            cur = None
    return out


def main(argv):
    out, source = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ci_timing.json"), ""
    paths = []
    it = iter(argv[1:])
    for a in it:
        if a == "--out":
            out = next(it)
        elif a == "--source":
            source = next(it)
        else:
            paths.append(a)
    if not paths:
        sys.exit(__doc__)
    res = {}
    for p in paths:
        with open(p, encoding="utf-8", errors="replace") as f:
            for crate, units in parse(f.read()).items():
                for k, v in units.items():
                    u = res.setdefault(crate, {}).setdefault(k, {"s": 0, "tests": 0})
                    u["s"] += v["s"]
                    u["tests"] += v["tests"]
    res = {"source": source, **{c: dict(sorted(u.items())) for c, u in sorted(res.items())}}
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(res, f, indent=1)
        f.write("\n")
    print(f"{out}: " + ", ".join(f"{c} {sum(x['s'] for x in u.values()) / 60:.1f} min {sum(x['tests'] for x in u.values())} tests"
                                 for c, u in res.items() if c != "source"))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
