// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Progressive path tracer: `trace` adds one sample to rows row0..row0+rows of the accumulator,
// `resolve` writes the tone-mapped sRGB image. Mirrors `pathtrace::sample` (CPU reference).

struct Sky {
    to_sun: vec3<f32>,
    sun: f32,
    sun_rgb: vec3<f32>,
    sky: f32,
    uniform_sky: u32,
    sun_radius: f32,
    glow: f32,
    _pad: u32,
}

struct Frame {
    eye: vec3<f32>,
    width: u32,
    right: vec3<f32>,
    height: u32,
    up: vec3<f32>,
    sample: u32,
    fwd: vec3<f32>,
    seed: u32,
    bounces: u32,
    row0: u32,
    rows: u32,
    stride: u32,
    exposure: f32,
    nodes: u32,
    parallel: u32,
    _p1: u32,
    sky: Sky,
}

struct Tri {
    v0: vec3<f32>,
    mat: u32,
    e1: vec3<f32>,
    element: u32,
    e2: vec3<f32>,
    _pad: u32,
}

struct Node {
    lo: vec3<f32>,
    a: u32,
    hi: vec3<f32>,
    n: u32,
}

struct Mat {
    albedo: vec3<f32>,
    rough: f32,
    kind: u32,
    _p0: u32,
    _p1: u32,
    _p2: u32,
}

@group(0) @binding(0) var<uniform> f: Frame;
@group(0) @binding(1) var<storage, read> tris: array<Tri>;
@group(0) @binding(2) var<storage, read> nodes: array<Node>;
@group(0) @binding(3) var<storage, read> mats: array<Mat>;
@group(0) @binding(4) var<storage, read_write> accum: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> out_px: array<u32>;

const PI: f32 = 3.14159265;
const TAU: f32 = 6.2831853;
const INF: f32 = 3.0e38;
const EPS_MIN: f32 = 1e-4;
const EPS_REL: f32 = 1e-6; // 8 float steps of the coordinate
const KIND_GLASS: u32 = 1u;
const KIND_CUT: u32 = 2u;
const STACK: u32 = 58u; // MAX_DEPTH + 2
const MAX_PANES: u32 = 16u;

fn pcg(v: u32) -> u32 {
    let s = v * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

var<private> rng_state: u32;

fn rnd() -> f32 {
    rng_state = pcg(rng_state);
    return f32(rng_state >> 8u) * (1.0 / 16777216.0);
}

// Ray offset and nearest accepted hit: a point rounds to the float step of its largest coordinate,
// so a fixed length would vanish far from the origin. Equals `ray_eps` of the CPU reference.
fn ray_eps(o: vec3<f32>, p: vec3<f32>) -> f32 {
    let m = max(abs(o), abs(p));
    return max(EPS_MIN, EPS_REL * max(max(m.x, m.y), m.z));
}

fn slab(o: vec3<f32>, inv: vec3<f32>, nd: Node) -> f32 {
    let t0 = (nd.lo - o) * inv;
    let t1 = (nd.hi - o) * inv;
    let mn = min(t0, t1);
    let mx = max(t0, t1);
    let lo = max(max(max(mn.x, mn.y), mn.z), 0.0);
    let hi = min(min(mx.x, mx.y), mx.z);
    return select(INF, lo, lo <= hi);
}

fn hit_tri(o: vec3<f32>, d: vec3<f32>, tr: Tri, t_min: f32) -> f32 {
    let p = cross(d, tr.e2);
    let det = dot(tr.e1, p);
    if (abs(det) < 1e-12) { return INF; }
    let inv = 1.0 / det;
    let s = o - tr.v0;
    let u = dot(s, p) * inv;
    if (u < 0.0 || u > 1.0) { return INF; }
    let q = cross(s, tr.e1);
    let v = dot(d, q) * inv;
    if (v < 0.0 || u + v > 1.0) { return INF; }
    let t = dot(tr.e2, q) * inv;
    return select(INF, t, t > t_min);
}

struct Hit {
    t: f32,
    tri: u32,
}

// nearest hit (any_opaque: first non-glass hit, for shadow rays)
fn walk(o: vec3<f32>, d: vec3<f32>, any_opaque: bool) -> Hit {
    var h = Hit(INF, 0xFFFFFFFFu);
    if (f.nodes == 0u) { return h; }
    let inv = 1.0 / d;
    let t_min = ray_eps(o, o);
    var stack: array<u32, STACK>;
    var sp = 1u;
    stack[0] = 0u;
    loop {
        if (sp == 0u) { break; }
        sp -= 1u;
        let ni = stack[sp];
        let nd = nodes[ni];
        if (slab(o, inv, nd) >= h.t) { continue; }
        if (nd.n > 0u) {
            for (var i = nd.a; i < nd.a + nd.n; i++) {
                let tr = tris[i];
                if (any_opaque && mats[tr.mat].kind == KIND_GLASS) { continue; }
                let t = hit_tri(o, d, tr, t_min);
                if (t < h.t) {
                    h = Hit(t, i);
                    if (any_opaque) { return h; }
                }
            }
        } else {
            let l = ni + 1u;
            let r = nd.a;
            let near_l = slab(o, inv, nodes[l]) <= slab(o, inv, nodes[r]);
            stack[sp] = select(l, r, near_l);
            stack[sp + 1u] = select(r, l, near_l);
            sp += 2u;
        }
    }
    return h;
}

fn sky_radiance(d: vec3<f32>) -> vec3<f32> {
    let s = f.sky;
    if (s.uniform_sky != 0u) { return vec3<f32>(s.sky); }
    if (d.z < 0.0) { return vec3<f32>(0.30, 0.28, 0.25) * (s.sky + s.sun * 0.1); }
    let t = pow(1.0 - d.z, 3.0);
    let c = mix(vec3<f32>(0.25, 0.45, 0.85), vec3<f32>(0.78, 0.86, 0.95), t) * s.sky;
    let g = pow(max(dot(d, s.to_sun), 0.0), 32.0);
    return c + s.sun_rgb * (s.sun * s.glow * g);
}

fn onb_t(n: vec3<f32>) -> mat2x3<f32> {
    let sg = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (sg + n.z);
    let b = n.x * n.y * a;
    return mat2x3<f32>(vec3<f32>(1.0 + sg * n.x * n.x * a, sg * b, -sg * n.x), vec3<f32>(b, sg + n.y * n.y * a, -n.y));
}

fn cosine_dir(n: vec3<f32>, u1: f32, u2: f32) -> vec3<f32> {
    let r = sqrt(u1);
    let phi = TAU * u2;
    let tb = onb_t(n);
    return normalize(tb[0] * (r * cos(phi)) + tb[1] * (r * sin(phi)) + n * sqrt(max(1.0 - u1, 0.0)));
}

fn sun_dir(u1: f32, u2: f32) -> vec3<f32> {
    let s = f.sky.to_sun;
    let r = f.sky.sun_radius * sqrt(u1);
    let phi = TAU * u2;
    let tb = onb_t(s);
    return normalize(s + tb[0] * (r * cos(phi)) + tb[1] * (r * sin(phi)));
}

// the radiance the ACES fit of `resolve` turns into `v`
fn unaces(v: vec3<f32>) -> vec3<f32> {
    let y = clamp(v, vec3<f32>(0.0), vec3<f32>(0.999));
    let a = 2.43 * y - 2.51;
    let b = 0.59 * y - 0.03;
    let c = 0.14 * y;
    return (-b - sqrt(b * b - 4.0 * a * c)) / (2.0 * a);
}

fn sample_px(x: u32, y: u32) -> vec3<f32> {
    rng_state = pcg((y * f.width + x) ^ pcg(f.sample + pcg(f.seed)));
    let sx = ((f32(x) + rnd()) / f32(f.width)) * 2.0 - 1.0;
    let sy = 1.0 - ((f32(y) + rnd()) / f32(f.height)) * 2.0;
    var o = f.eye;
    var d = normalize(f.fwd + f.right * sx + f.up * sy);
    if (f.parallel != 0u) {
        o = f.eye + f.right * sx + f.up * sy;
        d = f.fwd;
    }
    var thru = vec3<f32>(1.0);
    var l = vec3<f32>(0.0);
    let sky = f.sky;
    var bounce = 0u;
    var panes = 0u;
    loop {
        let h = walk(o, d, false);
        if (h.t >= INF) {
            l += thru * sky_radiance(d);
            if (bounce == 0u && sky.sun > 0.0 && dot(d, sky.to_sun) > cos(sky.sun_radius)) {
                let omega = TAU * (1.0 - cos(sky.sun_radius));
                l += sky.sun_rgb * (sky.sun / max(omega, 1e-6));
            }
            break;
        }
        let tr = tris[h.tri];
        let m = mats[tr.mat];
        var n = normalize(cross(tr.e1, tr.e2));
        if (dot(n, d) > 0.0) { n = -n; }
        let p = o + d * h.t;
        let eps = ray_eps(o, p);
        if (m.kind == KIND_GLASS) {
            panes++;
            if (panes > MAX_PANES) { break; }
            let c = clamp(-dot(d, n), 0.0, 1.0);
            let fr = 0.04 + 0.96 * pow(1.0 - c, 5.0);
            if (rnd() < fr) {
                d = d - n * (2.0 * dot(d, n));
                o = p + n * eps;
            } else {
                thru *= mix(m.albedo, vec3<f32>(1.0), 0.6);
                o = p - n * eps;
            }
            continue;
        }
        if (m.kind == KIND_CUT && bounce == 0u) {
            l += thru * unaces(m.albedo) / f.exposure;
            break;
        }
        if (bounce == f.bounces) { break; }
        let u1 = rnd();
        let u2 = rnd();
        let po = p + n * eps;
        if (sky.sun > 0.0) {
            let s = sun_dir(u1, u2);
            let c = dot(n, s);
            if (c > 0.0 && walk(po, s, true).t >= INF) {
                l += thru * m.albedo * sky.sun_rgb * (sky.sun * c / PI);
            }
        }
        thru *= m.albedo;
        let r1 = rnd();
        let r2 = rnd();
        d = cosine_dir(n, r1, r2);
        o = po;
        if (bounce >= 2u) {
            let q = clamp(max(max(thru.x, thru.y), thru.z), 0.05, 0.95);
            if (rnd() > q) { break; }
            thru /= q;
        }
        bounce++;
    }
    return l;
}

@compute @workgroup_size(8, 8)
fn trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x;
    let y = f.row0 + id.y;
    if (x >= f.width || id.y >= f.rows || y >= f.height) { return; }
    let c = sample_px(x, y);
    // a NaN/inf sample would poison the pixel for good: drop it
    let ok = all(c == c) && max(max(c.x, c.y), c.z) < 1e6;
    let i = y * f.width + x;
    if (f.sample == 0u) { accum[i] = vec4<f32>(0.0); }
    accum[i] += select(vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(c, 1.0), ok);
}

fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= f.width || id.y >= f.height) { return; }
    let a = accum[id.y * f.width + id.x];
    let c = to_srgb(aces(a.xyz / max(a.w, 1.0) * f.exposure));
    let b = vec4<u32>(vec4<f32>(c, 1.0) * 255.0 + 0.5);
    out_px[id.y * f.stride + id.x] = b.x | (b.y << 8u) | (b.z << 16u) | (b.w << 24u);
}
