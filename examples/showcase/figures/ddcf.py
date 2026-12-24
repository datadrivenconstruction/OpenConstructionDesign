# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
import zlib, base64, numpy as np
def _put(out, v):
    while True:
        b = v & 0x7f; v >>= 7
        if v == 0: out.append(b); return
        out.append(b | 0x80)
def encode(pos, tris, quantum=1e-4):
    # version 1 of the mesh text (0.1 mm steps): a third shorter than version 2
    raw = bytearray([1]); _put(raw, len(pos)); _put(raw, len(tris))
    prev = [0,0,0]
    for p in np.round(np.asarray(pos)/quantum).astype(np.int64).tolist():
        for k in range(3):
            d = p[k]-prev[k]; _put(raw, (d<<1) ^ (d>>63))
        prev = p
    last = 0
    for t in np.asarray(tris).tolist():
        for i in t:
            d = i-last; _put(raw, (d<<1) ^ (d>>63)); last = i
    return base64.urlsafe_b64encode(zlib.compress(bytes(raw), 9)).decode().rstrip('=')

def ordered(V, F):
    """Triangles in space order and vertices by first use: short index steps compress well."""
    import numpy as np
    c = V[F].mean(1)
    q = ((c - c.min(0)) / 0.03).astype(np.int64)
    F = F[np.lexsort((q[:, 0], q[:, 1], q[:, 2]))]
    flat = F.ravel()
    _, first, inv = np.unique(flat, return_index=True, return_inverse=True)
    order = np.argsort(first)
    rank = np.empty_like(order); rank[order] = np.arange(len(order))
    return V[flat[first[order]]], rank[inv].reshape(F.shape)

def family(name, parts, palette, category='entourage'):
    """Family text from (part, V, F) meshes; one material per part name."""
    import numpy as np
    by = {}
    for m, V, F in parts:
        by.setdefault(m, []).append((V, F))
    s = [f'family {name}', f'category {category}', 'host floor']
    for i, m in enumerate(by):
        # the renderer takes a material that starts with "Foliage" as leaves (cards, soft light)
        stem = name.replace('Birch', 'White').replace('Maple', 'Grey')  # tree names would pick a timber grain
        # the name picks the surface texture: "paint" keeps it smooth, without grain or brush marks
        label = f'{m} {name}' if m.startswith('Foliage') else f'{stem} paint {"stem" if m == "bark" else m}'
        s.append(f'param M{i} material type "{label} #{palette[m]}"')
    s.append(f'type "{name}"')
    for i, (m, chunks) in enumerate(by.items()):
        off = np.cumsum([0] + [len(c[0]) for c in chunks])
        V = np.concatenate([c[0] for c in chunks])
        F = np.concatenate([c[1] + off[k] for k, c in enumerate(chunks)])
        s.append(f'mesh B{i} data({encode(*((V, F) if m.startswith('Foliage') else ordered(V, F)))}) mat(M{i}) show(coarse, medium, fine, 3d, elev)')
    s.append('symbol loop(-250mm,-200mm, 250mm,-200mm, 250mm,200mm, -250mm,200mm)')
    return '\n'.join(s) + '\n'
