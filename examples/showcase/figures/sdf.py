# Signed distance shapes, surface nets meshing and quadric decimation (numpy only).
import heapq
import numpy as np

def v(*a): return np.array(a, float)
def unit(a): return a / np.linalg.norm(a)

# ---- primitives: each takes points (n,3), returns distance (n,) ----
def sphere(c, r):
    c = v(*c); return lambda p: np.linalg.norm(p - c, axis=1) - r

def ellipsoid(c, r, R=None):
    c, r = v(*c), v(*r)
    def f(p):
        q = p - c
        if R is not None: q = q @ R
        k0 = np.linalg.norm(q / r, axis=1); k1 = np.linalg.norm(q / (r * r), axis=1)
        return k0 * (k0 - 1) / np.maximum(k1, 1e-9)
    return f

def cone(a, b, ra, rb):
    """Capsule whose radius runs from ra at a to rb at b."""
    a, b = v(*a), v(*b); d = b - a; L2 = d @ d
    def f(p):
        t = np.clip((p - a) @ d / L2, 0, 1)
        return np.linalg.norm(p - a - t[:, None] * d, axis=1) - (ra + (rb - ra) * t)
    return f

def loft(rows, n=2.3):
    """rows: (z, cx, cy, half_width, half_depth), superellipse sections, capped at the ends."""
    r = np.array(rows, float)
    # smooth between the rows: straight pieces would show as bands in flat shading
    P = spline(r, 40 * len(r))
    P = P[np.argsort(P[:, 0])]
    zz, cols = P[:, 0], [P[:, k] for k in range(1, 5)]
    def f(p):
        z = p[:, 2]
        cx, cy, a, b = (np.interp(z, zz, c) for c in cols)
        x, y = (p[:, 0] - cx) / a, (p[:, 1] - cy) / b
        k = (np.abs(x) ** n + np.abs(y) ** n) ** (1 / n)
        g = np.hypot(np.abs(x) ** (n - 1) / a, np.abs(y) ** (n - 1) / b) / np.maximum(k, 1e-9) ** (n - 1)
        d = (k - 1) / np.maximum(g, 1e-9)
        d = np.where(k < 1e-3, -np.minimum(a, b), d)
        return np.maximum(d, np.maximum(r[0, 0] - z, z - r[-1, 0]))
    return f

def prism_xz(poly):
    """Infinite prism along y over a polygon in (x, z): signed distance."""
    P = np.array(poly, float)
    def f(p):
        q = p[:, [0, 2]]
        d = np.full(len(q), 1e9); inside = np.zeros(len(q), bool)
        for i in range(len(P)):
            a, b = P[i], P[(i + 1) % len(P)]
            e = b - a; w = q - a
            t = np.clip(w @ e / max(e @ e, 1e-12), 0, 1)
            d = np.minimum(d, np.linalg.norm(w - t[:, None] * e, axis=1))
            cross = (a[1] > q[:, 1]) != (b[1] > q[:, 1])
            if e[1] != 0:
                xi = a[0] + (q[:, 1] - a[1]) / e[1] * e[0]
                inside ^= cross & (q[:, 0] < xi)
        return np.where(inside, -d, d)
    return f

# ---- combine ----
def smin(a, b, k):
    k = np.maximum(k, 1e-6)
    h = np.clip(0.5 + 0.5 * (b - a) / k, 0, 1)
    return b + (a - b) * h - k * h * (1 - h)

def union(*fs, k=0.0):
    def f(p):
        d = fs[0](p)
        for g in fs[1:]:
            d = smin(d, g(p), k) if k else np.minimum(d, g(p))
        return d
    return f

def sub(a, b, k=0.0):
    return lambda p: -smin(-a(p), b(p), k) if k else np.maximum(a(p), -b(p))

def inter(*fs):
    return lambda p: np.max([g(p) for g in fs], axis=0)

# ---- surface nets ----
def surface_nets(f, lo, hi, h):
    lo, hi = v(*lo), v(*hi)
    n = np.ceil((hi - lo) / h).astype(int) + 1
    ax = [lo[k] + np.arange(n[k]) * h for k in range(3)]
    D = np.empty(n, np.float32)
    for i in range(n[0]):
        P = np.stack(np.meshgrid(ax[0][i:i+1], ax[1], ax[2], indexing='ij'), -1).reshape(-1, 3)
        D[i] = f(P).reshape(n[1], n[2])
    S = D < 0
    m = tuple(n - 1)
    acc = np.zeros(m + (3,)); cnt = np.zeros(m)
    for axis in range(3):
        a = [slice(None)] * 3; b = [slice(None)] * 3
        a[axis] = slice(0, -1); b[axis] = slice(1, None)
        ch = S[tuple(a)] != S[tuple(b)]
        idx = np.argwhere(ch)
        d0 = D[tuple(a)][ch]; d1 = D[tuple(b)][ch]
        pt = lo + idx * h
        pt[:, axis] += h * d0 / (d0 - d1)
        o = [k for k in range(3) if k != axis]
        for du in (0, -1):
            for dv in (0, -1):
                c = idx.copy(); c[:, o[0]] += du; c[:, o[1]] += dv
                ok = np.all((c >= 0) & (c < np.array(m)), axis=1)
                t = tuple(c[ok].T)
                np.add.at(acc, t, pt[ok]); np.add.at(cnt, t, 1)
    used = cnt > 0
    vid = -np.ones(m, int); vid[used] = np.arange(used.sum())
    V = acc[used] / cnt[used][:, None]
    F = []
    for axis in range(3):
        a = [slice(None)] * 3; b = [slice(None)] * 3
        a[axis] = slice(0, -1); b[axis] = slice(1, None)
        ch = S[tuple(a)] != S[tuple(b)]
        idx = np.argwhere(ch)
        o = [(axis + 1) % 3, (axis + 2) % 3]
        ok = (idx[:, o[0]] > 0) & (idx[:, o[0]] < m[o[0]]) & (idx[:, o[1]] > 0) & (idx[:, o[1]] < m[o[1]])
        idx = idx[ok]
        q = []
        for du, dv in ((-1, -1), (0, -1), (0, 0), (-1, 0)):
            c = idx.copy(); c[:, o[0]] += du; c[:, o[1]] += dv
            q.append(vid[tuple(c.T)])
        q = np.stack(q, 1)
        flip = ~S[tuple(idx.T)]
        q[flip] = q[flip][:, ::-1]
        F.append(q[:, [0, 1, 2]]); F.append(q[:, [0, 2, 3]])
    return V, np.concatenate(F)

def relax(f, V, F, h, rounds=3):
    """Smooth the voxel steps, then put the vertices back on the surface."""
    n = len(V)
    E = np.concatenate([F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]])
    deg = np.zeros(n); np.add.at(deg, E[:, 0], 1)
    for _ in range(rounds):
        S = np.zeros_like(V); np.add.at(S, E[:, 0], V[E[:, 1]])
        V = V + 0.6 * (S / np.maximum(deg, 1)[:, None] - V)
        e = h * 0.25
        d = f(V)
        g = np.stack([f(V + e * np.eye(3)[k]) - f(V - e * np.eye(3)[k]) for k in range(3)], 1) / (2 * e)
        step = d[:, None] * g / np.maximum((g * g).sum(1), 0.25)[:, None]
        V = V - np.clip(step, -h, h)
    return V

# ---- quadric edge collapse ----
def decimate(V, F, target):
    if len(F) <= target: return V, F
    P = V.tolist(); T = F.tolist()
    a, b, c = V[F[:, 0]], V[F[:, 1]], V[F[:, 2]]
    n = np.cross(b - a, c - a); area = np.linalg.norm(n, axis=1)
    n = n / np.maximum(area, 1e-12)[:, None]
    pl = np.concatenate([n, -(n * a).sum(1)[:, None]], 1)
    K = (pl[:, :, None] * pl[:, None, :]) * area[:, None, None]
    Q = np.zeros((len(V), 4, 4))
    for k in range(3): np.add.at(Q, F[:, k], K)
    idx = [(0,0),(0,1),(0,2),(0,3),(1,1),(1,2),(1,3),(2,2),(2,3),(3,3)]
    Q = np.stack([Q[:, i, j] for i, j in idx], 1).tolist()
    VT = [set() for _ in P]
    for t, tri in enumerate(T):
        for i in tri: VT[i].add(t)
    ver = [0] * len(P); alive = [True] * len(T); heap = []
    def cost(i, j):
        q = [x + y for x, y in zip(Q[i], Q[j])]
        a00,a01,a02,a03,a11,a12,a13,a22,a23,a33 = q
        def err(p):
            x, y, z = p
            return (a00*x*x + a11*y*y + a22*z*z + a33 + 2*(a01*x*y + a02*x*z + a12*y*z + a03*x + a13*y + a23*z))
        pi, pj = P[i], P[j]
        mid = [(pi[0]+pj[0])/2, (pi[1]+pj[1])/2, (pi[2]+pj[2])/2]
        best = min((err(p), p) for p in (mid, pi, pj))
        ln = (pi[0]-pj[0])**2 + (pi[1]-pj[1])**2 + (pi[2]-pj[2])**2
        # the length term keeps triangles even on flat parts, which flat shading needs
        return best[0] + 2e-4 * ln * ln, best[1]
    def push(i, j):
        e, p = cost(i, j)
        heapq.heappush(heap, (e, i, j, ver[i], ver[j], p))
    E = np.unique(np.sort(np.concatenate([F[:, [0, 1]], F[:, [1, 2]], F[:, [2, 0]]]), axis=1), axis=0)
    for i, j in E.tolist(): push(i, j)
    live = len(T)
    def normal(p, q, r):
        ux,uy,uz = q[0]-p[0], q[1]-p[1], q[2]-p[2]; vx,vy,vz = r[0]-p[0], r[1]-p[1], r[2]-p[2]
        return (uy*vz-uz*vy, uz*vx-ux*vz, ux*vy-uy*vx)
    while live > target and heap:
        _, i, j, vi, vj, p = heapq.heappop(heap)
        if ver[i] != vi or ver[j] != vj: continue
        shared = VT[i] & VT[j]
        ni = {k for t in VT[i] for k in T[t]} - {i, j}
        nj = {k for t in VT[j] for k in T[t]} - {i, j}
        if len(ni & nj) != len(shared): continue
        flip = False
        for t in (VT[i] | VT[j]) - shared:
            tri = T[t]
            old = normal(*(P[k] for k in tri))
            new = normal(*(p if k in (i, j) else P[k] for k in tri))
            d = old[0]*new[0] + old[1]*new[1] + old[2]*new[2]
            if d <= 0 or d*d < 0.25 * sum(x*x for x in old) * sum(x*x for x in new): flip = True; break
        if flip: continue
        P[i] = p; Q[i] = [x + y for x, y in zip(Q[i], Q[j])]
        for t in list(shared):
            alive[t] = False; live -= 1
            for k in T[t]: VT[k].discard(t)
        for t in list(VT[j]):
            T[t] = [i if k == j else k for k in T[t]]; VT[i].add(t)
        VT[j] = set(); ver[i] += 1; ver[j] += 1
        for k in {k for t in VT[i] for k in T[t]} - {i}: push(i, k)
    F = np.array([t for t, ok in zip(T, alive) if ok])
    used, F = np.unique(F, return_inverse=True)
    return np.array(P)[used], F.reshape(-1, 3)

def mesh(f, lo, hi, h, tris):
    V, F = surface_nets(f, lo, hi, h)
    V = relax(f, V, F, h)
    return decimate(V, F, tris)

# ---- explicit tubes: cuffs, straps, trunks and twigs ----
def tube(path, ra, rb=None, sides=8, side=None, close=True):
    """A tube along a polyline; radii per point (rb across `side` gives a flat strap)."""
    P = np.array(path, float); n = len(P)
    ra = np.broadcast_to(np.array(ra, float), n); rb = ra if rb is None else np.broadcast_to(np.array(rb, float), n)
    T = np.gradient(P, axis=0); T /= np.linalg.norm(T, axis=1)[:, None]
    ref = np.array(side if side is not None else (0.31, 0.95, 0.07), float)
    V = []; a = np.arange(sides) * 2 * np.pi / sides
    for i in range(n):
        s = ref - T[i] * (ref @ T[i]); s /= np.linalg.norm(s); u = np.cross(T[i], s)
        ref = s
        V.append(P[i] + np.outer(np.cos(a) * ra[i], s) + np.outer(np.sin(a) * rb[i], u))
    V = np.concatenate(V)
    i, j = np.meshgrid(np.arange(n - 1), np.arange(sides), indexing='ij')
    p = i * sides + j; q = i * sides + (j + 1) % sides
    F = np.concatenate([np.stack([p, q, q + sides], -1).reshape(-1, 3), np.stack([p, q + sides, p + sides], -1).reshape(-1, 3)])
    if close:
        caps = []
        V = np.concatenate([V, P[:1], P[-1:]]); c0, c1 = len(V) - 2, len(V) - 1
        for j in range(sides):
            k = (j + 1) % sides
            caps += [[c0, k, j], [c1, (n - 1) * sides + j, (n - 1) * sides + k]]
        F = np.concatenate([F, caps])
    return V, F

def spline(pts, n):
    """Catmull-Rom through the points, n samples."""
    P = np.array(pts, float); P = np.concatenate([2 * P[:1] - P[1:2], P, 2 * P[-1:] - P[-2:-1]])
    out = []
    for t in np.linspace(0, len(P) - 3 - 1e-9, n):
        i = int(t); s = t - i; a, b, c, d = P[i:i + 4]
        out.append(0.5 * (2*b + (c - a)*s + (2*a - 5*b + 4*c - d)*s*s + (3*b - a - 3*c + d)*s**3))
    return np.array(out)

def snap(V, z, h, up=False):
    """Make a cut edge straight: pull the vertices near a horizontal cut onto it."""
    m = V[:, 2] > z - 0.7 * h if up else V[:, 2] < z + 0.7 * h
    V[m, 2] = z
    return V
