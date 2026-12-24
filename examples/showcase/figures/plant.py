# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Puts planting into a project: loads each family once, then places the other instances in one step.
#   python plant.py <ddc> <families folder> <in.ddc> <out.ddc> <list.json>
# list.json: [["birch_a", x, y, z, rotation in degrees], ...] in metres.
import json, os, shutil, subprocess, sys, tempfile

def run(*args):
    r = subprocess.run(args, capture_output=True, text=True, encoding='utf-8', errors='replace')
    if r.returncode:
        sys.exit(f'{args[1:3]}: {r.stdout[-1500:]} {r.stderr[-1500:]}')

def plant(ddc, folder, src, out, places):
    index = json.load(open(os.path.join(folder, 'index.json')))
    work = tempfile.mkdtemp()
    cur, n, items = src, 0, []
    for key in sorted({p[0] for p in places}):
        mine = [p for p in places if p[0] == key]
        for name in index[key]:
            text = open(os.path.join(folder, name.lower().replace(' ', '_') + '.ddcf'), encoding='utf-8').read()
            _, x, y, z, rot = mine[0]
            args, nxt = os.path.join(work, f'{n}.json'), os.path.join(work, f'{n}.ddc')
            json.dump(dict(title=name, **{'def': text}, place=dict(at=[x, y, z], rotation=rot)), open(args, 'w'))
            run(ddc, 'tool', 'load_family', '@' + args, '--project', cur, '--out', nxt, '--force')
            cur, n = nxt, n + 1
            items += [dict(type=name, at=[x, y, z], rotation=r) for _, x, y, z, r in mine[1:]]
    for i in range(0, len(items), 200):  # the tool takes 200 at a time
        args, nxt = os.path.join(work, f'rest{i}.json'), os.path.join(work, f'rest{i}.ddc')
        json.dump(dict(title='planting', cat='comp', items=items[i:i + 200]), open(args, 'w'))
        run(ddc, 'tool', 'create_elements', '@' + args, '--project', cur, '--out', nxt, '--force')
        cur = nxt
    shutil.copyfile(cur, out)
    shutil.rmtree(work)

if __name__ == '__main__':
    plant(*sys.argv[1:5], json.load(open(sys.argv[5])))
