# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throw-away: the same six screens in every language of crates/ui/data/i18n."""
import os
import subprocess
import sys

EXE = os.path.abspath(os.environ.get("EXE", "target/debug/ddc-app.exe"))
OUT = os.environ.get("OUT", "shots")
BIG = "en de fi hu ar fa he ja zh ko th hi".split()
RTL = "ar fa he ur".split()
os.makedirs(OUT, exist_ok=True)


def script(code, scale, chat_only=False):
    W, H = 1280, 800
    w, h = W / scale, H / scale
    right = w - 120
    px = 80 if scale == 1 else 60
    cx, cy = (3, 2) if scale == 1 else (1.5, 1)
    bx, by = (6, 4) if scale == 1 else (3, 2)
    s = f"size {W}x{H}\nscale {scale}\nlang {code}\ntheme light\nview {cx},{cy},{px}\nkey escape\n"
    s += "frames 6\nshot 1_main.png\n"
    s += f"run arch.wall\nat 0,0\nat {bx},0\nat {bx},{by}\nat 0,{by}\nat 0,0\nkey escape\nmode select\nat {bx / 2},0\nframes 6\n"
    if chat_only:
        return s + "ai-demo chat" + chr(10) + "frames 10" + chr(10) + "shot 4_chat.png" + chr(10)
    if scale != 1:
        s += f"tap {w - 20:.0f},230\nframes 6\n"
    s += "shot 2_props.png\n"
    s += f"scroll {right:.0f},{h / 2:.0f} 0,-400\nframes 4\nshot 2_props_b.png\n"
    s += "tap 20,230\nframes 6\nshot 3_tree.png\ntap 20,230\nframes 3\n"
    s += "settings interface\nframes 6\nshot 5_settings.png\nsettings ai\nframes 6\nshot 5_settings_ai.png\nkey escape\nframes 4\n"
    s += "run data.export_stl\nframes 6\nshot 6_export.png\nkey escape\nframes 4\n"
    s += "ai-demo chat\nframes 10\nshot 4_chat.png\n"
    return s


def go(code, scale, d, name, chat_only):
    f = f"{d}/{name}.txt"
    open(f, "w", encoding="utf8").write(script(code, scale, chat_only))
    try:
        r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=300, encoding="utf8", errors="replace", cwd=d)
        if r.returncode:
            open(f"{d}/{name}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
        return r.returncode
    except subprocess.TimeoutExpired:
        open(f"{d}/{name}.err", "w").write("timeout")
        return -1


def run(code, scale):
    tag = code + ("_x15" if scale != 1 else "")
    d = os.path.abspath(f"{OUT}/{tag}")
    os.makedirs(d, exist_ok=True)
    rc = go(code, scale, d, "all", False)
    rc2 = None
    if not os.path.exists(f"{d}/4_chat.png"):
        rc2 = go(code, scale, d, "chat", True)
    print(tag, rc, rc2, flush=True)


codes = os.environ["ONLY"].split() if os.environ.get("ONLY") else sorted(x for x in os.listdir("crates/ui/data/i18n") if os.path.isdir(f"crates/ui/data/i18n/{x}"))
part = int(sys.argv[1]) if len(sys.argv) > 1 else 0
parts = int(sys.argv[2]) if len(sys.argv) > 2 else 1
jobs = [(c, 1.0) for c in codes] + [(c, 1.5) for c in codes if c in BIG]
for i, (c, sc) in enumerate(jobs):
    if i % parts == part:
        run(c, sc)
