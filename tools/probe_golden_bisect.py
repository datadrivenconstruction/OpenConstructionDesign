# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Throwaway: finds the commits of HEAD_REF's first-parent chain that change each golden sheet.
import os, re, shutil, subprocess, sys, time

PINNED_REF, HEAD_REF = '32cd1e53', 'fa50712f'
OUT = os.path.abspath(sys.argv[1])
TEST = 'the_drawing_set_of_each_reference_model_matches_its_fingerprints'
RS = 'crates/io/tests/golden_sheets.rs'


def git(*a):
    return subprocess.run(['git', *a], check=True, capture_output=True, text=True).stdout.split()


def is_old(c):
    return subprocess.run(['git', 'merge-base', '--is-ancestor', c, PINNED_REF]).returncode == 0


def probe():
    s = open(RS, encoding='utf-8', newline='').read()
    a = '        let (h, n) = fingerprint(&svg);'
    assert s.count(a) == 1
    s = s.replace(a, a + '''
        if name != "m" {
            println!("FP {name} {} {h} {n}", def.number);
            for l in svg.lines() {
                println!("SVG {name} {} {l}", def.number);
            }
        }''')
    open(RS, 'w', encoding='utf-8', newline='').write(s)


seen = {}


def sheets(c):
    if c in seen:
        return seen[c]
    subprocess.run(['git', 'checkout', '-q', '-f', c], check=True)
    probe()
    t = time.time()
    r = subprocess.run(['cargo', 'test', '-p', 'ddc-io', '--test', 'golden_sheets', TEST, '--', '--nocapture'],
                       capture_output=True, text=True, encoding='utf-8', errors='replace')
    subprocess.run(['git', 'checkout', '-q', '--', RS], check=True)
    fp = {f'{m} {n}': h for m, n, h in re.findall(r'^FP (\S+) (\S+) (\S+) \d+', r.stdout, re.M)}
    with open(f'{OUT}/{c[:9]}.log', 'w', encoding='utf-8') as f:
        f.write(r.stdout if fp else r.stdout + r.stderr[-20000:])
    print(f'eval {c[:9]} sheets={len(fp)} {int(time.time() - t)}s', flush=True)
    seen[c] = fp or None
    return seen[c]


def walk(chain, lo, hi):
    a, b = sheets(chain[lo]), sheets(chain[hi])
    if a == b:
        return
    mids = sorted(range(lo + 1, hi), key=lambda i: abs(i - (lo + hi) // 2))
    for mid in mids[:8]:
        if sheets(chain[mid]):
            walk(chain, lo, mid)
            walk(chain, mid, hi)
            return
    changed = sorted(k for k in set(a) | set(b) if a.get(k) != b.get(k))
    line = f'CHANGE {chain[lo][:9]}..{chain[hi][:9]} {", ".join(changed)}'
    print(line, flush=True)
    with open(f'{OUT}/changes.txt', 'a', encoding='utf-8') as f:
        f.write(line + '\n')


os.makedirs(OUT, exist_ok=True)
chain = []
for c in git('rev-list', '--first-parent', HEAD_REF):
    chain.append(c)
    if is_old(c):
        break
chain.reverse()
print(f'chain {len(chain)} from {chain[0][:9]}', flush=True)
old = sheets(git('rev-parse', PINNED_REF)[0])
assert old and sheets(chain[0]), 'the old side does not draw'
if sheets(chain[0]) != old:
    print(f'CHANGE before {chain[0][:9]}', flush=True)
walk(chain, 0, len(chain) - 1)
