# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Next nightly preview tag for a commit.

  python tools/preview_tag.py <base version, e.g. 1.5.0> <sha>
  python tools/preview_tag.py --release <patch|minor|major> <sha> [--scheduled]

Prints GITHUB_OUTPUT lines: tag=v<base>-preview.<N> and skip=<reason or empty>.
Skips when the commit already carries a preview tag, or when the current Europe/Berlin time is
outside the publish window 16:25-07:35 (both ends inclusive, any day). N is the next free number.
With --release <patch|minor|major> <sha> [--scheduled] it prints the next stable tag after the highest
vX.Y.Z, its browser version X.Y.Z-web.1 and a skip reason: the schedule makes patch versions only,
inside the window, and only when main has commits since the last stable tag.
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


STABLE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")


def last_stable(tags):
    vers = [(tuple(map(int, m.groups())), t) for m, t in ((STABLE.match(t), t) for t in tags) if m]
    return max(vers)[1] if vers else None


def next_version(tags, bump):
    last = last_stable(tags)
    x, y, z = map(int, STABLE.match(last).groups()) if last else (0, 0, 0)
    return {"patch": "v%d.%d.%d" % (x, y, z + 1), "minor": "v%d.%d.0" % (x, y + 1), "major": "v%d.0.0" % (x + 1)}[bump]


def decide_release(tags, tags_at_sha, commits_since, bump, scheduled, now=None):
    """Returns (tag, web version, skip_reason). The schedule may only make patch versions."""
    tag = next_version(tags, bump)
    web = tag[1:] + "-web.1"
    if scheduled and bump != "patch":
        return tag, web, "minor and major versions are made only by hand"
    if not in_window(now):
        return tag, web, "outside the publish window 16:25-07:35 Europe/Berlin"
    if any(STABLE.match(t) for t in tags_at_sha):
        return tag, web, "commit already has a stable tag"
    if commits_since == 0:
        return tag, web, "no new commits on main since %s" % last_stable(tags)
    return tag, web, ""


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
    if "--release" in argv:
        # --release <patch|minor|major> <sha> [--scheduled]
        bump, sha = argv[argv.index("--release") + 1], argv[argv.index("--release") + 2]
        tags = _git("tag", "-l", "v*")
        last = last_stable(tags)
        since = int(_git("rev-list", "--count", "%s..%s" % (last, sha))[0]) if last else 1
        tag, web, skip = decide_release(tags, _git("tag", "--points-at", sha), since, bump, "--scheduled" in argv)
        print("tag=" + tag)
        print("web=" + web)
        print("skip=" + skip)
        return
    base, sha = argv
    tag, skip = decide(base, _git("tag", "-l", "v*"), _git("tag", "--points-at", sha))
    print("tag=" + tag)
    print("skip=" + skip)


if __name__ == "__main__":
    main(sys.argv[1:])
