# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Builds a garden court: paving, planters, benches and a brick wall (garden/garden.lua), planting and people.
#   python court.py <path to ddc> <output folder>
# Writes garden.ddc (without people) and court.ddc (with people).
import glob, json, math, os, random, shutil, subprocess, sys, time
sys.dont_write_bytecode = True
import build, ddcf, person, plant, tree

HERE = os.path.dirname(os.path.abspath(__file__))


def layout():
    """[plant, x, y, z, rotation] in metres; grasses grow in drifts of three heights."""
    r = random.Random(4)
    z = 0.17
    out = [['birch_a_front', -3.6, 1.9, z, 140], ['birch_a', 4.3, 3.0, z, 25], ['maple_c', -8.5, 9.5, 0, 0],
           ['birch_b', 0.6, 11.5, 0, 40], ['maple_c', 8.8, 10.0, 0, 200]]
    for i in range(11):
        out.append(['hedge', -8.0 + 1.6 * i, 6.8, z + 0.25, 180 * (i % 2)])
        out.append(['hedge', -8.0 + 1.6 * i, 6.8, z, 180 * ((i + 1) % 2)])
    for x0, x1, y0, y1 in ((-6.85, -1.25, -0.25, 3.05), (1.25, 6.85, 0.95, 4.25)):
        taken = []
        for _ in range(2000):
            x, y = r.uniform(x0, x1), r.uniform(y0, y1)
            drift = math.sin(x * 1.9 + 2 * math.sin(y * 1.3)) + (y - (y0 + y1) / 2) * 0.9
            kind = 'grass' if drift > 0.45 else 'grass_low' if drift > -0.5 else 'tuft'
            gap = dict(grass=0.42, grass_low=0.36, tuft=0.27)[kind]
            if all((x - a) ** 2 + (y - b) ** 2 > ((gap + g) / 2) ** 2 for a, b, g in taken):
                taken.append((x, y, gap))
                out.append([kind, round(x, 3), round(y, 3), z, r.randrange(360)])
    return out


def people():
    """name: (x, y, rotation); the child stands beside the parent, hand in hand."""
    x, y, turn = 2.2, -2.9, 12
    a = math.radians(turn)
    return {'walker': (-4.3, -2.2, 90), 'talker_a': (-0.48, 1.15, 70), 'talker_b': (0.48, 1.05, -70),
            'reader': (4.2, 0.18, 8), 'parent': (x, y, turn),
            'child': (x + 0.606 * math.cos(a), y + 0.606 * math.sin(a), turn)}


def main(ddc, out):
    os.makedirs(os.path.join(out, 'families'), exist_ok=True)
    fam = os.path.join(out, 'families')
    base, garden, court = (os.path.join(out, n) for n in ('base.ddc', 'garden.ddc', 'court.ddc'))
    build.run(ddc, 'run', '--new', os.path.join(HERE, 'garden', 'garden.lua'), '--allow-many', '--out', base, '--force')
    index = {}
    for key, grow in tree.PLANTS.items():
        texts = build.split(ddcf.family, key.replace('_', ' ').title(), grow(), tree.PALETTE[key], fam)
        index[key] = [t.split('\n', 1)[0][len('family '):] for t in texts]
    json.dump(index, open(os.path.join(fam, 'index.json'), 'w'))
    plant.plant(ddc, fam, base, garden, layout())

    build.LIMIT = 160_000
    cur, n = garden, 0
    args = os.path.join(out, 'args.json')
    for who, (x, y, turn) in people().items():
        parts, pal = person.person(who)
        for text in build.split(ddcf.family, who.replace('_', ' ').title(), parts, pal, fam):
            json.dump({'title': who, 'def': text, 'place': {'at': [x, y], 'rotation': turn}}, open(args, 'w'))
            nxt = os.path.join(out, f'step{n % 2}.ddc')
            for attempt in range(20):  # loading stops when the machine is too busy to check the family in time
                res = subprocess.run([ddc, 'tool', 'load_family', '@' + args, '--project', cur, '--out', nxt, '--force'],
                                     capture_output=True, text=True, encoding='utf-8', errors='replace')
                if res.returncode == 0:
                    break
                time.sleep(20)
            else:
                sys.exit(res.stdout[-1500:] + res.stderr[-1500:])
            cur, n = nxt, n + 1
    shutil.copyfile(cur, court)
    for f in glob.glob(os.path.join(out, 'step*.ddc*')) + glob.glob(os.path.join(out, 'base.ddc*')) + [args]:
        os.remove(f)


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2])
