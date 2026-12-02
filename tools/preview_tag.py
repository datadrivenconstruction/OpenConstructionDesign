# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Next nightly preview tag for a commit.

  python tools/preview_tag.py <base version, e.g. 1.5.0> <sha> [--stable]

Prints GITHUB_OUTPUT lines: tag=v<base>-preview.<N> and skip=<reason or empty>.
Skips when the commit already carries a preview tag, or when the current Europe/Berlin time is
outside the publish window 16:25-07:35 (both ends inclusive, any day). N is the next free number.
With --stable the tag is v<base>, or the next patch after the highest stable tag once v<base> exists;
it is made only on a manual dispatch with stable=true, never by the schedule.
"""
import re
import subprocess
import sys
from datetime import datetime, time
from zoneinfo import ZoneInfo

WINDOW_START = time(16, 25)
WINDOW_END = time(7, 35)
TZ = "Europe/Berlin"


def in_window(now=None):
    """True when `now` (default: current time) is inside the publish window in Berlin local time."""
    t = (now or datetime.now(ZoneInfo(TZ))).astimezone(ZoneInfo(TZ)).time().replace(second=0, microsecond=0)
    return t >= WINDOW_START or t <= WINDOW_END


def next_tag(base, tags):
    pat = re.compile(r"^v%s-preview\.(\d+)$" % re.escape(base))
    nums = [int(m.group(1)) for m in map(pat.match, tags) if m]
    return "v%s-preview.%d" % (base, max(nums, default=0) + 1)


def next_stable(base, tags):
    if "v" + base not in tags:
        return "v" + base
    vers = [tuple(map(int, m.groups())) for m in (re.match(r"^v(\d+)\.(\d+)\.(\d+)$", t) for t in tags) if m]
    x, y, z = max(vers)
    return "v%d.%d.%d" % (x, y, z + 1)


def decide_stable(base, all_tags, tags_at_sha, now=None):
    tag = next_stable(base, all_tags)
    if not in_window(now):
        return tag, "outside the publish window 16:25-07:35 Europe/Berlin"
    if any(re.match(r"^v\d+\.\d+\.\d+$", t) for t in tags_at_sha):
        return tag, "commit already has a stable tag"
    return tag, ""


def has_preview(tags_at_sha):
    return any(re.match(r"^v.+-preview\.\d+$", t) for t in tags_at_sha)


def decide(base, all_tags, tags_at_sha, now=None):
    """Returns (tag, skip_reason); skip_reason is empty when a tag should be made."""
    tag = next_tag(base, all_tags)
    if not in_window(now):
        return tag, "outside the publish window 16:25-07:35 Europe/Berlin"
    if has_preview(tags_at_sha):
        return tag, "commit already has a preview tag"
    return tag, ""


def _git(*args):
    out = subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout
    return out.split()


def main(argv):
    stable = "--stable" in argv
    base, sha = [a for a in argv if a != "--stable"]
    tag, skip = (decide_stable if stable else decide)(base, _git("tag", "-l", "v*"), _git("tag", "--points-at", sha))
    print("tag=" + tag)
    print("skip=" + skip)


if __name__ == "__main__":
    main(sys.argv[1:])
