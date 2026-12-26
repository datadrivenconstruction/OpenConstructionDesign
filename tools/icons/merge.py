# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Union of two-tone strokes: every outline is painted before any core, so strokes that meet
share one outer contour and no outline crosses a core."""
import re

PATH = re.compile(r'<path d="([^"]+)"([^<>]*?)/>')
WIDTH = re.compile(r'stroke-width="([\d.]+)"')
STROKE = re.compile(r'stroke="(#[0-9A-Fa-f]{6})"')


def _tube(a, b):
    """(width, colour) of outline and core when two adjacent paths are one two-tone stroke."""
    if a.group(1) != b.group(1) or "fill=" in a.group(2) + b.group(2) or "dasharray" in a.group(2):
        return None
    wa, wb = WIDTH.search(a.group(2)), WIDTH.search(b.group(2))
    ca, cb = STROKE.search(a.group(2)), STROKE.search(b.group(2))
    if not (wa and wb and ca and cb) or float(wa.group(1)) <= float(wb.group(1)):
        return None
    return (wa.group(1), ca.group(1)), (wb.group(1), cb.group(1))


def runs(svg):
    """Maximal runs of adjacent tubes of one colour pair: (start, end, (outer, inner), [d])."""
    paths = list(PATH.finditer(svg))
    out, i = [], 0
    while i + 1 < len(paths):
        key = _tube(paths[i], paths[i + 1])
        if not key or svg[paths[i].end():paths[i + 1].start()].strip():
            i += 1
            continue
        start, ds = paths[i].start(), []
        while i + 1 < len(paths) and _tube(paths[i], paths[i + 1]) == key:
            if ds and svg[paths[i - 1].end():paths[i].start()].strip():
                break
            ds.append(paths[i].group(1))
            end = paths[i + 1].end()
            i += 2
        out.append((start, end, key, ds))
    return out


def absolute(d):
    """`d` safe to follow another sub-path: a leading relative moveto becomes absolute."""
    d = d.strip()
    return re.sub(r"^m\s*(-?[\d.]+)[ ,]*(-?[\d.]+)", r"M\1 \2l0 0", d) if d.startswith("m") else d


def merge(svg):
    for start, end, ((wo, co), (wi, ci)), ds in reversed(runs(svg)):
        d = "".join(absolute(x) for x in ds)
        svg = (f'{svg[:start]}<path d="{d}" stroke="{co}" stroke-width="{wo}"/>'
               f'<path d="{d}" stroke="{ci}" stroke-width="{wi}"/>{svg[end:]}')
    return svg
