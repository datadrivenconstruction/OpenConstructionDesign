# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Fills the winget manifest templates: render.py <version> <sha256> <out dir>."""
import pathlib
import sys

ver, sha, out = sys.argv[1], sys.argv[2].upper(), pathlib.Path(sys.argv[3])
out.mkdir(parents=True, exist_ok=True)
here = pathlib.Path(__file__).parent
for t in here.glob("*.yaml.tmpl"):
    s = t.read_text(encoding="utf-8").replace("{{VERSION}}", ver).replace("{{SHA256}}", sha)
    (out / t.name.removesuffix(".tmpl")).write_text(s, encoding="utf-8", newline="\n")
