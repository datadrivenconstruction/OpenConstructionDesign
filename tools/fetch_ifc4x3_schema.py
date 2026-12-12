#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Fetches the IFC4X3 ADD2 EXPRESS schema (buildingSMART, CC BY-ND 4.0) for tests and generators.

The file is not stored in the repository. Pinned by commit and SHA-256; cached at
crates/io/data/ifc/ (git-ignored) or at $DDC_IFC4X3_EXP when set. Exit code 0 when the file is
present and verified; 1 with a clear message when it cannot be fetched or does not match.

    python tools/fetch_ifc4x3_schema.py [--print-path]
"""
import hashlib, os, sys, urllib.request

NAME = "IFC4X3_ADD2_DEV_20260526.exp"
COMMIT = "49101e4091ce47cc3bbc2d9defd56d04cd1a0757"
URL = f"https://raw.githubusercontent.com/buildingSMART/Standards-builds/{COMMIT}/IFC/DEV/IFC4_3/HTML/{NAME}"
SHA256 = "53b77fc9aa28f8ddf78abdde3978f9ee51ed3a1efdbf25a21e07ff20f17cc5ba"


def target():
    env = os.environ.get("DDC_IFC4X3_EXP")
    if env:
        return env
    here = os.path.dirname(os.path.abspath(__file__))
    return os.path.join(here, "..", "crates", "io", "data", "ifc", NAME)


def ok(path):
    try:
        with open(path, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest() == SHA256
    except OSError:
        return False


def main():
    path = os.path.normpath(target())
    if not ok(path):
        try:
            with urllib.request.urlopen(URL, timeout=60) as r:
                data = r.read()
        except Exception as e:
            sys.exit(f"cannot fetch the IFC4X3 schema (offline?): {e}\n  from {URL}\n  or place the file at {path} (sha256 {SHA256})")
        if hashlib.sha256(data).hexdigest() != SHA256:
            sys.exit(f"the IFC4X3 schema downloaded from {URL} does not match the pinned sha256 {SHA256}")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        tmp = path + ".part"
        with open(tmp, "wb") as f:
            f.write(data)
        os.replace(tmp, path)
    if "--print-path" in sys.argv:
        print(path)


if __name__ == "__main__":
    main()
