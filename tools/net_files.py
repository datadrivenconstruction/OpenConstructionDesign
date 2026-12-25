#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""The files of tools/net_files.txt: from the folder $DDC_NET_CACHE when it holds them, else downloaded.

  python tools/net_files.py get <url> <dest> [sha256]  one file; a url that is not listed needs its sha256
  python tools/net_files.py fill <dir> <group>...      every file of the groups, named by its sha256

A server that does not answer is asked again after 5, 20 and 60 seconds. Whatever the source, a file
counts only with the listed sha256: another content ends 1 at once, a missing file after the last try.
"""
import hashlib
import http.client
import os
import sys
import time
import urllib.error
import urllib.request

LIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "net_files.txt")
PAUSES = (5, 20, 60)


class Failed(Exception):
    pass


class Down(Failed):
    """The server did not answer, not even the last time."""


def listed(path=LIST):
    """[(group, sha256, url)]"""
    with open(path, encoding="utf-8") as f:
        return [tuple(line.split()) for line in f if line.strip() and not line.startswith("#")]


def read_url(url):
    with urllib.request.urlopen(url, timeout=120) as r:
        return r.read()


def download(url, sha, read=read_url, sleep=time.sleep, pauses=PAUSES):
    for pause in (*pauses, None):
        try:
            data = read(url)
            break
        except (OSError, http.client.HTTPException) as e:
            gone = isinstance(e, urllib.error.HTTPError) and e.code < 500 and e.code not in (408, 429)
            if gone or pause is None:
                raise (Failed if gone else Down)(f"cannot fetch {url}: {e}") from e
            print(f"{url}: {e}; again in {pause} s", file=sys.stderr, flush=True)
            sleep(pause)
    got = hashlib.sha256(data).hexdigest()
    if got != sha:
        raise Failed(f"{url} does not match the pinned sha256 {sha}: {got}")
    return data


def write(path, data):
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    part = f"{path}.{os.getpid()}.part"
    with open(part, "wb") as f:
        f.write(data)
    os.replace(part, path)


def cached(folder, sha):
    """The bytes of a kept file, or None when it is missing or damaged."""
    try:
        with open(os.path.join(folder, sha), "rb") as f:
            data = f.read()
    except OSError:
        return None
    return data if hashlib.sha256(data).hexdigest() == sha else None


def get(url, dest, sha=None, **how):
    shas = [s for _, s, u in listed() if u == url] or ([sha] if sha else [])
    if not shas:
        raise Failed(f"{url} is not listed in tools/net_files.txt")
    folder = os.environ.get("DDC_NET_CACHE")
    data = cached(folder, shas[0]) if folder else None
    write(dest, data if data is not None else download(url, shas[0], **how))


def fill(folder, groups, **how):
    """Fetches what is missing. Every host is asked once before any is asked again, so that one that hangs
    does not use up the time of the others; ends in Failed when a file is still missing."""
    todo = [(s, u) for g, s, u in listed() if g in groups and cached(folder, s) is None]
    failed = []
    for pauses in ((), PAUSES):
        later, down = [], set()
        for sha, url in todo:
            host = url.split("/")[2]
            if host in down:
                later.append((sha, url, f"not asked, {host} is down: {url}"))
                continue
            try:
                write(os.path.join(folder, sha), download(url, sha, pauses=pauses, **how))
                print(f"fetched {url}", flush=True)
            except Down as e:
                down.add(host)
                later.append((sha, url, str(e)))
            except Failed as e:
                failed.append(str(e))
        todo = [(s, u) for s, u, _ in later]
    failed += [why for _, _, why in later]
    if failed:
        raise Failed("\n".join(["files missing:", *failed]))


def main(argv):
    try:
        if len(argv) in (3, 4) and argv[0] == "get":
            get(*argv[1:])
        elif len(argv) >= 3 and argv[0] == "fill":
            fill(argv[1], argv[2:])
        else:
            sys.exit(__doc__)
    except Failed as e:
        sys.exit(str(e))


if __name__ == "__main__":
    main(sys.argv[1:])
