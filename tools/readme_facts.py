# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Check the release number and the tool counts in README.md against the source tree.

The counts come from the command registry snapshot that `cargo test -p ddc-ai --test registry`
keeps equal to the catalog (`ddc tool list` prints the same tools).
Usage: python tools/readme_facts.py [--write] [--ref GIT_REF]
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SNAPSHOT = "crates/ai/tests/data/commands.v1.json"
LINE = re.compile(r"\d+ tools in version [\d.]+, \d+ that read the model and \d+ that change it")


def source(path: str, ref: str | None) -> str:
    if ref is None:
        return (ROOT / path).read_text(encoding="utf-8")
    return subprocess.run(["git", "show", f"{ref}:{path}"], cwd=ROOT, check=True, capture_output=True).stdout.decode("utf-8")


def sentence(ref: str | None) -> str:
    version = re.search(r'^version = "([^"]+)"', source("Cargo.toml", ref), re.M).group(1)
    tools = [c for c in json.loads(source(SNAPSHOT, ref))["commands"] if c["surface"] == "all"]
    read = sum(c["read_only"] for c in tools)
    return f"{len(tools)} tools in version {version}, {read} that read the model and {len(tools) - read} that change it"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true", help="put the current numbers into README.md")
    ap.add_argument("--ref", help="read the sources from this git revision instead of the working tree")
    a = ap.parse_args()
    readme = ROOT / "README.md"
    text = readme.read_text(encoding="utf-8")
    found = LINE.findall(text)
    if len(found) != 1:
        print(f"README.md: expected one tool count, found {len(found)}")
        return 1
    want = sentence(a.ref)
    if found[0] == want:
        print(f"ok: {want}")
        return 0
    if a.write:
        readme.write_text(text.replace(found[0], want), encoding="utf-8", newline="\n")
        print(f"written: {want}")
        return 0
    print(f"README.md says: {found[0]}\nthe source says: {want}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
