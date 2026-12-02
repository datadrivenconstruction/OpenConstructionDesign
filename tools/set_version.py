# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Make the built version follow the release tag.

  python tools/set_version.py <tag, e.g. v1.6.0-preview.1>

Rewrites [workspace.package] version in Cargo.toml. The release workflow then runs
cargo update --workspace so Cargo.lock agrees and --locked still works.
"""
import re
import sys

TAG = re.compile(r"^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?)$")


def version_of(tag):
    m = TAG.match(tag)
    if not m:
        raise ValueError("not a release tag: " + tag)
    return m.group(1)


def apply(text, tag):
    ver = version_of(tag)
    out, n = re.subn(
        r'(\[workspace\.package\][^\[]*?\nversion\s*=\s*")[^"]*(")',
        lambda m: m.group(1) + ver + m.group(2),
        text,
        count=1,
    )
    if n != 1:
        raise ValueError("no [workspace.package] version")
    return out


if __name__ == "__main__":
    p = "Cargo.toml"
    src = open(p, encoding="utf-8", newline="").read()
    open(p, "w", encoding="utf-8", newline="").write(apply(src, sys.argv[1]))
