# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Release page text: which file is for whom, what to do with a system warning, what changed.

The changes come from the section of CHANGELOG.md with the version of the tag.
Usage: python tools/release_notes.py v1.6.1 [CHANGELOG.md] > notes.md
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

FILES = """## Which file to download
| Your computer | File |
|---|---|
| Windows 10/11 | the one ending in `-windows-x64.zip` |
| Linux | the one ending in `-linux-x64.tar.gz` |
| Linux on an ARM64 (aarch64) computer (beta) | the one ending in `-linux-arm64-beta.tar.gz` |
| Mac with Apple silicon (beta) | the one ending in `-macos-arm64-beta.tar.gz` |
| Mac with Intel (beta) | the one ending in `-macos-x64-beta.tar.gz` |

Unpack it anywhere and start `ddc-app`. No installation and no account needed.

## If the system warns you
- **Windows:** the program is not signed yet. Choose **More info**, then **Run anyway**.
- **Mac:** the beta is not signed and was not tested on a Mac. If it is blocked, run `xattr -dr com.apple.quarantine <folder>`.
- **Linux ARM64:** the beta is built by CI and was not tested on real ARM hardware yet. Please tell us how it runs on your device.
- GitHub shows the SHA-256 of every file in the list below, so you can check your download.
"""


def version(tag: str) -> str:
    return tag.removeprefix("v").split("-")[0]


def changes(changelog: str, ver: str) -> str:
    """Body of the `## <ver>` section, empty when there is none."""
    out, inside = [], False
    for line in changelog.splitlines():
        if line.startswith("## "):
            inside = line[3:].split(" ")[0] == ver
            continue
        if inside:
            out.append(line)
    return "\n".join(out).strip()


def notes(tag: str, changelog: str) -> str:
    lead = f"OpenConstructionDesign {tag}."
    if "-" in tag:
        lead = f"Test build {tag} for trying the editor. Not every automated test passes yet; please report problems you find."
    body = changes(changelog, version(tag))
    new = f"\n## What is new\n{body}\n" if body else ""
    return f"{lead}\n\n{FILES}{new}"


def main():
    log = Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "CHANGELOG.md"
    text = notes(sys.argv[1], log.read_text(encoding="utf-8"))
    sys.stdout.buffer.write(text.encode("utf-8"))


if __name__ == "__main__":
    main()
