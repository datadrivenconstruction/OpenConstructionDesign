# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2027 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Times the real program, two builds in turn, on one model (Windows, no packages).

  python tools/real_compare.py make  --app OLD.exe --model C:/tmp/walls20k.ddc
  python tools/real_compare.py run   --old OLD.exe --new NEW.exe --model C:/tmp/walls20k.ddc [--rounds 3]

`make` opens the older build with 20 000 demo walls and saves them, so that both builds can read
the file. `run` opens it in each build and does: open, hover, pan, select all, move (arrow key),
undo. The figure is what a person feels: how long the window does not answer. While a step runs
the window is asked for an answer every few milliseconds; `stall` is the longest wait, `held` the
sum of waits over 50 ms, `p50`/`p95` of all waits (hover and pan: the frame time).
Work a build does on a second thread does not count as a stall. Do not touch mouse or keyboard
while it runs; close other copies of the program; answer any start-up dialog before the first run.
"""
import argparse
import ctypes
import json
import statistics
import subprocess
import time
from ctypes import wintypes

u = ctypes.windll.user32
u.SendMessageTimeoutW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM,
                                  wintypes.UINT, wintypes.UINT, ctypes.c_void_p]
MOVE, MIDDLE_DOWN, MIDDLE_UP, LEFT_DOWN, LEFT_UP, WHEEL = 0x1, 0x20, 0x40, 0x2, 0x4, 0x800
CTRL, ENTER, ESC, RIGHT = 0x11, 0x0D, 0x1B, 0x27


class Ki(ctypes.Structure):
    _fields_ = [("vk", wintypes.WORD), ("scan", wintypes.WORD), ("flags", wintypes.DWORD),
                ("time", wintypes.DWORD), ("extra", ctypes.c_size_t), ("pad", ctypes.c_byte * 8)]


class Input(ctypes.Structure):
    _fields_ = [("type", wintypes.DWORD), ("ki", Ki)]


def text(s):
    for ch in s:
        for flags in (0x4, 0x4 | 0x2):
            i = Input(1, Ki(0, ord(ch), flags))
            u.SendInput(1, ctypes.byref(i), ctypes.sizeof(i))


def key(vk, ctrl=False):
    if ctrl:
        u.keybd_event(CTRL, 0, 0, 0)
    u.keybd_event(vk, 0, 0, 0)
    u.keybd_event(vk, 0, 2, 0)
    if ctrl:
        u.keybd_event(CTRL, 0, 2, 0)


def window_of(pid):
    found = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def each(h, _):
        owner, r = wintypes.DWORD(), wintypes.RECT()
        u.GetWindowThreadProcessId(h, ctypes.byref(owner))
        if owner.value == pid and u.IsWindowVisible(h) and u.GetWindowRect(h, ctypes.byref(r)):
            if r.right - r.left > 600:
                found.append(h)
        return True

    u.EnumWindows(each, 0)
    return found[0] if found else None


def ping(h):
    t = time.perf_counter()
    out = ctypes.c_size_t()
    u.SendMessageTimeoutW(h, 0, 0, 0, 0, 120_000, ctypes.byref(out))
    return (time.perf_counter() - t) * 1000


def watch(h, seconds, act=None):
    """Runs `act(k)` every step and pings until `seconds` of quiet end the step."""
    waits, k, start = [], 0, time.perf_counter()
    quiet_from = start
    while time.perf_counter() - quiet_from < seconds:
        if act and act(k):
            quiet_from = time.perf_counter()
        w = ping(h)
        waits.append(w)
        if w > 50:
            quiet_from = time.perf_counter()
        k += 1
        time.sleep(0.005)
        if time.perf_counter() - start > 900:
            break
    s = sorted(waits)
    return {"stall_ms": round(s[-1], 1), "held_ms": round(sum(w for w in s if w > 50), 1),
            "p50_ms": round(statistics.median(s), 2), "p95_ms": round(s[int(len(s) * 0.95)], 2)}


def start(app, args=()):
    p = subprocess.Popen([app, *args])
    end = time.time() + 600
    while time.time() < end:
        h = window_of(p.pid)
        if h:
            u.ShowWindow(h, 3)
            u.SetForegroundWindow(h)
            return p, h
        time.sleep(0.05)
    raise SystemExit(f"no window from {app}")


def centre(h):
    r = wintypes.RECT()
    u.GetWindowRect(h, ctypes.byref(r))
    return (r.left + r.right) // 2, (r.top + r.bottom) // 2


def steps(h):
    x, y = centre(h)

    def around(k, n=200):
        if k < n:
            u.SetCursorPos(x - 250 + (k % 50) * 10, y - 100 + (k // 50) * 50)
        return k < n

    def drag(k, n=100):
        if k == 0:
            u.SetCursorPos(x, y)
            u.mouse_event(MIDDLE_DOWN, 0, 0, 0, 0)
        elif k < n:
            u.SetCursorPos(x + (k % 40) * 5, y + (k % 20) * 3)
        elif k == n:
            u.mouse_event(MIDDLE_UP, 0, 0, 0, 0)
        return k <= n

    def once(do):
        def act(k):
            if k == 0:
                do()
            return False
        return act

    yield "hover", watch(h, 1.0, around)
    yield "pan", watch(h, 1.0, drag)
    u.SetCursorPos(x, y)
    yield "select_all", watch(h, 3.0, once(lambda: key(ord("A"), ctrl=True)))
    yield "move", watch(h, 5.0, once(lambda: key(RIGHT)))
    yield "undo", watch(h, 5.0, once(lambda: key(ord("Z"), ctrl=True)))


def one(app, model):
    p, h = start(app)
    try:
        watch(h, 3.0)
        key(ord("O"), ctrl=True)
        time.sleep(1.5)
        text(model.replace("/", "\\"))
        t = time.perf_counter()
        key(ENTER)
        time.sleep(0.5)
        h = window_of(p.pid) or h
        opened = watch(h, 5.0)
        opened["total_ms"] = round((time.perf_counter() - t - 5.0) * 1000)
        yield "open", opened
        u.SetForegroundWindow(h)
        key(ESC)
        yield from steps(h)
    finally:
        p.kill()
        p.wait()


def make(app, model):
    p, h = start(app, ["--walls", "20000"])
    try:
        time.sleep(5)
        ping(h)
        key(ord("S"), ctrl=True)
        time.sleep(2)
        text(model.replace("/", "\\"))
        key(ENTER)
        watch(h, 5.0)
        print("saved, check the file:", model)
    finally:
        p.kill()


def main():
    a = argparse.ArgumentParser()
    a.add_argument("mode", choices=["make", "run"])
    a.add_argument("--app")
    a.add_argument("--old")
    a.add_argument("--new")
    a.add_argument("--model", required=True)
    a.add_argument("--rounds", type=int, default=3)
    a.add_argument("--out", default="real_compare.jsonl")
    o = a.parse_args()
    if o.mode == "make":
        return make(o.app or o.old, o.model)
    got = {}
    for n in range(o.rounds):
        for who, app in (("old", o.old), ("new", o.new)):
            for step, figures in one(app, o.model):
                line = {"round": n, "build": who, "step": step, **figures}
                print(json.dumps(line), flush=True)
                with open(o.out, "a", encoding="utf-8") as f:
                    f.write(json.dumps(line) + "\n")
                got.setdefault((step, who), []).append(figures)
    print(f"\n{'step':12}{'figure':10}{'old':>10}{'new':>10}")
    for step in dict.fromkeys(s for s, _ in got):
        for fig in got[step, "old"][0]:
            m = [statistics.median(r[fig] for r in got[step, who]) for who in ("old", "new")]
            print(f"{step:12}{fig:10}{m[0]:10.1f}{m[1]:10.1f}")


if __name__ == "__main__":
    main()
