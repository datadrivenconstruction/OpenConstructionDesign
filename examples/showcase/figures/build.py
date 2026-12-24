# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Writes the figure and tree families and a studio project that shows them.
#   python build.py <path to ddc> [work folder]
import json, os, shutil, subprocess, sys, tempfile
sys.dont_write_bytecode = True
import numpy as np
import ddcf, person, tree

HERE = os.path.dirname(os.path.abspath(__file__))

def run(ddc, *args):
    r = subprocess.run([ddc, *args], capture_output=True, text=True, encoding='utf-8', errors='replace')
    if r.returncode:
        sys.exit(f'ddc {args[0]} {args[1]}: {r.stdout[-1500:]} {r.stderr[-1500:]}')
    return r.stdout

def studio(ddc, out, families, work):
    """families: (text, [(x, y, rotation degrees)])."""
    cur = os.path.join(work, 'step0.ddc')
    run(ddc, 'new', cur, '--force')
    for n, (text, places) in enumerate(families):
        args = os.path.join(work, f'load{n}.json')
        x, y, rot = places[0]
        json.dump(dict(title='figure', **{'def': text}, place=dict(at=[x, y], rotation=rot)), open(args, 'w'))
        nxt = os.path.join(work, f'step{n + 1}.ddc')
        run(ddc, 'tool', 'load_family', '@' + args, '--project', cur, '--out', nxt, '--force')
        cur = nxt
    shutil.copyfile(cur, out)

LIMIT = 195_000  # longest family text ddc takes in one call

def pieces(parts, step=2400):
    """Big meshes in pieces; an even count keeps the two triangles of a leaf together."""
    for m, V, F in parts:
        for i in range(0, len(F), step):
            used, inv = np.unique(F[i:i + step], return_inverse=True)
            yield m, V[used], inv.reshape(-1, 3)

def split(family, name, parts, palette, folder):
    """As few families as the length limit allows; they share one insertion point."""
    groups = [[]]
    for p in pieces(parts):
        if groups[-1] and len(family(name, groups[-1] + [p], palette)) > LIMIT:
            groups.append([])
        groups[-1].append(p)
    out = []
    for i, g in enumerate(groups):
        text = family(f'{name} {i + 1}', g, palette)
        file = f"{name.lower().replace(' ', '_')}_{i + 1}.ddcf"
        open(os.path.join(folder, file), 'w', newline='\n').write(text)
        out.append(text)
    return out

if __name__ == '__main__':
    ddc = sys.argv[1]
    work = sys.argv[2] if len(sys.argv) > 2 else tempfile.mkdtemp()
    parts = person.person()
    fam = []
    for name, pal, x in (('Figure A', person.COLOUR, -0.55), ('Figure A model', person.MODEL, 0.55)):
        fam += [(t, [(x, 0, 0)]) for t in split(ddcf.family, name, parts, pal, HERE)]
    for name, cards, x in (('Birch A', True, -3.2), ('Birch A leaves', False, 3.2)):
        t = tree.Tree(3).parts(cards)
        fam += [(f, [(x, 4.0, 0)]) for f in split(ddcf.family, name, t, tree.COLOUR, HERE)]
    studio(ddc, os.path.join(HERE, 'figures.ddc'), fam, work)
