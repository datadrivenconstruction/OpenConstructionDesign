# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Writes every plant as family texts and an index of which families make which plant.
#   python families.py <output folder>
import json, os, sys
sys.dont_write_bytecode = True
import numpy as np
import ddcf, tree
from build import split

if __name__ == '__main__':
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    index = {}
    for key, grow in tree.PLANTS.items():
        parts = grow()
        texts = split(ddcf.family, key.replace('_', ' ').title(), parts, tree.PALETTE[key], out)
        index[key] = [t.split('\n', 1)[0][len('family '):] for t in texts]
        print(key, sum(len(p[2]) for p in parts), 'triangles,', len(texts), 'families')
    json.dump(index, open(os.path.join(out, 'index.json'), 'w'))
