// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Realistic style: procedural surfaces by category, sky reflection and sun highlight. Appended to
// mesh.wgsl as its own module, so a failure here leaves the shaded pipelines intact.

// texture layers (group 2): x: 1 / tile size in metres, y: cos, z: sin of the rotation, w: roughness
@group(2) @binding(0) var tex_arr: texture_2d_array<f32>;
@group(2) @binding(1) var tex_smp: sampler;
// row 80: the round bodies in `tex_anchor` (x: how many, y: their first row)
@group(2) @binding(2) var<uniform> tex_par: array<vec4<f32>, 129>;

// element anchors: two texels per element, (origin, 1) then (cos, sin); w of the first is 0 when
// the element has none and is projected in world space. An arc wall with finishes has w = 300, its
// centre for the origin and in z the radius that parts the sides, below zero for a clockwise arc
@group(2) @binding(3) var tex_anchor: texture_2d<f32>;
// surface maps: rg normal xy, b roughness, a which there are (`surface_maps` in texture.rs)
@group(2) @binding(4) var tex_maps: texture_2d_array<f32>;

struct Frame {
    on: bool,
    o: vec3<f32>,
    c: f32,
    s: f32,
};

// Rows from the first of the round bodies on hold no anchors.
fn anchor_row(y: i32) -> bool {
    let g = tex_par[128];
    return (g.x == 0.0 && g.w == 0.0) || f32(y) < g.y;
}

// First texel of an element that can have an anchor, x = -1 for any other. The walls of other
// storeys (from 0x68000000 on) stand below the rows of the active one: z of row 128 of `tex_par`.
fn anchor_at(elem: u32) -> vec2<i32> {
    let none = vec2<i32>(-1, -1);
    let away = u32(tex_par[128].z);
    var e = elem - 0x48000000u;
    var row = 0u;
    if (elem < 0x48000000u || e >= 65536u) {
        e = elem - 0x68000000u;
        if (elem < 0x68000000u || e >= 65536u || away == 0u) { return none; }
        row = away;
    } else if (away > 0u && e / 1024u >= away) {
        return none;
    }
    let y = i32(row + e / 1024u);
    if (!anchor_row(y) || y >= i32(textureDimensions(tex_anchor).y)) { return none; }
    return vec2<i32>(i32((e % 1024u) * 2u), y);
}

fn anchor_frame(elem: u32) -> Frame {
    var f: Frame;
    f.on = false;
    f.o = vec3<f32>(0.0);
    f.c = 1.0;
    f.s = 0.0;
    let at = anchor_at(elem);
    if (at.x < 0) { return f; }
    let a = textureLoad(tex_anchor, at, 0);
    if (a.w < 0.5) { return f; }
    let b = textureLoad(tex_anchor, at + vec2<i32>(1, 0), 0);
    f.on = true;
    f.o = vec3<f32>(a.xy, select(a.z, 0.0, a.w > 200.0));
    f.c = b.x;
    f.s = b.y;
    return f;
}

// world vector to the element frame (rotation about the vertical axis only)
fn to_frame(v: vec3<f32>, f: Frame) -> vec3<f32> {
    return vec3<f32>(f.c * v.x + f.s * v.y, -f.s * v.x + f.c * v.y, v.z);
}

// Per-pixel extras of the higher levels; the renderer writes `false` for the lower ones, so their
// shaders do not contain them (`Looks` in renderer.rs).
const LOOK_FINISH: bool = true;
const LOOK_GRAIN: bool = true;
const LOOK_GLOW: bool = true;
const LOOK_BARS: bool = true;

fn finish_texel(elem: u32, k: u32) -> vec4<f32> {
    let at = anchor_at(elem);
    if (at.x < 0) { return vec4<f32>(0.0); }
    return textureLoad(tex_anchor, at + vec2<i32>(i32(k), 0), 0);
}

// The upright body of revolution element `elem` is (radius, axis x, y), zero when it is none:
// entries sorted by element, two texels each (`upload_elements`).
fn round_of(elem: u32) -> vec3<f32> {
    let g = tex_par[128];
    var lo = 0u;
    var hi = u32(g.x);
    for (var k = 0u; k < 27u && lo < hi; k = k + 1u) {
        let mid = (lo + hi) / 2u;
        let at = vec2<i32>(i32((mid % 1024u) * 2u), i32(u32(g.y) + mid / 1024u));
        let a = textureLoad(tex_anchor, at, 0);
        let e = u32(a.x) * 65536u + u32(a.y);
        if (e == elem) {
            return vec3<f32>(a.z, textureLoad(tex_anchor, at + vec2<i32>(1, 0), 0).xy);
        }
        if (e < elem) { lo = mid + 1u; } else { hi = mid; }
    }
    return vec3<f32>(0.0);
}

// Tag of the finish on one side of a wall, with the category bits of the bare layer's tag.
fn finish_tag(b: vec4<f32>, left: bool, tag: u32) -> u32 {
    let f = select(b.z, b.w, left);
    let cat = tag & 0x0F000000u;
    // whole numbers up to 2^24: a half taken off would be rounded away
    if (f < -0.5) { return 0x40000000u | cat | (u32(-f) - 1u); }
    // the mark of a smoothly shaded curve stays
    let curve = select(0u, tag & 0x8000u, (tag & 0xF0000000u) == 0u);
    if (f > 0.5) { return cat | curve | (u32(f) - 1u); }
    return tag;
}

// How far to the left of the line between the finishes of a wall?
fn finish_over(b: vec4<f32>, elem: u32, p: vec3<f32>) -> f32 {
    let a = finish_texel(elem, 0u);
    if (a.w > 200.0) { return a.z - sign(a.z) * distance(p.xy, a.xy); }
    return -b.y * (p.x - a.x) + b.x * (p.y - a.y) - (a.w - 100.0);
}

// First texel of entry `k` of the openings (`AnchorSet::opening_texels`), in the rows below the rounds.
fn opening_at(k: u32) -> vec2<i32> {
    let g = tex_par[128];
    let first = u32(g.y) + (u32(g.x) + 1023u) / 1024u;
    return vec2<i32>(i32((k % 1024u) * 2u), i32(first + k / 1024u));
}

// Tag of a face across the wall: the finish of its side of the frame of the nearest opening, or the
// layer itself where the layers return into the opening. Elsewhere the wall parts in its middle.
fn cross_tag(b: vec4<f32>, elem: u32, p: vec3<f32>, tag: u32) -> u32 {
    let a = finish_texel(elem, 0u);
    let count = u32(tex_par[128].w);
    let wall = f32(select(elem - 0x68000000u + 65536u, elem - 0x48000000u, elem < 0x48010000u));
    var lo = 0u;
    var hi = count;
    for (var i = 0u; i < 27u && lo < hi; i = i + 1u) {
        let mid = (lo + hi) / 2u;
        if (textureLoad(tex_anchor, opening_at(mid), 0).x < wall) { lo = mid + 1u; } else { hi = mid; }
    }
    var near = 0.02;
    var found = vec4<f32>(0.0);
    for (var k = lo; k < count && k < lo + 256u; k = k + 1u) {
        let at = opening_at(k);
        let o = textureLoad(tex_anchor, at, 0);
        if (o.x != wall) { break; }
        let q = textureLoad(tex_anchor, at + vec2<i32>(1, 0), 0);
        var along = b.xy;
        if (a.w > 200.0) {
            let r = normalize(o.yz - a.xy);
            along = vec2<f32>(-r.y, r.x);
        }
        let d = max(abs(dot(p.xy - o.yz, along)) - o.w, abs(p.z - q.y) - q.z);
        if (d < near) {
            near = d;
            found = q;
        }
    }
    let left = finish_over(b, elem, p) > found.x;
    if ((u32(found.w) & select(1u, 2u, left)) != 0u) { return tag; }
    return finish_tag(b, left, tag);
}

// Does the face run across the wall?
fn is_cross(b: vec4<f32>, elem: u32, p: vec3<f32>, n: vec3<f32>) -> bool {
    let a = finish_texel(elem, 0u);
    var across = vec2<f32>(-b.y, b.x);
    if (a.w > 200.0) { across = normalize(p.xy - a.xy); }
    return abs(dot(across, n.xy)) < 0.3;
}

// Realistic faces. What is the same over a whole face is found here and not per pixel:
// - a layered wall is drawn finished, with the finish of the side instead of the bare layer. On a
//   cross face (a reveal, a free end, a top) `face.x` is -1 and the pixel finds its side, or the
//   vertex decides for its triangle. Any other face lies on one side;
// - a coloured body hands on its material layer and where its own x axis points, face = (layer, x, y).
@vertex
fn vs_real(v: VIn) -> VOut {
    var o = xform(v);
    if (o.elem >= 0x48000000u && o.elem < 0x68010000u) {
        let b = finish_texel(o.elem, 1u);
        // layers and colours only: the fill of a section cut keeps its tag
        if ((b.z != 0.0 || b.w != 0.0) && (o.tag & 0xB0000000u) == 0u) {
            if (!is_cross(b, o.elem, o.world, o.nrm)) {
                o.tag = finish_tag(b, finish_over(b, o.elem, o.world) > 0.0, o.tag);
            } else if (LOOK_FINISH) {
                o.face.x = -1.0;
            } else {
                o.tag = cross_tag(b, o.elem, o.world, o.tag);
            }
        }
    }
    if ((o.tag & 0xF0000000u) == 0x40000000u && o.face.x >= 0.0) {
        let ax = v.m0.xy / max(length(v.m0.xy), 1e-12);
        let x = select(vec2<f32>(1.0, 0.0), ax, dot(ax, ax) > 0.5);
        var layer = 0u;
        if (u.fx.z > 0.5) { layer = rgb_layer(o.tag); }
        o.face = vec3<f32>(f32(layer), x);
    }
    // a smooth plain face has nothing else to say: its body of revolution, radius above zero
    if ((o.tag & 0xF0008000u) == 0x8000u && o.face.x == 0.0) { o.face = round_of(o.elem); }
    return o;
}

// surface coordinates: the two world axes best facing the normal
fn surface_uv(p: vec3<f32>, n: vec3<f32>) -> vec2<f32> {
    let a = abs(n);
    if (a.z >= a.x && a.z >= a.y) { return p.xy; }
    if (a.x >= a.y) { return p.yz; }
    return p.xz;
}

// the axis `surface_uv` takes as u (k = 0) or v (k = 1)
fn surface_axis(n: vec3<f32>, k: u32) -> vec3<f32> {
    let a = abs(n);
    if (a.z >= a.x && a.z >= a.y) { return select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), k == 1u); }
    if (a.x >= a.y) { return select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), k == 1u); }
    return select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), k == 1u);
}

// element frame vector back to world (inverse of to_frame)
fn from_frame(v: vec3<f32>, f: Frame) -> vec3<f32> {
    return vec3<f32>(f.c * v.x - f.s * v.y, f.s * v.x + f.c * v.y, v.z);
}

// table w: roughness + 2 * metallic eighths (`pack_surface` in texture.rs)
fn tex_surface(w: f32) -> vec2<f32> {
    let m = floor(w * 0.5);
    return vec2<f32>(w - 2.0 * m, m / 8.0);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Texture layer + 1 of a face that carries a colour instead of a layer (component bodies): the
// layer of the material look with that colour. Rows 64.. of the table hold colour + 1 per layer.
fn rgb_layer(tag: u32) -> u32 {
    if ((tag & 0xF0000000u) != 0x40000000u) { return 0u; }
    // the two low bits may carry a grain direction (`grain_of`): an exact colour goes first
    let want = f32((tag & 0xFFFFFFu) + 1u);
    let base = f32((tag & 0xFFFFFCu) + 1u);
    var near = 0u;
    for (var k = 0u; k < 16u; k = k + 1u) {
        let r = tex_par[64u + k];
        let d = r - vec4<f32>(base);
        if (any(r == vec4<f32>(want))) {
            let e = vec4<u32>(r == vec4<f32>(want));
            return k * 4u + 1u + select(select(select(3u, 2u, e.z == 1u), 1u, e.y == 1u), 0u, e.x == 1u);
        }
        let m = vec4<u32>((d >= vec4<f32>(0.0)) & (d < vec4<f32>(4.0)));
        if (near == 0u && any(m == vec4<u32>(1u))) {
            near = k * 4u + 1u + select(select(select(3u, 2u, m.z == 1u), 1u, m.y == 1u), 0u, m.x == 1u);
        }
    }
    return near;
}

// Axis of the grain of a wooden part, 1..3 for the body's own x, y, z; 0 without one.
fn grain_of(tag: u32, layer: u32) -> u32 {
    let k = layer - 1u;
    return (tag ^ (u32(max(tex_par[64u + k / 4u][k % 4u], 1.0)) - 1u)) & 3u;
}

// x: brightness variation, y: roughness
fn surface(tag: u32, uv: vec2<f32>) -> vec2<f32> {
    let fine = vnoise2(uv * 24.0);
    let wide = vnoise2(uv * 2.5);
    switch (tag) {
        case 5u: { return vec2<f32>(0.82 + 0.3 * vnoise2(vec2<f32>(uv.x * 40.0, uv.y * 1.5)), 0.45); }
        case 8u, 25u: { return vec2<f32>(1.0, 0.08); }
        case 9u: { return vec2<f32>(1.0, 0.3); }
        case 11u: { return vec2<f32>(0.9 + 0.12 * fine + 0.06 * wide, 0.5); }
        case 20u, 23u: { return vec2<f32>(0.78 + 0.4 * fine, 0.95); }
        case 21u: { return vec2<f32>(0.72 + 0.5 * fine * wide + 0.1 * wide, 0.95); }
        case 22u: { return vec2<f32>(0.85 + 0.3 * vnoise2(uv * 60.0), 0.9); }
        case 24u: { return vec2<f32>(0.85 + 0.2 * step(0.06, fract(uv.x * 5.0)) * step(0.06, fract(uv.y * 5.0)), 0.8); }
        default: { return vec2<f32>(0.95 + 0.06 * fine + 0.04 * wide, 0.7); }
    }
}

// One way of laying a picture on a face: coordinates in metres, their screen derivatives, the
// world directions they grow in, the point the slow tone drifts are read at, and its share.
struct Proj {
    su: vec2<f32>,
    sx: vec2<f32>,
    sy: vec2<f32>,
    au: vec3<f32>,
    av: vec3<f32>,
    wp: vec2<f32>,
    w: f32,
};

// The box projection along world axis `a` (0 x, 1 y, 2 z), for a point already in its frame.
fn box_proj(a: u32, p: vec3<f32>, qx: vec3<f32>, qy: vec3<f32>, w: f32) -> Proj {
    var n = vec3<f32>(0.0);
    n[a] = 1.0;
    let su = surface_uv(p, n);
    return Proj(su, surface_uv(qx, n), surface_uv(qy, n), surface_axis(n, 0u), surface_axis(n, 1u), su, w);
}

// Round the body by arc and height. The picture's step once round is taken to the nearest whole
// number of repeats along both of its sides, so it closes without a seam however it is turned.
// `d` from the axis to the point, horizontal; `par` the layer's row (1/scale, cos, sin).
fn arc_proj(d: vec2<f32>, p: vec3<f32>, qx: vec3<f32>, qy: vec3<f32>, radius: f32, par: vec4<f32>, out: f32, w: f32) -> Proj {
    let rho = max(length(d), 1e-4);
    let t = vec2<f32>(-d.y, d.x) / rho * out;
    let rot = mat2x2<f32>(par.y, par.z, -par.z, par.y);
    let round_once = rot * vec2<f32>(6.2831853 * radius * par.x, 0.0);
    var m = floor(round_once + vec2<f32>(0.5));
    // a body thinner than one tile still takes one
    if (m.x == 0.0 && m.y == 0.0) {
        if (abs(round_once.x) >= abs(round_once.y)) { m.x = sign(round_once.x); } else { m.y = sign(round_once.y); }
    }
    // metres of surface coordinate per radian: what the turn and scale of the layer make `m` of
    let k = transpose(rot) * m / (6.2831853 * par.x);
    let su = k * (atan2(d.y, d.x) * out) + vec2<f32>(0.0, p.z);
    let sx = k * (dot(qx.xy, t) / rho) + vec2<f32>(0.0, qx.z);
    let sy = k * (dot(qy.xy, t) / rho) + vec2<f32>(0.0, qy.z);
    // the drifts of tone must close round the body: read them by place, not by arc
    return Proj(su, sx, sy, vec3<f32>(t, 0.0), vec3<f32>(0.0, 0.0, 1.0), vec2<f32>(p.x + 0.7 * p.y, p.z), w);
}

struct Tile {
    col: vec3<f32>,
    height: f32,
    tone: f32,
    tilt: vec3<f32>,
    // roughness from the material's map, below 0 without one
    rough: f32,
};

fn tile_of(q: Proj, k: u32, par: vec4<f32>) -> Tile {
    let rot = mat2x2<f32>(par.y, par.z, -par.z, par.y);
    let uv = rot * q.su * par.x;
    let gx = rot * q.sx * par.x;
    let gy = rot * q.sy * par.x;
    let t0 = textureSampleGrad(tex_arr, tex_smp, uv, k, gx, gy);
    // drifts of tone over metres: a wide face does not show its tile repeating
    let tone = mix(1.0, 0.88 + 0.13 * vnoise2(q.wp * 0.9) + 0.10 * vnoise2(q.wp * 0.23 + vec2<f32>(4.1, 9.7)) + 0.06 * vnoise2(q.wp * 0.07 + vec2<f32>(1.3, 5.9)), u.fx.w);
    var res = Tile(t0.rgb, t0.a, tone, vec3<f32>(0.0), -1.0);
    // relief from the image: brightness slope one texel across, as a tilt along the projection
    // axes. wind.z > 0.5 (the lite level): one sample per pixel, no relief
    if (u.wind.z < 0.5) {
        let e = 1.0 / f32(textureDimensions(tex_arr).x);
        let hu = textureSampleGrad(tex_arr, tex_smp, uv + vec2<f32>(e, 0.0), k, gx, gy).a;
        let hv = textureSampleGrad(tex_arr, tex_smp, uv + vec2<f32>(0.0, e), k, gx, gy).a;
        let g = transpose(rot) * vec2<f32>(hu - t0.a, hv - t0.a);
        res.tilt = g.x * q.au + g.y * q.av;
    }
    // the material's tone layer: its own repeat, far longer than the tile, the same turn
    let tr = tex_par[96u + k / 2u];
    let ts = u32(tr[(k % 2u) * 2u]);
    if (ts > 0u) {
        let f = tr[(k % 2u) * 2u + 1u];
        let c = textureSampleGrad(tex_maps, tex_smp, rot * q.su * f, ts - 1u, rot * q.sx * f, rot * q.sy * f);
        res.col = res.col * srgb_to_linear(c.rgb);
    }
    let slot = u32(tex_par[80u + k / 4u][k % 4u]);
    // the lite level reads neither map
    if (slot > 0u && u.wind.z < 0.5) {
        let m = textureSampleGrad(tex_maps, tex_smp, uv, slot - 1u, gx, gy);
        let has = u32(m.a * 3.0 + 0.5);
        if ((has & 2u) != 0u) { res.rough = m.b; }
        if ((has & 1u) != 0u && u.wind.z < 0.5) {
            // the picture's up is against v; its lean takes the place of the height tilt
            let xy = m.rg * 2.0 - vec2<f32>(1.0);
            let g = transpose(rot) * vec2<f32>(xy.x, -xy.y) / sqrt(max(1.0 - dot(xy, xy), 0.04));
            res.tilt = -(g.x * q.au + g.y * q.av) / 5.0;
        }
    }
    return res;
}

// Share of a projection whose axis component is `a`, the largest being `m`: one alone except in a
// narrow band about the diagonals.
fn share(a: f32, m: f32) -> f32 {
    let x = max(a - m + 0.2, 0.0);
    return x * x;
}

// Still ripples of water: the slope of three octaves of value noise, read by place alone, so a
// picture repeats. xy: slope; z: the share too fine for a pixel `foot` metres wide.
fn ripple(p: vec2<f32>, foot: f32) -> vec3<f32> {
    var slope = vec2<f32>(0.0);
    var lost = 0.0;
    var wave = 0.9;
    var q = p;
    for (var j = 0u; j < 3u; j = j + 1u) {
        // each octave turned, so no lattice direction shows
        q = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * q + vec2<f32>(3.7, 1.9);
        let at = q / wave * vec2<f32>(1.0, 1.6);
        let h = vnoise2(at);
        let g = vec2<f32>(vnoise2(at + vec2<f32>(0.12, 0.0)) - h, vnoise2(at + vec2<f32>(0.0, 0.12)) - h) / 0.12;
        let seen = 1.0 - smoothstep(wave * 0.15, wave * 0.5, foot);
        slope = slope + g * 0.09 * seen;
        lost = lost + (1.0 - seen) / 3.0;
        wave = wave * 0.45;
    }
    return vec3<f32>(slope, lost);
}

// Sun highlight from a microfacet model: GGX distribution, Smith visibility, Schlick Fresnel.
// Returns the reflected radiance per unit of (n.l) lighting, so the caller multiplies by the
// lit amount. A rough surface spreads a weak glow, a smooth one a tight bright spot.
fn ggx_sun(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, h: vec3<f32>, rough: f32, f0: vec3<f32>) -> vec3<f32> {
    let nl = max(dot(n, l), 1e-3);
    let nv = max(dot(n, v), 1e-3);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let a = max(rough * rough, 0.04);
    let a2 = a * a;
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (3.14159265 * dd * dd);
    let k = (rough + 1.0) * (rough + 1.0) * 0.125;
    let g = (nl / (nl * (1.0 - k) + k)) * (nv / (nv * (1.0 - k) + k));
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    // a sun grazing the surface lights nothing: the denominator would blow up there
    return min(d * g * f / (4.0 * nl * nv), vec3<f32>(6.0)) * smoothstep(0.0, 0.08, nl);
}

// Foliage: a soft mass of leaves. Wrapped diffuse (light reaches past the terminator), no sun
// highlight (roughness 0.9), light through the leaves when the crown is seen against the sun,
// and a tone of its own per placement (hue towards yellow-green or blue-green, value).
fn foliage(base0: vec3<f32>, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, world: vec3<f32>, px: vec2<f32>, seed: u32) -> vec3<f32> {
    let h1 = f32(seed & 0xFFFFu) / 65535.0;
    let h2 = f32(seed >> 16u) / 65535.0;
    let hue = mix(vec3<f32>(0.90, 1.0, 1.06), vec3<f32>(1.10, 1.03, 0.80), h1);
    // a cluster of leaves of its own tone: hue and value drift over the crown
    let cl = vnoise(world * 1.9 + vec3<f32>(f32(seed & 255u), 0.0, 0.0));
    let drift = mix(vec3<f32>(0.86, 0.97, 1.08), vec3<f32>(1.14, 1.04, 0.78), smoothstep(0.2, 0.8, cl));
    var base = base0 * hue * drift * (0.70 + 0.26 * h2 + 0.30 * cl) * (0.66 + 0.5 * smoothstep(0.25, 0.7, vnoise(world * 3.3 + vec3<f32>(1.7, 9.1, 3.3))));
    // less saturated greens
    let grey = vec3<f32>(dot(base, vec3<f32>(0.3, 0.59, 0.11)));
    base = mix(base, grey, 0.28);
    let ndl = dot(n, l);
    let wrap = clamp((ndl + 0.5) / 1.5, 0.0, 1.0);
    let shadow = sun_light(world, n);
    var ao = ambient_occ(px);
    if (u.params.z < 0.5) { ao = mix(0.8, 1.0, smoothstep(0.0, 0.9, world.z - u.view.w)); }
    let sky = vec3<f32>(0.80, 0.88, 1.0);
    let bounce = vec3<f32>(0.42, 0.39, 0.35);
    let hemi = mix(bounce, sky, n.z * 0.5 + 0.5);
    let sun_c = u.sun.xyz;
    var c = base * (hemi * 0.62 * ao + sun_c * wrap * shadow * 0.85);
    // translucency: the side away from the sun glows when the eye looks towards the sun
    let against = pow(clamp(dot(v, -l), 0.0, 1.0), 3.0);
    let through = clamp(0.35 - ndl, 0.0, 1.0);
    c += base * vec3<f32>(0.85, 1.0, 0.45) * against * through * mix(0.35, 1.0, shadow) * 0.9;
    // only a faint sky sheen at grazing angles (rough)
    let fres = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0);
    c = mix(c, mix(bounce, sky, 0.7) * ao, fres * 0.1 * 0.5);
    return select(tone_out(c * u.tone.x, px / u.view.xy), c * u.tone.x, hdr_out());
}

// The mean of the earlier samples of this still frame (accumulation path; a placeholder
// elsewhere, never read there): what screen-space reflections find.
@group(1) @binding(6) var prev_tex: texture_2d<f32>;

// Screen-space reflections are on: flag 4 of `post.x`, and an earlier sample of this view exists.
fn ssr_on() -> bool {
    return hdr_out() && (u32(u.post.x + 0.5) & 4u) != 0u && (u.post.z > 0.5 || ssr_live());
}

// A moving frame (no earlier samples) mirrors the frame before it, moved onto this view by `prev_vp`.
fn ssr_live() -> bool {
    return (u32(u.post.x + 0.5) & 8u) != 0u;
}

// Noise of the turned rays: the sample number of a still frame, a counter of a moving one.
fn ssr_seed() -> f32 {
    return select(u.post.z, u.live.x, ssr_live());
}

fn edge_fade(uv: vec2<f32>) -> f32 {
    return smoothstep(0.0, 0.08, min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)));
}

// Mirror ray turned within a cone that widens with roughness, a new turn per sample: the
// samples average into a blurred (glossy) reflection.
fn glossy(r: vec3<f32>, n: vec3<f32>, rough: f32, px: vec2<f32>) -> vec3<f32> {
    let a = hash21(px + vec2<f32>(ssr_seed() * 17.0, 3.0));
    let b = hash21(px.yx + vec2<f32>(5.0, ssr_seed() * 29.0));
    let z = 2.0 * a - 1.0;
    let ph = 6.2831853 * b;
    let q = sqrt(max(1.0 - z * z, 0.0));
    var d = normalize(r + vec3<f32>(q * cos(ph), q * sin(ph), z) * (rough * rough * 0.9));
    if (dot(d, n) < 0.0) { d = d - 2.0 * dot(d, n) * n; }
    return d;
}

// Screen-space reflection: the ray from `p` along `r` marches the depth pre-pass in growing
// steps; where it passes just behind a surface, that pixel of the earlier samples' mean is the
// mirror image (radiance; the sky or ground behind a half-covered pixel added). w: share found
// on screen (fades at the frame's edges), the rest is left to the sky.
fn ssr(p: vec3<f32>, n: vec3<f32>, r: vec3<f32>, px: vec2<f32>, pane: bool) -> vec4<f32> {
    let dist = eye_len(p);
    let reach = max(dist, 4.0) * 1.5;
    let j = hash21(px * 0.731 + vec2<f32>(ssr_seed() * 7.0, 11.0));
    let last = vec2<i32>(u.view.xy) - vec2<i32>(1);
    var prev_t = 0.0;
    // a moving frame marches half as far: a mirror there is a glance, not a picture
    let steps = select(24, 12, ssr_live());
    for (var k = 0; k < steps; k = k + 1) {
        let f = (f32(k) + j) / f32(steps);
        let t = reach * f * f + dist * 0.004 + 0.02;
        let q = p + r * t;
        let c = u.view_proj * vec4<f32>(q, 1.0);
        if (c.w <= 1e-5) { break; }
        let ndc = c.xyz / c.w;
        if (abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) { break; }
        let sp = vec2<f32>((ndc.x * 0.5 + 0.5) * u.view.x, (0.5 - ndc.y * 0.5) * u.view.y);
        let sd = textureLoad(depth_tex, clamp(vec2<i32>(sp), vec2<i32>(0), last), 0).x;
        // reverse depth: the surface seen there is nearer than the ray point
        if (sd > ndc.z) {
            let hp = world_at(floor(sp) + 0.5, sd);
            // the mirror's own plane (a texel spans metres of it at grazing angles), or what
            // lies behind it, is never its mirror image
            if (dot(hp - p, n) < 0.01 + dist * 0.004) {
                prev_t = t;
                continue;
            }
            let behind = eye_len(q) - eye_len(hp);
            if (behind < max((t - prev_t) * 2.0, 0.05 + dist * 0.01)) {
                let dims = vec2<f32>(textureDimensions(prev_tex));
                // where the hit was in the frame before
                var puv = sp / u.view.xy;
                if (ssr_live()) {
                    let pc = u.prev_vp * vec4<f32>(hp, 1.0);
                    if (pc.w <= 1e-5) { return vec4<f32>(0.0); }
                    puv = vec2<f32>(pc.x / pc.w * 0.5 + 0.5, 0.5 - pc.y / pc.w * 0.5);
                    if (puv.x < 0.0 || puv.x >= 1.0 || puv.y < 0.0 || puv.y >= 1.0) { return vec4<f32>(0.0); }
                }
                let tp = clamp(vec2<i32>(puv * dims), vec2<i32>(0), vec2<i32>(dims) - vec2<i32>(1));
                let m = textureLoad(prev_tex, tp, 0);
                let o = world_at(sp, 1.0);
                let bd = normalize(world_at(sp, 0.5) - o);
                var back = sky_env(o, bd, false);
                // no meadow is painted there: a pane mirrors the surroundings the picture has
                if (pane && !painted_sky()) { back = sky_dir(bd); }
                let rad = m.rgb / max(u.tone.x, 1e-4) + back * (1.0 - clamp(m.a, 0.0, 1.0));
                // the frame before has nothing past its own rim: the picture fades out towards it
                let edge = edge_fade(sp / u.view.xy) * select(1.0, edge_fade(puv), ssr_live());
                return vec4<f32>(rad, edge);
            }
            // passed behind something thick: what it would mirror is hidden from the frame
            break;
        }
        prev_t = t;
    }
    return vec4<f32>(0.0);
}

// Something stands between `p` and the point `q` of a pane: a short march through the depth
// pre-pass, so furniture and walls shade softly (each sample aims at another point).
fn pane_seen(p: vec3<f32>, n: vec3<f32>, q: vec3<f32>, px: vec2<f32>) -> f32 {
    let way = q - p;
    let len = length(way);
    let dir = way / max(len, 1e-3);
    let reach = min(len * 0.9, 3.5);
    let j = hash21(px * 0.917 + vec2<f32>(u.post.z * 13.0, 5.0));
    let last = vec2<i32>(u.view.xy) - vec2<i32>(1);
    for (var k = 0; k < 10; k = k + 1) {
        let t = reach * pow((f32(k) + j + 0.3) / 10.3, 1.6);
        let w = p + n * 0.02 + dir * t;
        let c = u.view_proj * vec4<f32>(w, 1.0);
        if (c.w <= 1e-5) { break; }
        let ndc = c.xyz / c.w;
        if (abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0 || ndc.z <= 0.0) { break; }
        let sp = vec2<f32>((ndc.x * 0.5 + 0.5) * u.view.x, (0.5 - ndc.y * 0.5) * u.view.y);
        let sd = textureLoad(depth_tex, clamp(vec2<i32>(sp), vec2<i32>(0), last), 0).x;
        if (sd > ndc.z) {
            let behind = eye_len(w) - eye_len(world_at(floor(sp) + 0.5, sd));
            if (behind > 0.02 && behind < 0.35) { return 0.0; }
        }
    }
    return 1.0;
}

// Daylight through the panes around the camera, as a share of the open sky's on a surface. The
// later samples look along the way to one pane each; the mean holds the share that arrives.
fn pane_light(p: vec3<f32>, n: vec3<f32>, px: vec2<f32>) -> f32 {
    let cnt = i32(u.room[0].x);
    if (cnt < 1) { return 0.0; }
    var sum = 0.0;
    for (var k = 0; k < cnt; k = k + 1) {
        let c = u.room[1 + 2 * k];
        let m = u.room[2 + 2 * k].xyz;
        let w = c.xyz - p;
        let dd = max(dot(w, w), 1e-3);
        let dir = w / sqrt(dd);
        // light bounced on the way softens the terminator
        let cr = clamp((dot(n, dir) + 0.25) / 1.25, 0.0, 1.0);
        let cs = max(dot(m, -dir), 0.0);
        sum = sum + c.w * cr * cs / (3.14159265 * dd + c.w);
    }
    if (u.post.z > 0.5 && sum > 1e-3) {
        let k = i32(u.post.z) % cnt;
        let c = u.room[1 + 2 * k];
        let m = u.room[2 + 2 * k].xyz;
        let side = normalize(cross(m, select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), abs(m.z) > 0.9)));
        let hs = sqrt(c.w) * 0.5;
        let a = (2.0 * fract(u.post.z * 0.754877) - 1.0) * hs;
        let b = (2.0 * fract(u.post.z * 0.569840) - 1.0) * hs;
        sum = sum * mix(0.25, 1.0, pane_seen(p, n, c.xyz + side * a + cross(side, m) * b, px));
    }
    return sum;
}

@fragment
fn fs_real(i: VOut) -> @location(0) vec4<f32> {
    // derivatives first, in uniform control flow; sampling below uses explicit gradients
    let dp_x = dpdx(i.world);
    let dp_y = dpdy(i.world);
    set_facet(i, dp_x, dp_y);
    let duv_x = dpdx(i.uv);
    let duv_y = dpdy(i.uv);
    if (i.tag >= 0x80000000u || clipped(i.world) || face_dropped(i.tag, i.clip.xy, i.elem)) { discard; }
    let selected = is_selected(i.elem);
    let hovered = is_hovered(i.elem);
    var n = normalize(i.nrm);
    // a smooth face reads its interpolated normal; the flat one is its first corner's
    if ((i.tag & 0xF0008000u) == 0x8000u) { n = normalize(i.snrm); }
    let to_eye = u.eye.xyz - i.world;
    n = eye_side(n, dp_x, dp_y, to_eye);
    if ((i.tag & 0xF0000000u) == 0x10000000u) {
        let pc = vec3<f32>(f32((i.tag >> 16u) & 255u), f32((i.tag >> 8u) & 255u), f32(i.tag & 255u)) / 255.0;
        return vec4<f32>(mark(srgb_to_linear(pc), n, to_eye, selected, hovered, i.elem), 1.0);
    }
    var face = i.tag;
    let cross_face = LOOK_FINISH && i.face.x < -0.5;
    if (cross_face) {
        let b = finish_texel(i.elem, 1u);
        face = cross_tag(b, i.elem, i.world, i.tag);
    }
    let tag = base_tag(face);
    let v = normalize(to_eye);
    if (is_card(i.tag)) {
        let tx = card_texel(i.uv, duv_x, duv_y, i.tag);
        if (tx.x < 0.5) { discard; }
        let leaves = foliage(palette(tag) * card_tone(i.tag, tx.y), normalize(i.snrm), v, normalize(-u.light_dir.xyz), i.world, i.clip.xy, i.seed);
        return vec4<f32>(mark(leaves, n, to_eye, selected, hovered, i.elem), 1.0);
    }
    if ((i.tag & 0xF0000000u) == 0x50000000u) {
        if (leaf_cut(i.world, i.snrm, length(dp_x) + length(dp_y))) { discard; }
        // the inside of the crown seen through its holes: turned normal, darker
        let back = dot(normalize(i.nrm), to_eye) < 0.0;
        let sn = select(normalize(i.snrm), -normalize(i.snrm), back);
        let leaves = foliage(palette(tag), sn, v, normalize(-u.light_dir.xyz), i.world, i.clip.xy, i.seed) * select(1.0, 0.55, back);
        return vec4<f32>(mark(leaves, n, to_eye, selected, hovered, i.elem), 1.0);
    }
    let dist = eye_len(i.world);
    // fades with distance: a pattern finer than a pixel would only shimmer
    let detail = u.fx.w * (1.0 - smoothstep(25.0, 120.0, dist));
    let s = surface(tag, surface_uv(i.world, n));
    let tone = mix(1.0, s.x, detail);
    var rough = s.y;
    var metal = 0.0;
    var base = palette(tag) * tone;
    var wet = tag == 25u;
    // image texture: world-metre box projection, flat colour when switched off
    var layer = tex_layer(face);
    // a component's parts are small and turned every way: their pattern stays a faint one
    let plain = base;
    let part = layer == 0u;
    if (part && cross_face && u.fx.z > 0.5) {
        layer = rgb_layer(face);
    } else if (part && (face & 0xF0000000u) == 0x40000000u) {
        layer = u32(i.face.x + 0.5);
    }
    if (layer > 0u && u.fx.z * u.fx.w > 0.5) {
        let k = layer - 1u;
        let par = tex_par[k];
        // anchored element: project in its own frame so the pattern follows it
        var pw = i.world;
        var nw = n;
        var qx = dp_x;
        var qy = dp_y;
        let fr = anchor_frame(i.elem);
        if (fr.on) {
            pw = to_frame(i.world - fr.o, fr);
            nw = to_frame(n, fr);
            qx = to_frame(dp_x, fr);
            qy = to_frame(dp_y, fr);
        }
        var proj: array<Proj, 3>;
        var count = 1u;
        let curved = (i.tag & 0xF0008000u) == 0x8000u && !cross_face;
        // the axis is known in the world, whatever frame the element has
        let d = i.world.xy - i.face.yz;
        var radial = 0.0;
        if (curved && i.face.x > 0.0) { radial = dot(n.xy, d) / max(length(n.xy) * length(d), 1e-6); }
        if (abs(radial) > 0.9) {
            // sides wrap round the body, the near-flat top of a dome takes the plan
            let h = length(n.xy);
            let v = abs(n.z);
            let m = max(h, v);
            let ws = share(h, m);
            let wt = share(v, m);
            proj[0] = arc_proj(d, i.world, dp_x, dp_y, i.face.x, par, sign(radial), ws / (ws + wt));
            if (wt > 0.0) {
                proj[1] = box_proj(2u, i.world, dp_x, dp_y, wt / (ws + wt));
                count = 2u;
            }
        } else if (curved) {
            // any other round face: the three box projections, blended by the normal
            let a = abs(nw);
            let m = max(a.x, max(a.y, a.z));
            var sum = 0.0;
            count = 0u;
            for (var axis = 0u; axis < 3u; axis = axis + 1u) {
                let w = share(a[axis], m);
                if (w > 0.0) {
                    proj[count] = box_proj(axis, pw, qx, qy, w);
                    sum = sum + w;
                    count = count + 1u;
                }
            }
            for (var j = 0u; j < count; j = j + 1u) { proj[j].w = proj[j].w / sum; }
        } else {
            var su = surface_uv(pw, nw);
            var sx = surface_uv(qx, nw);
            var sy = surface_uv(qy, nw);
            var ax_u = surface_axis(nw, 0u);
            var ax_v = surface_axis(nw, 1u);
            let wp = su;
            // a pitched face (roof, ramp) is projected along its slope: courses run level, down
            // the fall line, and keep their size however steep the face is
            let az = abs(nw.z);
            if (!fr.on && !part && az > 0.15 && az < 0.985) {
                let nn = nw * select(-1.0, 1.0, nw.z > 0.0);
                let fall = normalize(vec3<f32>(nn.x * nn.z, nn.y * nn.z, -(1.0 - nn.z * nn.z)));
                let level = normalize(vec3<f32>(-fall.y, fall.x, 0.0));
                ax_u = level;
                ax_v = fall;
                su = vec2<f32>(dot(pw, level), dot(pw, fall));
                sx = vec2<f32>(dot(qx, level), dot(qx, fall));
                sy = vec2<f32>(dot(qy, level), dot(qy, fall));
            }
            if (LOOK_GRAIN && part && !cross_face) {
                let gr = grain_of(face, layer);
                if (gr > 0u) {
                    // along the member; its cut ends keep the plain projection
                    let ax = i.face.yz;
                    var dir = vec3<f32>(0.0, 0.0, 1.0);
                    if (gr == 1u) { dir = vec3<f32>(ax, 0.0); }
                    if (gr == 2u) { dir = vec3<f32>(-ax.y, ax.x, 0.0); }
                    let along = dir - nw * dot(dir, nw);
                    if (dot(along, along) > 0.25) {
                        let t1 = normalize(along);
                        let t2 = cross(nw, t1);
                        su = vec2<f32>(dot(pw, t1), dot(pw, t2));
                        sx = vec2<f32>(dot(qx, t1), dot(qx, t2));
                        sy = vec2<f32>(dot(qy, t1), dot(qy, t2));
                    }
                }
            }
            proj[0] = Proj(su, sx, sy, ax_u, ax_v, wp, 1.0);
        }
        var col = vec3<f32>(0.0);
        var height = 0.0;
        var drift = 0.0;
        var tilt = vec3<f32>(0.0);
        var mapped = 0.0;
        for (var j = 0u; j < count; j = j + 1u) {
            let q = proj[j];
            let t = tile_of(q, k, par);
            col = col + t.col * q.w;
            height = height + t.height * q.w;
            drift = drift + t.tone * q.w;
            var lean = t.tilt;
            // box projections of an anchored element speak in its frame; the arc and the plan
            // of a round body in the world's
            if (fr.on && abs(radial) <= 0.9) { lean = from_frame(lean, fr); }
            tilt = tilt + lean * q.w;
            mapped = mapped + t.rough * q.w;
        }
        base = col;
        if (part) { base = mix(plain, base, 0.4); }
        base = base * drift;
        // the alpha of a layer is its height: recesses (joints, laps) sit darker and rougher
        base = base * mix(1.0, mix(0.72, 1.06, smoothstep(0.0, 0.7, height)), u.fx.w * (1.0 - (select(0.0, 0.6, part))));
        // a water layer carries 32 above its roughness and metallic
        let flag = select(0.0, 32.0, par.w >= 32.0);
        wet = wet || flag > 0.0;
        let sf = tex_surface(par.w - flag);
        rough = clamp(sf.x + 0.3 * (0.5 - height) * u.fx.w, 0.0, 1.0);
        metal = sf.y;
        if (mapped >= 0.0) { rough = mapped; }
        // fades with distance like the other detail
        if (u.wind.z < 0.5) { n = normalize(n - tilt * 5.0 * detail); }
    }

    // water with ripples set in the view: level tops only, the slope replaces the picture's relief
    wet = wet && u.live.y > 0.0 && n.z > 0.9;
    if (wet) {
        // the lite level keeps the water flat: no noise per pixel
        var w = vec3<f32>(0.0);
        // the pixel is long and thin on water seen flat: its mean side keeps the small waves
        if (u.wind.z < 0.5) { w = ripple(i.world.xy, sqrt(length(dp_x) * length(dp_y))); }
        n = normalize(vec3<f32>(-w.xy * u.live.y, 1.0));
        rough = 0.08 + 0.22 * w.z;
        metal = 0.0;
        base = base * 0.55;
    }

    let l = normalize(-u.light_dir.xyz);
    let sun = max(dot(n, l), 0.0) * sun_light(i.world, n);
    var ao = ambient_occ_at(i.clip.xy, i.world);
    if (u.params.z < 0.5) { ao = mix(0.8, 1.0, smoothstep(0.0, 0.9, i.world.z - u.view.w)); }
    let aoc = ao_bounce(ao, clamp(base, vec3<f32>(0.0), vec3<f32>(1.0)));
    var hemi = cool_fill(sky_ambient(n));
    if (u.room[0].w > 0.0) {
        // indoors the sky comes through the panes; bounces give the rest, warmed by the finishes
        let open = mix(u.sky[1].xyz, u.sky[0].xyz, 0.6);
        let inside = open * (vec3<f32>(1.0, 0.97, 0.92) * u.room[0].y + vec3<f32>(pane_light(i.world, n, i.clip.xy) * 1.6));
        hemi = mix(hemi, inside, u.room[0].w);
    }
    // indoors the eye is adapted to the room: a patch of sun stays bright without burning out
    let sun_c = u.sun.xyz * mix(1.0 + 0.45 * low_sun(), 0.45, u.room[0].w);
    // a bare metal of a building is dull: what it mirrors is so blurred that it lights the surface
    // like daylight; the small parts of a component touch each other, there the sun is weaker too
    let contact = select(1.0, mix(0.7, 1.0, ao), part);
    var c = base * (hemi * 0.62 * aoc + sun_c * sun * contact) * (1.0 - 0.15 * metal);

    // highlight and Fresnel sky reflection, both by roughness
    let h = normalize(l + v);
    let spec_c = mix(vec3<f32>(1.0), base * 1.6, metal);
    let power = mix(160.0, 12.0, rough);
    c += sun_c * ggx_sun(n, v, l, h, rough, mix(vec3<f32>(0.04), base, metal)) * sun * mix(1.0, ao, 0.7);
    // a dielectric also keeps a wide soft sheen, so rough finishes do not go dead next to the sharp lobe
    c += sun_c * spec_c * pow(max(dot(n, h), 0.0), power) * sun * (1.0 - rough) * 0.3 * (1.0 - metal);
    let fres = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0);
    var r = reflect(-v, n);
    // a ray a wave sends down meets the water again and leaves upwards: no ground in the water
    if (wet) { r.z = abs(r.z); }
    // the sky the frame paints, else the viewport's bands
    var env = sky_dir(r);
    if (painted_sky()) { env = sky_env(i.world, r, false); }
    if (rough < 0.6 && ssr_on()) {
        // a glossy finish blurs its mirror image: each sample turns the ray a little
        var rr = glossy(r, n, rough, i.clip.xy);
        if (wet) { rr.z = abs(rr.z); }
        let hit = ssr(i.world, n, rr, i.clip.xy, false);
        env = mix(env_at(i.world, rr), hit.rgb, hit.w);
    }
    // a room's surfaces mirror the room, not the sky behind its walls
    env = env * mix(1.0, 0.3, u.room[0].w);
    let refl = env * spec_c;
    let f0 = mix(0.04, 0.6, metal);
    var mirror = (f0 + (1.0 - f0) * fres) * (1.0 - rough) * 0.6;
    // still water mirrors the sky by Fresnel alone: little face-on, nearly all at grazing angles
    if (wet) { mirror = 0.02 + 0.98 * fres; }
    c = mix(c, refl * ao, mirror);
    // a facade's bars thinner than a pixel melt into the sky their glass mirrors, not into grey
    if (LOOK_BARS && tag == 9u) {
        let px = max(length(dp_x), length(dp_y));
        c = mix(c, env * 0.5, 0.65 * smoothstep(0.02, 0.08, px));
    }
    // filmic curve keeps highlights from clipping, then distance haze; on the accumulation path
    // the curve comes after the samples are averaged and the bloom is added
    c = haze(select(tone_out(c * u.tone.x, i.clip.xy / u.view.xy), c * u.tone.x, hdr_out()), dist, i.world.z);
    return vec4<f32>(mark(c, n, to_eye, selected, hovered, i.elem), 1.0);
}

// Glass of the realistic style on the accumulation path, as glass looks: coated double glazing
// mirrors some 10% face-on and nearly all at grazing angles (Schlick), the mirror image is the
// sky and ground or, on later samples, the model itself (screen-space); a faint blue-green body
// and the rest of the light passes, so interiors show through. The sun's mirror image is a GGX
// lobe as wide as its disc, not capped, so it rises far above white and feeds the bloom.
// Premultiplied by the pane's coverage, then divided by it: blending scales it back.
@fragment
fn fs_glass_real(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    if ((i.tag & 0xE0000000u) == 0x60000000u) {
        // network shell (insulation): the shared pane
        return glass_pane(i, true);
    }
    if (clipped(i.world) || (u.style.x > 2.5 && u.style.x < 3.5)) { discard; }
    // glass in the ground is hidden by the painted meadow
    if (painted_sky() && !no_ground() && i.world.z < u.view.w && u.eye.z > u.view.w) { discard; }
    var n = normalize(i.nrm);
    // no pane hangs quite true: every one mirrors a slightly other part of the sky
    let cell = floor(surface_uv(i.world, n) / vec2<f32>(1.5, 1.8));
    let tilt = vec3<f32>(hash21(cell), hash21(cell.yx + vec2<f32>(7.0, 3.0)), hash21(cell + vec2<f32>(19.0, 31.0))) - vec3<f32>(0.5);
    let to_eye = u.eye.xyz - i.world;
    if (dot(n, to_eye) < 0.0) { n = -n; }
    let v = normalize(to_eye);
    let l = normalize(-u.light_dir.xyz);
    // coated panes mirror a fifth of the day face-on and nearly all of it at flat angles; from a
    // room they read as clear
    let face_on = mix(0.20, 0.06, u.room[0].w);
    let fres = face_on + (1.0 - face_on) * pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 4.0);
    // the sun's glint keeps the true normal, so it stays one round spot
    let r = reflect(-v, normalize(n + tilt * 0.035));
    var env = env_at(i.world, r);
    if (ssr_on()) {
        let hit = ssr(i.world, n, r, i.clip.xy, true);
        env = mix(env, hit.rgb, hit.w);
    }
    // a low sun sets a whole stretch of a facade aglow, not just its one mirror point
    if (LOOK_GLOW) { env = env + u.sun.xyz * 0.9 * low_sun() * pow(clamp(dot(r, l), 0.0, 1.0), 14.0) * smoothstep(0.0, 0.08, dot(n, l)); }
    // the coating mirrors a little cooler; the body is a faint blue-green tint lit by the sky
    env = env * vec3<f32>(0.94, 0.99, 1.04);
    let absorb = 0.06;
    let body = vec3<f32>(0.16, 0.30, 0.36) * sky_ambient(n) * 0.9;
    let h = normalize(l + v);
    let a = clamp(u.post.w * 4.0 + 0.004, 0.012, 0.35);
    let a2 = a * a;
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let f = 0.04 + 0.96 * pow(1.0 - clamp(dot(v, h), 0.0, 1.0), 5.0);
    // D F / (4 n.v): the n.l of the irradiance cancels the visibility's
    let spec = a2 / (3.14159265 * dd * dd) * f / (4.0 * max(dot(n, v), 0.05));
    let lit = sun_light(i.world, n) * smoothstep(0.0, 0.08, dot(n, l));
    let glint = u.sun.xyz * min(spec, 4000.0) * lit;
    let cover = clamp(fres + (1.0 - fres) * absorb, 0.0, 1.0);
    let alpha = cover * cat_cov(i.tag) * anim_alpha(i.elem);
    let prem = (fres * env + (1.0 - fres) * absorb * body) * u.tone.x;
    var c = prem / max(cover, 0.05) + glint * u.tone.x / max(alpha, 0.05);
    c = mark(c, n, to_eye, is_selected(i.elem), is_hovered(i.elem), i.elem);
    return vec4<f32>(c, alpha);
}
