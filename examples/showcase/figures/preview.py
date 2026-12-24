# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Flat-shaded software preview (as the viewport shades coloured families). Not the product renderer.
import numpy as np
from PIL import Image

def raster(S, F, W, H):
    """S: screen xy + depth per vertex. Returns depth and triangle id buffers."""
    zb = np.full(W * H, np.inf); ib = np.full(W * H, -1)
    A = S[F]
    lo = np.floor(A[:, :, :2].min(1) - 0.5).astype(int) + 1; hi = np.floor(A[:, :, :2].max(1) - 0.5).astype(int)
    lo = np.maximum(lo, 0); hi = np.minimum(hi, [W - 1, H - 1])
    sz = hi - lo + 1
    ok = (sz > 0).all(1)
    ids = np.nonzero(ok)[0]
    key = np.ceil(np.log2(sz[ids].max(1))).astype(int)
    for k in np.unique(key):
        sel = ids[key == k]; n = 1 << k
        gx, gy = np.meshgrid(np.arange(n), np.arange(n))
        gx, gy = gx.ravel(), gy.ravel()
        chunk = max(1, 2_000_000 // (n * n))
        for s in range(0, len(sel), chunk):
            t = sel[s:s+chunk]
            px = lo[t, 0][:, None] + gx; py = lo[t, 1][:, None] + gy
            a, b, c = A[t, 0], A[t, 1], A[t, 2]
            den = (b[:, 1]-c[:, 1])*(a[:, 0]-c[:, 0]) + (c[:, 0]-b[:, 0])*(a[:, 1]-c[:, 1])
            den = np.where(np.abs(den) < 1e-12, 1e-12, den)[:, None]
            x = px + 0.5 - c[:, 0][:, None]; y = py + 0.5 - c[:, 1][:, None]
            u = ((b[:, 1]-c[:, 1])[:, None]*x + (c[:, 0]-b[:, 0])[:, None]*y) / den
            w = ((c[:, 1]-a[:, 1])[:, None]*x + (a[:, 0]-c[:, 0])[:, None]*y) / den
            r = 1 - u - w
            z = u*a[:, 2][:, None] + w*b[:, 2][:, None] + r*c[:, 2][:, None]
            m = (u >= -1e-6) & (w >= -1e-6) & (r >= -1e-6) & (px <= hi[t, 0][:, None]) & (py <= hi[t, 1][:, None])
            pix = (py * W + px)[m]; zz = z[m]; tid = np.broadcast_to(t[:, None], m.shape)[m]
            o = np.lexsort((zz, pix)); pix, zz, tid = pix[o], zz[o], tid[o]
            first = np.ones(len(pix), bool); first[1:] = pix[1:] != pix[:-1]
            pix, zz, tid = pix[first], zz[first], tid[first]
            nearer = zz < zb[pix]
            zb[pix[nearer]] = zz[nearer]; ib[pix[nearer]] = tid[nearer]
    return zb.reshape(H, W), ib.reshape(H, W)

def basis(d):
    d = d / np.linalg.norm(d)
    r = np.cross(d, [0, 0, 1.0]); r /= np.linalg.norm(r)
    return r, np.cross(r, d), d

def render(parts, eye, target, focal=70, W=900, H=1200, path=None, ss=2, ground=0.0, crop=None, sun=(-0.5, -0.65, 0.57)):
    """parts: list of (V, F, rgb)."""
    V = np.concatenate([p[0] for p in parts]); off = np.cumsum([0] + [len(p[0]) for p in parts])
    F = np.concatenate([p[1] + off[i] for i, p in enumerate(parts)])
    col = np.concatenate([np.tile(np.array(p[2]) / 255.0, (len(p[1]), 1)) for p in parts])
    g = 6.0
    gv = np.array([[-g, -g, ground], [g, -g, ground], [g, g, ground], [-g, g, ground]], float)
    n = 10
    xs = np.linspace(-g, g, n + 1)
    gv = np.array([[x, y, ground] for y in xs for x in xs])
    gf = []
    for j in range(n):
        for i in range(n):
            a = j*(n+1)+i; gf += [[a, a+1, a+n+2], [a, a+n+2, a+n+1]]
    gf = np.array(gf) + len(V)
    V = np.concatenate([V, gv]); F = np.concatenate([F, gf])
    col = np.concatenate([col, np.tile([0.78, 0.77, 0.74], (len(gf), 1))])
    W2, H2 = W*ss, H*ss
    eye = np.array(eye, float); r, u, d = basis(np.array(target, float) - eye)
    q = V - eye
    cz = q @ d; fpx = focal / 36.0 * max(W2, H2)
    S = np.stack([W2/2 + fpx * (q @ r) / cz, H2/2 - fpx * (q @ u) / cz, -1/cz], 1)
    vis = (cz[F] > 0.1).all(1)
    zb, ib = raster(S, F[vis], W2, H2)
    fid = np.nonzero(vis)[0][ib]; hit = ib >= 0
    N = np.cross(V[F[:, 1]] - V[F[:, 0]], V[F[:, 2]] - V[F[:, 0]])
    N /= np.maximum(np.linalg.norm(N, axis=1), 1e-12)[:, None]
    yy, xx = np.mgrid[0:H2, 0:W2]
    depth = np.where(hit, -1 / np.where(hit, zb, -1), 0)
    Pw = eye + depth[..., None] * (d + r * ((xx + 0.5 - W2/2) / fpx)[..., None] - u * ((yy + 0.5 - H2/2) / fpx)[..., None])
    # shadow maps: the sun and a few sky directions give soft light and ambient occlusion
    Ls = np.array(sun, float); Ls /= np.linalg.norm(Ls)
    body = F[F.max(1) < len(V) - len(gv)]
    def visibility(L, size=1024):
        r2, u2, d2 = basis(-L)
        a = V[:len(V) - len(gv)] @ r2; b = V[:len(V) - len(gv)] @ u2
        a0, b0 = a.min() - 0.05, b.min() - 0.05
        s = (size - 2) / (max(a.max() - a0, b.max() - b0) + 0.05)
        SS = np.stack([(a - a0) * s, (b - b0) * s, V[:len(a)] @ d2], 1)
        z, _ = raster(SS, body, size, size)
        px = ((Pw @ r2 - a0) * s).astype(int); py = ((Pw @ u2 - b0) * s).astype(int)
        inside = (px >= 0) & (py >= 0) & (px < size) & (py < size)
        dz = Pw @ d2
        out = np.ones((H2, W2))
        out[inside] = dz[inside] <= z[py[inside], px[inside]] + 0.010 + 1.5 / s
        return out
    nn = np.where(hit[..., None], N[fid], 0)
    nn = np.where((nn * (Pw - eye)).sum(-1)[..., None] > 0, -nn, nn)
    sh = sum(visibility(Ls + 0.035 * np.array(o)) for o in ([1,0,0],[-1,0,0],[0,1,0],[0,0,1],[0,0,-1])) / 5
    sky = np.zeros((H2, W2)); total = np.zeros((H2, W2))
    for k in range(12):
        zc = 0.15 + 0.83 * (k + 0.5) / 12; a = k * 2.39996
        L = np.array([np.cos(a) * np.sqrt(1 - zc*zc), np.sin(a) * np.sqrt(1 - zc*zc), zc])
        w = np.maximum((nn @ L), 0) + 0.15
        sky += w * visibility(L, 480); total += w
    amb = sky / total
    hemi = 0.62 + 0.38 * nn[..., 2]
    light = (0.62 * amb * hemi)[..., None] * np.array([0.93, 0.96, 1.02]) + (0.62 * np.maximum(nn @ Ls, 0) * sh)[..., None] * np.array([1.05, 1.0, 0.92])
    lin = np.where(hit[..., None], col[fid] ** 2.2 * light * 1.08, np.array([0.80, 0.80, 0.79]) ** 2.2)
    img = np.clip(lin, 0, 1).reshape(H, ss, W, ss, 3).mean((1, 3)) ** (1 / 2.2)
    im = Image.fromarray((img * 255 + 0.5).astype(np.uint8))
    if path: im.save(path, quality=90)
    return im
