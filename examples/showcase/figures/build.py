# Writes the figure and tree families and a studio project that shows them.
#   python build.py <path to ddc> [work folder]
import json, os, shutil, subprocess, sys, tempfile
sys.dont_write_bytecode = True
import ddcf, person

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

if __name__ == '__main__':
    ddc = sys.argv[1]
    work = sys.argv[2] if len(sys.argv) > 2 else tempfile.mkdtemp()
    parts = person.person()
    fam = []
    for name, pal, x in (('Figure A', person.COLOUR, -0.55), ('Figure A model', person.MODEL, 0.55)):
        text = ddcf.family(name, parts, pal)
        open(os.path.join(HERE, name.lower().replace(' ', '_') + '.ddcf'), 'w').write(text)
        fam.append((text, [(x, 0, 0)]))
    studio(ddc, os.path.join(HERE, 'figures.ddc'), fam, work)
