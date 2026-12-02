# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Next nightly preview tag for a commit.

  python tools/preview_tag.py <base version, e.g. 1.5.0> <sha>

Prints GITHUB_OUTPUT lines: tag=v<base>-preview.<N> and skip=<reason or empty>.
Skips when the commit already carries a preview tag. N is the next free number.
"""
import re
import subprocess
import sys


def next_tag(base, tags):
    pat = re.compile(r"^v%s-preview\.(\d+)$" % re.escape(base))
    nums = [int(m.group(1)) for m in map(pat.match, tags) if m]
    return "v%s-preview.%d" % (base, max(nums, default=0) + 1)


def has_preview(tags_at_sha):
    return any(re.match(r"^v.+-preview\.\d+$", t) for t in tags_at_sha)


def decide(base, all_tags, tags_at_sha):
    """Returns (tag, skip_reason); skip_reason is empty when a tag should be made."""
    tag = next_tag(base, all_tags)
    if has_preview(tags_at_sha):
        return tag, "commit already has a preview tag"
    return tag, ""


def _git(*args):
    out = subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout
    return out.split()


def main(argv):
    base, sha = argv
    tag, skip = decide(base, _git("tag", "-l", "v*"), _git("tag", "--points-at", sha))
    print("tag=" + tag)
    print("skip=" + skip)


if __name__ == "__main__":
    main(sys.argv[1:])
