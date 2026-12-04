# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""python -m ocd_bench verify|summary <result files...>   (run from the bench/ folder)."""
import json
import sys

from . import recorder, stats


def load(paths):
    recs = []
    for p in paths:
        with open(p, encoding="utf-8") as f:
            for line in f:
                if line.strip():
                    recs.append(json.loads(line))
    return recs


def main(argv):
    if len(argv) < 3 or argv[1] not in ("verify", "summary"):
        print(__doc__)
        return 2
    recs = load(argv[2:])
    if argv[1] == "verify":
        bad = [(r.get("task_id"), recorder.validate(r)) for r in recs if recorder.validate(r)]
        for t, p in bad:
            print("BAD", t, "; ".join(p))
        print("%d records, %d bad" % (len(recs), len(bad)))
        return 1 if bad else 0
    print(json.dumps(stats.summarize(recs), indent=1, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
