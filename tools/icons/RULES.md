# Solid icons: rules

Own drawings live in `solid_*.py`; `python tools/icons/solid.py` writes them (run after `polish_r.py`, `import_r.py` erases them). Files carry `data-own`.

- One object, one outer contour; no two-tone stroke pairs. An arrow is one filled shape.
- Material objects = tones; symbols = line and fill. A material object (`solid_iso.py`) is a true 2:1 isometric body lit from the top left (top lightest, left middle, right darkest) with no inner outlines: a contour on the light panel, none on the dark one, where dark faces are lifted instead. 16 and 20 px are front views of their own.
- Grey = the original, blue = the result or active part, pale blue = a large result, faded = a cut-off end, red = deleting only.
- Drawn on the 32 grid, snapped to whole pixels per master; 16 px is drawn simpler, not scaled.
- Corner radius 1 / 1.5 / 2 px at 16 / 24 / 32; contour 1 px.
- A corner modifier (new, delete, cancel, finish, remove) is `Canvas.badge`: a disc cut free of the glyph, the mark cut out of it. No opaque pixel on the border of the 32 master.

Limits, checked by `own_solid_icons_keep_the_drawing_rules` (icons_r_tests.rs):

| master | paths | off centre | half-covered pixels | edge at 3:1 |
|---|---|---|---|---|
| 16 | 10 | 0.5 px | 55 % | 60 % |
| 24 | 10 | 1 px | 50 % | 60 % |
| 32 | 10 | 1 px | 35 % | 60 % |

Material objects may have 16 paths.

`census.py` measures the same numbers for any style; `sheet.py` draws before / after.
