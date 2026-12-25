# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Draw the README buttons and diagrams as SVG with outlined text.

GitHub serves SVG as plain images, where web fonts do not load, so all text becomes paths of the
editor's own interface font. Colours are those of openconstructiondesign.com.
Usage: python tools/readme_art.py   (needs fonttools and uharfbuzz)
"""
from pathlib import Path

import uharfbuzz as hb
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/images/readme"
FONTS = ROOT / "crates/ui/assets/fonts"

LIGHT = dict(ink="#16181B", ink2="#44484F", ink3="#676C74", line="#D5D5D0", card="#FBFBFA", raised="#FFFFFF",
             sunk="#F0F0ED", accent="#E45128", solid="#16181B", on_solid="#F7F7F5", on_solid2="#A9ADB3",
             solid_icon="#FF7A45", ok="#18875A")
DARK = dict(ink="#F0F0ED", ink2="#B9BDC3", ink3="#90959D", line="#3B4048", card="#15191F", raised="#1C2128",
            sunk="#22272E", accent="#FF7A45", solid="#F0F0ED", on_solid="#16181B", on_solid2="#5E636B",
            solid_icon="#C8441F", ok="#3FB37F")


class Face:
    def __init__(self, name):
        path = FONTS / f"DDCSans-{name}.ttf"
        self.tt = TTFont(path)
        self.glyphs = self.tt.getGlyphSet()
        self.order = self.tt.getGlyphOrder()
        self.upem = self.tt["head"].unitsPerEm
        self.hb = hb.Font(hb.Face(path.read_bytes()))

    def shape(self, text):
        buf = hb.Buffer()
        buf.add_str(text)
        buf.guess_segment_properties()
        hb.shape(self.hb, buf)
        return list(zip(buf.glyph_infos, buf.glyph_positions))

    def width(self, text, size):
        return sum(p.x_advance for _, p in self.shape(text)) * size / self.upem

    def path(self, text, x, y, size):
        k = size / self.upem
        pen = SVGPathPen(self.glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
        for info, pos in self.shape(text):
            t = TransformPen(pen, (k, 0, 0, -k, x + pos.x_offset * k, y - pos.y_offset * k))
            self.glyphs[self.order[info.codepoint]].draw(t)
            x += pos.x_advance * k
        return pen.getCommands()


FACES = {400: Face("Regular"), 500: Face("Medium"), 600: Face("SemiBold")}


def text(s, x, y, size, fill, weight=400, anchor="start"):
    f = FACES[weight]
    if anchor != "start":
        x -= f.width(s, size) * (0.5 if anchor == "middle" else 1)
    return f'<path fill="{fill}" d="{f.path(s, x, y, size)}"/>'


def svg(w, h, label, body):
    label = label.replace("&", "&amp;").replace('"', "&quot;")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" '
            f'role="img" aria-label="{label}">{body}</svg>\n')


def icon(kind, x, y, color, size=18, fill="none"):
    """Line icons on a 20 unit grid, 1.7 unit stroke."""
    shapes = {
        "download": '<path d="M10 2.5v10.2M5.6 8.6l4.4 4.4 4.4-4.4M3 16.8h14"/>',
        "browser": '<rect x="2" y="3" width="16" height="14" rx="2.4"/><path d="M2 7.4h16M4.9 5.2h.01M7.4 5.2h.01"/>',
        "play": '<circle cx="10" cy="10" r="8"/><path d="M8.2 6.9v6.2l5-3.1z" fill="{c}"/>',
        "chat": '<path d="M4.4 3h11.2A2.4 2.4 0 0 1 18 5.4v6.2a2.4 2.4 0 0 1-2.4 2.4H9.4L5.6 17.2V14H4.4A2.4 2.4 0 0 1 2 11.6V5.4A2.4 2.4 0 0 1 4.4 3zM6 7h8M6 10h5"/>',
        "plug": '<path d="M7 2.4v4.2M13 2.4v4.2M4.6 6.6h10.8v2.8a5.4 5.4 0 0 1-10.8 0zM10 14.8v3"/>',
        "script": '<rect x="2" y="3" width="16" height="14" rx="2.4"/><path d="M5.6 7.4 8.4 10l-2.8 2.6M10.6 12.8h4"/>',
    }
    k = size / 20
    return (f'<g transform="translate({x:g} {y:g}) scale({k:g})" fill="{fill}" stroke="{color}" stroke-width="1.7" '
            f'stroke-linecap="round" stroke-linejoin="round">{shapes[kind].replace("{c}", color)}</g>')


# The gap between buttons is part of each picture: README places them without spaces, so rows line up.
GAP = 4
BUTTONS = {
    # key: icon, wide text, phone text, small word, alt text, primary, wide width, phone width
    "windows": ("download", "Download for Windows", "Download for Windows", "", "Download for Windows", True, 226, 312),
    "macos": ("download", "macOS", "macOS", "beta", "Download for macOS (beta)", True, 138, 152),
    "linux": ("download", "Linux", "Linux", "", "Download for Linux", True, 120, 152),
    "browser": ("browser", "Try it in the browser", "Browser demo", "", "Try it in the browser", False, 246, 152),
    "video": ("play", "Watch the film, 2:20", "Watch film", "", "Watch the film", False, 246, 152),
}


def button(key, c, phone):
    ic, wide, short, small, alt, primary, ww, pw = BUTTONS[key]
    w, label, h, size = (pw, short, 44, 15) if phone else (ww, wide, 44, 15)
    fg, icon_c = (c["on_solid"], c["solid_icon"]) if primary else (c["ink"], c["accent"])
    tw = FACES[600].width(label, size)
    sw = 6 + FACES[500].width(small, 12) if small else 0
    x = GAP + (w - (18 + 9 + tw + sw)) / 2
    base = GAP + h / 2 + size * 0.364
    if primary:
        body = f'<rect x="{GAP}" y="{GAP}" width="{w}" height="{h}" rx="10" fill="{c["solid"]}"/>'
    else:
        body = (f'<rect x="{GAP + .5}" y="{GAP + .5}" width="{w - 1}" height="{h - 1}" rx="9.5" '
                f'fill="{c["raised"]}" stroke="{c["line"]}"/>')
    body += icon(ic, round(x, 2), GAP + h / 2 - 9, icon_c)
    body += text(label, x + 27, base, size, fg, 600)
    if small:
        body += text(small, x + 27 + tw + 6, base, 12, c["on_solid2"], 500)
    return svg(w + 2 * GAP, h + 2 * GAP, alt, body)


WAYS = [
    ("chat", "In the editor", "The built-in assistant",
     ["You type a request", "It shows a draft in the model", "You press Apply"]),
    ("plug", "Your agent, over MCP", "Any client that speaks MCP",
     ["You paste one setup", "It calls the editor's tools", "You review the result"]),
    ("script", "An agent without MCP", "Only a shell and one file",
     ["It writes a Lua script", "ddc run builds the model", "ddc check, repair, run again"]),
]
FORMATS = ["IFC", "DWG", "PDF", "XLSX", "GLB", "STEP"]
WAYS_ALT = ("Three ways to work with an AI agent. In the editor: you type a request, it shows a draft, you press Apply. "
            "Your own agent over MCP: you paste one setup, it calls the editor's tools. An agent without MCP: it writes a "
            "Lua script, ddc run builds the model, ddc check finds what to repair. All three end in one .ddc model, "
            "which exports IFC, DWG, PDF, XLSX, GLB and STEP.")


def way(c, x, y, w, h, spec):
    ic, title, sub, steps = spec
    b = (f'<rect x="{x + .5}" y="{y + .5}" width="{w - 1}" height="{h - 1}" rx="12" fill="{c["card"]}" '
         f'stroke="{c["line"]}"/>')
    b += icon(ic, x + 20, y + 21, c["accent"], 24)
    b += text(title, x + 56, y + 32, 17, c["ink"], 600)
    b += text(sub, x + 56, y + 51, 13, c["ink3"])
    top, dy, cx = y + 87, 32, x + 32
    b += f'<path d="M{cx} {top}V{top + dy * (len(steps) - 1)}" stroke="{c["line"]}" stroke-width="1.5"/>'
    for i, s in enumerate(steps):
        last = i == len(steps) - 1
        cy = top + i * dy
        b += (f'<circle cx="{cx}" cy="{cy}" r="4.5" fill="{c["accent"] if last else c["card"]}" '
              f'stroke="{c["accent"] if last else c["ink3"]}" stroke-width="1.5"/>')
        b += text(s, x + 56, cy + 5, 14, c["ink"] if last else c["ink2"], 500 if last else 400)
    return b


def model_bar(c, x, y, w, phone):
    h = 112 if phone else 64
    b = f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="12" fill="{c["solid"]}"/>'
    b += text("One model", x + 20, y + (31 if phone else 38), 17, c["on_solid"], 600)
    tw = FACES[600].width("One model", 17)
    b += text("one .ddc file", x + 20 + tw + 10, y + (31 if phone else 38), 14, c["on_solid2"])
    sizes = [FACES[600].width(f, 13) + 22 for f in FORMATS]
    if phone:
        rows, px, py = [sizes], x + 20, y + 52
        gap = 6
        k = (w - 40 - gap * 2) / 3
        for i, f in enumerate(FORMATS):
            bx, by = px + (i % 3) * (k + gap), py - 4 + (i // 3) * 28
            b += (f'<rect x="{bx + .5:g}" y="{by + .5:g}" width="{k - 1:g}" height="22" rx="6" fill="none" '
                  f'stroke="{c["on_solid2"]}" stroke-opacity=".55"/>')
            b += text(f, bx + k / 2, by + 16, 13, c["on_solid"], 600, "middle")
    else:
        px = x + w - 20 - sum(sizes) - 8 * (len(sizes) - 1)
        b += text("exports", px - 14, y + 38, 14, c["on_solid2"], anchor="end")
        for f, s in zip(FORMATS, sizes):
            b += (f'<rect x="{px + .5:.2f}" y="{y + 19.5}" width="{s - 1:.2f}" height="25" rx="7" fill="none" '
                  f'stroke="{c["on_solid2"]}" stroke-opacity=".55"/>')
            b += text(f, px + s / 2, y + 37, 13, c["on_solid"], 600, "middle")
            px += s + 8
    return b


def ways(c, phone):
    ch = 178
    if phone:
        w, b, y = 344, "", 0
        for spec in WAYS:
            b += way(c, 0, y, w, ch, spec)
            y += ch + 10
        return svg(w, y + 14 + 112, WAYS_ALT, b + down(c, w / 2, y - 8, 20) + model_bar(c, 0, y + 14, w, True))
    w, gap = 880, 14
    cw = (w - 2 * gap) / 3
    b = "".join(way(c, i * (cw + gap), 0, cw, ch, s) for i, s in enumerate(WAYS))
    b += "".join(down(c, i * (cw + gap) + cw / 2, ch + 3, 24) for i in range(3))
    return svg(w, ch + 30 + 64, WAYS_ALT, b + model_bar(c, 0, ch + 30, w, False))


def down(c, x, y, h):
    return (f'<path d="M{x:g} {y:g}v{h - 3}m-4.5-4.5 4.5 4.5 4.5-4.5" fill="none" stroke="{c["ink3"]}" '
            f'stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>')


def main():
    for theme, c in (("light", LIGHT), ("dark", DARK)):
        for phone in (False, True):
            tail = f"{theme}-phone.svg" if phone else f"{theme}.svg"
            for key in BUTTONS:
                (OUT / f"btn-{key}-{tail}").write_text(button(key, c, phone), encoding="utf-8", newline="\n")
            (OUT / f"ways-{tail}").write_text(ways(c, phone), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
