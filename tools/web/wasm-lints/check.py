# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Calls that stop the browser editor: cargo clippy ... --message-format=short 2>&1 | python check.py
known.txt lists `<count> <file> <method>` that were looked at and cannot run in the page (a worker
thread's own code, headless runs, a branch behind cfg!). A call over its count is an error: use
ddc_model::process_id, temp_dir, recv_timeout or web_time, or list it with the reason in the commit."""
import collections
import re
import sys
from pathlib import Path

HIT = re.compile(r"^(\S+?):\d+:\d+: .*use of a disallowed method `(.+?)`")


def count(lines):
    seen = {l.strip() for l in lines if HIT.match(l)}
    return collections.Counter((m[1].replace("\\", "/"), m[2]) for m in map(HIT.match, seen))


def known(text):
    rows = [l.split(maxsplit=2) for l in text.splitlines() if l and not l.startswith("#")]
    return {(f, m): int(n) for n, f, m in rows}


def check(got, ok):
    return [f"{f}: {n} x {m}, {ok.get((f, m), 0)} known" for (f, m), n in sorted(got.items()) if n > ok.get((f, m), 0)]


if __name__ == "__main__":
    lines = sys.stdin.read().splitlines()
    broken = [l for l in lines if re.match(r"(\S+:\d+:\d+: )?error", l)]
    if broken or not any("Finished" in l for l in lines):
        sys.exit("the browser build does not compile\n" + "\n".join(broken or lines[-20:]))
    got = count(lines)
    if not got:
        sys.exit("no call found at all: the lint did not run")
    new = check(got, known(Path(__file__).with_name("known.txt").read_text(encoding="utf-8")))
    if new:
        sys.exit("these calls stop the browser editor:\n" + "\n".join(new))
    print(f"{sum(got.values())} known calls, none new")
