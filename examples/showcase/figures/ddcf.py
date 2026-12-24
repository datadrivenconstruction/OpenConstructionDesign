import zlib, base64, numpy as np
def _put(out, v):
    while True:
        b = v & 0x7f; v >>= 7
        if v == 0: out.append(b); return
        out.append(b | 0x80)
def encode(pos, tris, quantum=1e-6):
    raw = bytearray([2]); _put(raw, len(pos)); _put(raw, len(tris))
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

def family(name, parts, palette, category='entourage'):
    """Family text from (part, V, F) meshes; one material per part name."""
    import numpy as np
    by = {}
    for m, V, F in parts:
        by.setdefault(m, []).append((V, F))
    s = [f'family {name}', f'category {category}', 'host floor']
    for i, m in enumerate(by):
        s.append(f'param M{i} material type "{name} {m} #{palette[m]}"')
    s.append('type "Default"')
    for i, (m, chunks) in enumerate(by.items()):
        off = np.cumsum([0] + [len(c[0]) for c in chunks])
        V = np.concatenate([c[0] for c in chunks])
        F = np.concatenate([c[1] + off[k] for k, c in enumerate(chunks)])
        s.append(f'mesh B{i} data({encode(V, F, 1e-6)}) mat(M{i}) show(coarse, medium, fine, 3d, elev)')
    s.append('symbol loop(-250mm,-200mm, 250mm,-200mm, 250mm,200mm, -250mm,200mm)')
    return '\n'.join(s) + '\n'
