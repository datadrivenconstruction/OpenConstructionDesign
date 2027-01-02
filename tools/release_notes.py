# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Release page text: which file is for whom, what to do with a system warning, what changed.

The changes come from the section of CHANGELOG.md with the version of the tag.
Usage: python tools/release_notes.py v1.6.1 [CHANGELOG.md] [--assets names.txt] > notes.md
"""
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/datadrivenconstruction/OpenConstructionDesign"

# one row per file of a release, keyed by the endings tools/release_ready.py requires before publishing
ROWS = [
    ("-setup.exe", "**Windows 10 or 11**: the installer (start here)"),
    ("-windows-x64.zip", "Windows 10 or 11, without installation: unzip, then run `ddc-app.exe`"),
    ("-macos-arm64-beta.dmg", "**Mac with an Apple chip** (M1, M2, M3 or later), beta"),
    ("-macos-x64-beta.dmg", "**Mac with an Intel processor**, beta"),
    ("-linux-x64.tar.gz", "**Linux**, ordinary PC (x64): unpack, then run `./ddc-app`"),
    ("-linux-arm64-beta.tar.gz", "Linux on an ARM64 (aarch64) computer, beta"),
    ("-macos-arm64-beta.tar.gz", "Mac with an Apple chip, plain archive instead of the `.dmg`"),
    ("-macos-x64-beta.tar.gz", "Mac with Intel, plain archive instead of the `.dmg`"),
]

HELP = """To see which Mac you have: Apple menu > About This Mac. "Chip: Apple M..." is an Apple chip, "Processor: ... Intel" is Intel.
The web page [openconstructiondesign.com/download.html](https://openconstructiondesign.com/download.html) offers the same files.

## What you will see at the first start
The program is not code-signed yet, so Windows and macOS warn at the first start. Get the file only from this page or the website.
- **Windows:** the browser may ask whether to keep the download; keep it. Starting the file shows "Windows protected your PC" with an unknown publisher: choose **More info**, then **Run anyway**. This allows this one file; leave the protection of your computer switched on. If there is no **Run anyway** button (a work computer, or Smart App Control), Windows will not start unsigned programs there: use the [web editor](https://openconstructiondesign.com/demo/) instead. To update, close the program first, and any AI client that runs `ddc`.
- **Mac:** the beta is ad-hoc signed, not notarized. The release build checks the signature and starts the command-line tool on a Mac build machine; it does not open the window. Drag the app to Applications and open it. If it is blocked, choose **System Settings → Privacy & Security → Open Anyway**, or run `xattr -dr com.apple.quarantine /Applications/OpenConstructionDesign.app`.
- **Linux:** needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12 or later), an X11 or Wayland desktop and a graphics driver with Vulkan or OpenGL. If the window stays empty on Ubuntu: `sudo apt install mesa-vulkan-drivers`.
- **Linux AppImage:** where the files below include one ending in `.AppImage`, it is the Linux program in one file: `chmod +x` it, then start it. If it says that FUSE is missing, start it with `--appimage-extract-and-run`. The source of the libraries in its starter is the file ending in `-appimage-runtime-sources.tar.gz`.
- **Linux ARM64:** the beta is built by CI and was not tested on real ARM hardware yet. Please tell us how it runs on your device.

No account is needed. To check a download, compare its SHA-256 (shown beside each file below, and listed in `SHA256SUMS.txt`).
"""


def asset_name(tag: str, end: str) -> str:
    """The name release.yml gives the file with this ending."""
    if end == "-setup.exe":
        return f"OpenConstructionDesign-{tag.removeprefix('v')}-windows-x64-setup.exe"
    return f"OpenConstructionDesign-{tag.replace('/', '-')}{end}"


def files_table(tag: str, assets: list[str] | None = None) -> str:
    """The table of files; with `assets` (the names on the release) a file that is absent is an error."""
    names = [asset_name(tag, end) for end, _ in ROWS]
    if assets is not None:
        absent = sorted(set(names) - set(assets))
        if absent:
            raise SystemExit("the release lacks: " + ", ".join(absent))
    rows = "".join(f"| {who} | `{name}` |\n" for (_, who), name in zip(ROWS, names))
    return f"## Which file to download\n| Your computer | File |\n|---|---|\n{rows}\n{HELP}"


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


def highlights(body: str, tag: str) -> str:
    """The `### Highlights` of a section with a link to the whole list; a section without them stays whole."""
    head = "### Highlights\n"
    if not body.startswith(head):
        return body
    short = body[len(head) :].split("\n### ")[0].strip()
    # a heading of its own: the update window of the program reads the lines up to the next one
    return f"{short}\n\n## Full list\n[All changes of this version]({REPO}/blob/{tag}/CHANGELOG.md)"


def notes(tag: str, changelog: str, assets: list[str] | None = None) -> str:
    lead = f"OpenConstructionDesign {tag}."
    if "-" in tag:
        lead = f"Test build {tag} for trying the editor. Not every automated test passes yet; please report problems you find."
    body = highlights(changes(changelog, version(tag)), tag)
    new = f"\n## What is new\n{body}\n" if body else ""
    return f"{lead}\n\n{files_table(tag, assets)}{new}"


def main():
    args = sys.argv[1:]
    assets = None
    if "--assets" in args:  # a file with one asset name per line, e.g. from `gh release view --json assets`
        i = args.index("--assets")
        assets = Path(args[i + 1]).read_text(encoding="utf-8").split()
        del args[i : i + 2]
    log = Path(args[1]) if len(args) > 1 else ROOT / "CHANGELOG.md"
    text = notes(args[0], log.read_text(encoding="utf-8"), assets)
    sys.stdout.buffer.write(text.encode("utf-8"))


if __name__ == "__main__":
    main()
