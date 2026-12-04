# SPDX-License-Identifier: AGPL-3.0-only
"""Writes bench/thumbs/<task id>.svg: the start model as a plan when the task has a fixture,
otherwise a card with the task title. Usage: python tools/bench_thumbs.py [bench dir]"""
import html, os, sys, tomllib

COL = {"structure": "#8a6d3b", "openings": "#3b6d8a", "furniture": "#6d3b8a", "equipment_mep": "#3b8a5a",
       "interiors": "#8a3b5a", "whole_project": "#3b4a8a", "editing": "#8a7a3b", "repair": "#8a3b3b"}


def plan(fx):
    els = fx.get("element", [])
    xs, ys = [], []
    for el in els:
        for a, b in (("x1", "y1"), ("x2", "y2"), ("x", "y")):
            if a in el and b in el:
                xs.append(el[a]); ys.append(el[b])
    if not xs:
        return None
    x0, y0, w, h = min(xs), min(ys), max(max(xs) - min(xs), 1), max(max(ys) - min(ys), 1)
    s = 240 / max(w, h)
    px = lambda x: 30 + (x - x0) * s
    py = lambda y: 30 + (y - y0) * s
    out = []
    for el in els:
        if el.get("level", 0) != 0:
            continue
        k = el.get("kind")
        if "x1" in el and k in ("wall", "beam"):
            sw = max(2, el.get("thickness", 0.1) * s) if k == "wall" else 2
            c = "#444" if k == "wall" else "#b66"
            out.append(f'<line x1="{px(el["x1"]):.1f}" y1="{py(el["y1"]):.1f}" x2="{px(el["x2"]):.1f}" y2="{py(el["y2"]):.1f}" stroke="{c}" stroke-width="{sw:.1f}"/>')
        elif "x" in el and "y" in el:
            out.append(f'<circle cx="{px(el["x"]):.1f}" cy="{py(el["y"]):.1f}" r="5" fill="#2a7"/>')
    return "".join(out)


def card(task, body, color):
    t = html.escape(task["title"])
    words, lines, cur = t.split(), [], ""
    for w in words:
        if len(cur) + len(w) > 22:
            lines.append(cur); cur = w
        else:
            cur = (cur + " " + w).strip()
    lines.append(cur)
    txt = "".join(f'<text x="150" y="{120 + 22 * i}" text-anchor="middle" font-size="18" fill="#fff">{l}</text>' for i, l in enumerate(lines[:4]))
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 300" role="img" aria-label="{t}">'
            f'<rect width="300" height="300" rx="12" fill="{color}"/>' + (body or "") + txt + '</svg>')


def main(root):
    os.makedirs(os.path.join(root, "thumbs"), exist_ok=True)
    n = 0
    for f in sorted(os.listdir(os.path.join(root, "tasks"))):
        if not f.endswith(".toml") or f == "split.toml":
            continue
        task = tomllib.load(open(os.path.join(root, "tasks", f), "rb"))
        color, body = COL.get(task.get("discipline"), "#555"), None
        base = task.get("base", "")
        if base.startswith("fixture:"):
            fx = tomllib.load(open(os.path.join(root, "fixtures", base[8:] + ".toml"), "rb"))
            body = plan(fx)
            if body:
                svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 300" role="img" aria-label="{html.escape(task["title"])}">'
                       f'<rect width="300" height="300" rx="12" fill="#f4f1ea"/>{body}</svg>')
                open(os.path.join(root, "thumbs", task["id"] + ".svg"), "w", encoding="utf-8").write(svg)
                n += 1
                continue
        open(os.path.join(root, "thumbs", task["id"] + ".svg"), "w", encoding="utf-8").write(card(task, None, color))
        n += 1
    print(n, "thumbs")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "bench")
