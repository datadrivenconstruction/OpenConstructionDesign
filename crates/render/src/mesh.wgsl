// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Scene: sun shadows from the depth map, ambient-occlusion shading from the shading frame,
// outline from the depth jump, crease edges as lines, glass with ordered blending.

// GLSL loads texels only from a float texture: depth reads go through float bindings
@group(1) @binding(0) var depth_tex: texture_2d<f32>;
@group(1) @binding(1) var ao_tex: texture_2d<f32>;
@group(1) @binding(2) var lin_smp: sampler;
@group(1) @binding(3) var shadow_tex: texture_depth_2d;
@group(1) @binding(4) var shadow_smp: sampler_comparison;
@group(1) @binding(5) var shadow_raw: texture_2d<f32>;
// seen at every pixel of the pre-pass: x the element, yzw the plane of its face (`fs_seen`)
@group(1) @binding(7) var id_tex: texture_2d<u32>;
// how far back an edge can still show (line_gate.wgsl); one empty texel without that pass
@group(1) @binding(8) var gate_tex: texture_2d<f32>;
// leaf card pictures (`leaves.rs`): x coverage, y tone; broad-leaf layers 0..2, needles 3
@group(0) @binding(3) var leaf_tex: texture_2d_array<f32>;
@group(0) @binding(4) var leaf_smp: sampler;

// packed vertex: 16 bits per axis from the offset of its body and the number of its normal;
// element, tag, offset, high bits of wide bodies and normals are in the table of the run (`vpack.rs`), chunk origin and
// step in the placement row; the normal is an octahedron, for a triangle that of the provoking
// vertex (flat)
struct VIn {
    @builtin(vertex_index) vid: u32,
    @location(0) q: vec4<u32>,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) m2: vec4<f32>,
    @location(7) m3: vec4<f32>,
};
@group(3) @binding(0) var vtab: texture_2d<u32>;
// x: the first texel of this run's table in the page
@group(3) @binding(1) var<uniform> vtab_at: vec4<u32>;
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) nrm: vec3<f32>,
    @location(2) @interpolate(flat) elem: u32,
    @location(3) @interpolate(flat) tag: u32,
    // per-placement hash of the element and the placement origin: tone variation of foliage
    @location(4) @interpolate(flat) seed: u32,
    // interpolated vertex normal: smooth only where the vertices carry smooth normals (foliage)
    @location(5) snrm: vec3<f32>,
    // leaf card: the picture's coordinates (the corner bits of the vertex tag); -1 elsewhere
    @location(6) uv: vec2<f32>,
    // what the realistic style knows of the whole face (`vs_real`). Vertices are shared between
    // faces, so it must be flat: only the provoking vertex speaks for the triangle
    @location(7) @interpolate(flat) face: vec3<f32>,
    // the provoking vertex: a line's first end (a pixel centre past a short line's end gets
    // attributes extrapolated beyond the segment)
    @location(8) @interpolate(flat) start: vec3<f32>,
};

// 32-bit avalanche (xorshift-multiply, public-domain constants): integer maths, equal on every GPU
fn mix32(x: u32) -> u32 {
    var h = x ^ (x >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    return h ^ (h >> 16u);
}

fn vt(i: u32) -> vec4<u32> {
    let w = textureDimensions(vtab).x;
    let t = vtab_at.x + i;
    return textureLoad(vtab, vec2<i32>(i32(t % w), i32(t / w)), 0);
}

struct Vx { p: vec3<f32>, oct: vec2<f32>, elem: u32, tag: u32 };

// the record of a vertex: the block index gives the first candidate, then forward by first vertex
fn read_vertex(vid: u32, q: vec4<u32>) -> Vx {
    let head = vt(0u);
    let block = vid / 64u;
    var r = vt(1u + block / 4u)[block % 4u];
    loop {
        if (r + 1u >= head.z || vt(head.x + (r + 1u) * 2u).x > vid) { break; }
        r += 1u;
    }
    let rec = vt(head.x + r * 2u);
    let off = vt(head.x + r * 2u + 1u);
    let n = vt(head.y + q.w / 4u)[q.w % 4u];
    let s = vec2<i32>(i32(n << 16u) >> 16u, i32(n) >> 16u);
    var pos = off.xyz + q.xyz * rec.w;
    // a body too wide for 16 bits: the high bits per axis, packed one vertex after another (`vpack.rs`)
    if ((rec.w & 0x80000000u) != 0u) {
        let n = vec3<u32>(rec.w, rec.w >> 4u, rec.w >> 8u) & vec3<u32>(15u);
        let bit = off.w + vid * (n.x + n.y + n.z);
        let w = bit / 32u;
        let s = bit % 32u;
        let high = (vt(w / 4u)[w % 4u] >> s) | ((vt((w + 1u) / 4u)[(w + 1u) % 4u] << (31u - s)) << 1u);
        let h = vec3<u32>(high, high >> n.x, high >> (n.x + n.y)) & ((vec3<u32>(1u) << n) - 1u);
        pos = off.xyz + (q.xyz | (h << vec3<u32>(16u)));
    }
    let p = vec3<f32>(pos);
    return Vx(p, max(vec2<f32>(s) / 32767.0, vec2<f32>(-1.0)), rec.y, rec.z);
}

// octahedral normal decoding (published, Cigolle et al. 2014)
fn unoct(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return n;
}

// instance: in w of the first columns - element id (low 16 bits + 1, high bits)
fn xform(v: VIn) -> VOut {
    let m = mat4x4<f32>(vec4<f32>(v.m0.xyz, 0.0), vec4<f32>(v.m1.xyz, 0.0), vec4<f32>(v.m2.xyz, 0.0), v.m3);
    let x = read_vertex(v.vid, v.q);
    let lp = x.p;
    var w = m * vec4<f32>(lp, 1.0);
    var e = x.elem;
    if (v.m0.w > 0.5) {
        e = (u32(v.m0.w + 0.5) - 1u) | (u32(v.m1.w + 0.5) << 16u);
    }
    // show-as-built: the element's offset moves the vertex (shadows follow)
    w = vec4<f32>(w.xyz + anim_off(e), w.w);
    // wind: crowns sway about their base, more the higher the vertex, each tree in its own phase
    if (u.wind.x > 0.0 && (x.tag & 0xF0000000u) == 0x50000000u) {
        let at0 = bitcast<vec3<u32>>(v.m3.xyz);
        let ph = f32(mix32(at0.x ^ mix32(at0.y)) & 1023u) * 0.00614;
        let hh = clamp(lp.z * 0.1, 0.0, 2.0);
        let k = u.wind.x * hh * hh;
        w = vec4<f32>(w.x + k * sin(u.wind.y * 1.3 + ph), w.y + k * 0.6 * sin(u.wind.y * 1.7 + ph * 1.9), w.z, w.w);
    }
    var o: VOut;
    o.clip = u.view_proj * w;
    o.world = w.xyz;
    o.start = w.xyz;
    // normal via the inverse transpose (adjugate signed by the determinant):
    // correct under non-uniform scale and mirroring; the fragment normalises the length
    let a = v.m0.xyz;
    let b = v.m1.xyz;
    let c = v.m2.xyz;
    let det = dot(a, cross(b, c));
    let cof = mat3x3<f32>(cross(b, c), cross(c, a), cross(a, b));
    // the row carries the packing step (~1e-5): the adjugate is small, the length is restored here
    o.nrm = normalize(cof * unoct(x.oct)) * select(1.0, -1.0, det < 0.0);
    o.snrm = o.nrm;
    o.elem = e;
    o.tag = x.tag;
    o.uv = vec2<f32>(-1.0);
    o.face = vec3<f32>(0.0);
    if (is_card(x.tag)) { o.uv = vec2<f32>(f32((x.tag >> 1u) & 1u), f32((x.tag >> 2u) & 1u)); }
    let at = bitcast<vec3<u32>>(v.m3.xyz);
    o.seed = mix32(e * 0x9e3779b1u ^ mix32(at.x ^ mix32(at.y ^ mix32(at.z))));
    // hidden category: vertex outside the clip volume - the whole triangle is discarded
    if (vertex_hidden(x.tag)) { o.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0); }
    return o;
}

@vertex
fn vs(v: VIn) -> VOut { return xform(v); }

@vertex
fn vs_light(v: VIn) -> VOut {
    var o = xform(v);
    if (!vertex_hidden(o.tag)) { o.clip = u.light_vp * vec4<f32>(o.world, 1.0); }
    return o;
}

// depth without colour (shadow map and pre-pass): clip box only
// lattice noise in 0..1: the leaf clusters of a crown, in world space (a crown keeps its holes
// when the camera moves)
fn lat3(p: vec3<f32>) -> f32 {
    let c = vec3<i32>(floor(p));
    return f32(mix32(u32(c.x) * 0x9e3779b1u ^ u32(c.y) * 0x85ebca6bu ^ u32(c.z) * 0xc2b2ae35u)) / 4294967295.0;
}
fn vnoise(p: vec3<f32>) -> f32 {
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let b = vec3<f32>(floor(p));
    let x00 = mix(lat3(b), lat3(b + vec3<f32>(1.0, 0.0, 0.0)), s.x);
    let x10 = mix(lat3(b + vec3<f32>(0.0, 1.0, 0.0)), lat3(b + vec3<f32>(1.0, 1.0, 0.0)), s.x);
    let x01 = mix(lat3(b + vec3<f32>(0.0, 0.0, 1.0)), lat3(b + vec3<f32>(1.0, 0.0, 1.0)), s.x);
    let x11 = mix(lat3(b + vec3<f32>(0.0, 1.0, 1.0)), lat3(b + vec3<f32>(1.0, 1.0, 1.0)), s.x);
    return mix(mix(x00, x10, s.y), mix(x01, x11, s.y), s.z);
}

// Foliage cut-out: the smooth crown solid is eaten into leaf clusters, more where the surface
// turns from the eye (the edge of the crown), so the silhouette breaks up and the branches and
// sky show through. Fades out when a cluster is smaller than a few pixels.
fn leaf_cut(world: vec3<f32>, sn: vec3<f32>, px_m: f32) -> bool {
    let fade = 1.0 - smoothstep(0.06, 0.16, px_m);
    if (fade <= 0.0) { return false; }
    let e = normalize(u.eye.xyz - world);
    let edge = 1.0 - abs(dot(normalize(sn), e));
    let n = vnoise(world * 3.1 + vec3<f32>(7.3, 1.9, 4.1));
    let gaps = smoothstep(0.30, 0.0, vnoise(world * 1.3 + vec3<f32>(3.1, 8.7, 2.2)));
    let t = (0.30 + 0.80 * smoothstep(0.25, 0.95, edge) + 0.30 * gaps) * fade;
    return n < t;
}

fn is_leaf(tag: u32) -> bool { return (tag & 0xF0000000u) == 0x50000000u; }
fn is_card(tag: u32) -> bool { return is_leaf(tag) && (tag & 1u) != 0u; }

// The picture of a leaf card at `uv` (x coverage, y tone): a needle spray or one of the
// broad-leaf clusters by the card's jitter, mirrored on every other card.
fn card_texel(uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>, tag: u32) -> vec2<f32> {
    let j = (tag >> 8u) & 7u;
    var layer = i32(j % 3u);
    if ((tag & 0x10000u) != 0u) { layer = 3; }
    var q = uv;
    if ((j & 4u) != 0u) { q.x = 1.0 - q.x; }
    return textureSampleGrad(leaf_tex, leaf_smp, q, layer, gx, gy).xy;
}

// Brightness of a card's texel: the leaf's own tone, darker the deeper the card sits in the
// crown (depth tone in the tag), a little up or down per card.
fn card_tone(tag: u32, tone: f32) -> f32 {
    let depth = f32((tag >> 17u) & 3u) / 3.0;
    let jit = f32((tag >> 8u) & 7u) / 7.0;
    return (0.35 + 0.75 * tone) * (0.6 + 0.4 * depth) * (0.9 + 0.2 * jit);
}

fn cut_away(i: VOut, px: f32, gx: vec2<f32>, gy: vec2<f32>) {
    if (clipped(i.world) || face_dropped(i.tag, i.clip.xy, i.elem)) { discard; }
    if (is_card(i.tag)) {
        if (card_texel(i.uv, gx, gy, i.tag).x < 0.5) { discard; }
    } else if (is_leaf(i.tag) && leaf_cut(i.world, i.snrm, px)) { discard; }
}

@fragment
fn fs_clip(i: VOut) {
    whole_shadow = true;
    cut_away(i, length(dpdx(i.world)) + length(dpdy(i.world)), dpdx(i.uv), dpdy(i.uv));
}

// The pre-pass: depth, the element seen and the plane of its face. The derivatives of the world
// point are two vectors in the triangle's plane, so their cross product is its normal whatever the
// shading normals. The plane is unsigned: n.z >= 0, stored as octahedral x, y (full floats) and
// the offset n.p; x = 4 marks a pixel without a plane.
@fragment
fn fs_seen(i: VOut) -> @location(0) vec4<u32> {
    let gx = dpdx(i.world);
    let gy = dpdy(i.world);
    cut_away(i, length(gx) + length(gy), dpdx(i.uv), dpdy(i.uv));
    var n = cross(gx, gy);
    n = select(n, -n, n.z < 0.0);
    let l1 = abs(n.x) + abs(n.y) + abs(n.z);
    if (!(l1 > 1e-30)) { return vec4<u32>(i.elem, bitcast<u32>(4.0), 0u, 0u); }
    let o = n.xy / l1;
    let m = plane_normal(o);
    return vec4<u32>(i.elem, bitcast<u32>(o.x), bitcast<u32>(o.y), bitcast<u32>(dot(m, i.world)));
}

fn plane_normal(o: vec2<f32>) -> vec3<f32> {
    return normalize(vec3<f32>(o, max(1.0 - abs(o.x) - abs(o.y), 0.0)));
}

// `p` lies beyond the plane of the face seen at a pre-pass pixel, as seen from the eye. Planes, not
// depths: the depth seen at a neighbouring pixel of a slanted face can be farther than a point just
// under that face.
// A point in front of the plane by less than `slack` also counts: a line's attributes at a pixel
// centre run up to a pixel past its end, out of the body that covers it.
fn behind_plane(seen: vec4<u32>, p: vec3<f32>, tol: f32, slack: f32) -> bool {
    let o = bitcast<vec2<f32>>(seen.yz);
    if (!(abs(o.x) <= 1.0)) { return false; }
    let n = plane_normal(o);
    let w = bitcast<f32>(seen.w);
    let sp = dot(n, p) - w;
    let front = sign(dot(n, u.eye.xyz) - w) * sp;
    return abs(sp) > tol && front < slack;
}

const GROUND_ID: u32 = 0xFFFFFFFEu;

@fragment
fn fs_seen_ground() -> @location(0) vec4<u32> {
    return vec4<u32>(GROUND_ID, bitcast<u32>(4.0), 0u, 0u);
}

// Ground: a large quad that receives sun shadow; colour is a darkening over the background.
@vertex
fn vs_ground(@builtin(vertex_index) k: u32) -> VOut {
    var c = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
                                vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
    let r = max(u.eye.w * 6.0, 60.0);
    let w = vec3<f32>(orbit_eye().xy + c[k] * r, u.view.w);
    var o: VOut;
    o.clip = u.view_proj * vec4<f32>(w, 1.0);
    o.world = w;
    o.start = w;
    o.nrm = vec3<f32>(0.0, 0.0, 1.0);
    o.elem = GROUND_ID;
    o.tag = 0u;
    o.seed = 0u;
    o.snrm = o.nrm;
    o.uv = vec2<f32>(-1.0);
    o.face = vec3<f32>(0.0);
    return o;
}

// Soft shadow edge for the high levels: 8 bilinear comparison taps on a rotated disc. With the
// penumbra switch (`look.z`) the disc radius grows with the distance to the nearest blockers
// found by 4 depth reads (contact-hardening look); otherwise it is a fixed 1.5 texels.
fn sun_soft(uv: vec2<f32>, z: f32, g: vec2<f32>, tm: f32, zscale: f32) -> f32 {
    let dims = shadow_dims();
    let texel = 1.0 / dims;
    let ang = 6.2831853 * sample_turn(fract(52.9829189 * fract(dot(vec2<f32>(uv * dims), vec2<f32>(0.06711056, 0.00583715)))));
    let rot = vec2<f32>(cos(ang), sin(ang));
    var radius = 1.5;
    if (u.look.z > 0.5) {
        var gap = 0.0;
        var cnt = 0.0;
        for (var k = 0; k < 4; k = k + 1) {
            let a = f32(k) * 1.5707963 + 0.7;
            let d = vec2<f32>(cos(a), sin(a)) * 5.0;
            let q = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
            let px = vec2<i32>(clamp(uv * dims + q, vec2<f32>(0.0), dims - vec2<f32>(1.0)));
            let bz = textureLoad(shadow_raw, px + vec2<i32>(i32(csm_i * dims.x), 0), 0).x;
            let zq = z + dot(vec2<f32>(px) + vec2<f32>(0.5) - uv * dims, g);
            if (bz > zq) {
                gap = gap + (bz - zq);
                cnt = cnt + 1.0;
            }
        }
        if (cnt > 0.0) {
            // blocker distance in metres, widened to a soft sun
            radius = clamp((gap / cnt) / max(zscale, 1e-6) * 0.03 / max(tm, 1e-4), 1.5, 5.0);
        }
    }
    var s = 0.0;
    for (var j = 0; j < 8; j = j + 1) {
        let r = sqrt((f32(j) + 0.5) / 8.0) * radius;
        let a = f32(j) * 2.3999632;
        let d = vec2<f32>(cos(a), sin(a)) * r;
        let q = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        s = s + textureSampleCompareLevel(shadow_tex, shadow_smp, atlas_uv(uv + q * texel), z + dot(q, g));
    }
    return s * 0.125;
}

// The light camera being read and its place in the shadow atlas (cascades side by side, one
// square map each; a single map is the atlas of one). Set by `sun_light_at`.
var<private> lvp: mat4x4<f32>;
var<private> csm_i: f32 = 0.0;
var<private> csm_n: f32 = 1.0;

// Side of one cascade's map in texels, as a vector.
fn shadow_dims() -> vec2<f32> {
    return vec2<f32>(f32(textureDimensions(shadow_tex).y));
}

// Cascade-local uv to atlas uv; clamped half a texel inside, so taps never read a neighbour.
fn atlas_uv(uv: vec2<f32>) -> vec2<f32> {
    let h = 0.5 / shadow_dims().x;
    return vec2<f32>((csm_i + clamp(uv.x, h, 1.0 - h)) / csm_n, uv.y);
}

// One shadow-map texel in metres, from the width of the fitted light box.
fn shadow_texel_m() -> f32 {
    let row0 = vec3<f32>(lvp[0].x, lvp[1].x, lvp[2].x);
    return 2.0 / (max(length(row0), 1e-6) * shadow_dims().x);
}

// Plane of the face being lit, set by the entry points (derivatives need uniform control flow).
var<private> facet: vec3<f32>;

fn set_facet(i: VOut, gx: vec3<f32>, gy: vec3<f32>) {
    // the normal of a smooth body is not that of its facet
    let smooth_body = is_leaf(i.tag) || (i.tag & 0xF0008000u) == 0x8000u;
    facet = select(i.nrm, cross(gx, gy), smooth_body);
}

fn sun_light(p: vec3<f32>, n: vec3<f32>) -> f32 {
    return sun_light_at(p, n, 1.0);
}

// Width of the zone where a cascade fades into the next, as a share of its box side: the texel
// size jumps there, and with it the softness and the offset of a shadow edge.
const CSM_BLEND: f32 = 0.1;

// How deep the point lies inside the box of cascade `k`, as a share of the box side; <= 0 outside.
// A few texels at the sides are kept for the filter taps.
fn csm_inside(k: u32, p: vec3<f32>) -> f32 {
    let m = u.csm[k];
    let c = m * vec4<f32>(p, 1.0);
    if (c.z > 1.0) { return 0.0; }
    let q = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    let side = min(min(q.x, 1.0 - q.x), min(q.y, 1.0 - q.y)) - 6.0 / shadow_dims().x;
    let row0 = vec3<f32>(m[0].x, m[1].x, m[2].x);
    let row2 = vec3<f32>(m[0].z, m[1].z, m[2].z);
    return min(side, c.z * 0.5 * length(row0) / max(length(row2), 1e-12));
}

// `own`: 1 for a surface that is in the shadow map itself, 0 for the ground.
fn sun_light_at(p: vec3<f32>, n: vec3<f32>, own: f32) -> f32 {
    // the sun is below the horizon (`with_sun`): sky light only
    if (u.tone.y > 0.5) { return 0.0; }
    if (SUN_MAPS == 0u || u.params.w < 0.5) { return 1.0; }
    let count = u32(clamp(u.csm_far.w, 1.0, 3.0));
    if (SUN_MAPS < 2u || count < 2u) {
        lvp = u.light_vp;
        csm_i = 0.0;
        csm_n = 1.0;
        return sun_map(p, n, own);
    }
    // the finest cascade that holds the point; near the border of its box it fades into the next,
    // the last one covers everything visible
    csm_n = f32(count);
    var s = 0.0;
    var left = 1.0;
    for (var k = 0u; k < count; k = k + 1u) {
        var w = 1.0;
        if (k + 1u < count) { w = smoothstep(0.0, CSM_BLEND, csm_inside(k, p)); }
        if (w <= 0.0) { continue; }
        csm_i = f32(k);
        lvp = u.csm[k];
        s = s + left * w * sun_map(p, n, own);
        left = left * (1.0 - w);
        if (left <= 0.0) { break; }
    }
    return s;
}

// The sun through the map of the light camera `lvp` (`csm_i` of `csm_n` in the atlas).
fn sun_map(p: vec3<f32>, n: vec3<f32>, own: f32) -> f32 {
    let tm = shadow_texel_m();
    let c = lvp * vec4<f32>(p + n * (tm * 0.7), 1.0);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    // reverse depth: beyond the far plane z < 0, towards the light - larger
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z < 0.0) { return 1.0; }
    let texel = 1.0 / shadow_dims();
    let row2 = vec3<f32>(lvp[0].z, lvp[1].z, lvp[2].z);
    // The map holds true depths: whatever lies inside a solid lies behind its surface there, so a
    // covered bar cannot shade the face above it. Every tap compares with the receiver's own plane
    // at the tap; the bias covers the one texel a tap reads around itself.
    let row0 = vec3<f32>(lvp[0].x, lvp[1].x, lvp[2].x);
    let row1 = vec3<f32>(lvp[0].y, lvp[1].y, lvp[2].y);
    let f = facet / max(length(facet), 1e-20);
    let fl = dot(f, normalize(-u.light_dir.xyz));
    let nl = select(min(fl, -0.08), max(fl, 0.08), fl >= 0.0);
    let zs = length(row2);
    let g = vec2<f32>(-dot(f, row0) / dot(row0, row0), dot(f, row1) / dot(row1, row1)) * texel * (2.0 * zs / nl);
    let z = c.z + 0.5 * tm * zs + own * (abs(g.x) + abs(g.y));
    if (u.params.z > 1.5) { return sun_soft(uv, z, g, tm, zs); }
    // comparison taps with bilinear filtering: 4 at a 0.9 texel step; accumulated samples shift
    // them within a disc (golden angle), so the mean has a soft edge from one map
    let o = texel * 0.9;
    var uj = uv;
    var zj = z;
    if (u.post.z > 0.5) {
        let ang = u.post.z * 2.3999632;
        let q = vec2<f32>(cos(ang), sin(ang)) * 1.5 * sqrt(fract(u.post.z * 0.618034));
        uj = uv + q * texel;
        zj = z + dot(q, g);
    }
    let e = g * 0.9;
    var s = textureSampleCompareLevel(shadow_tex, shadow_smp, atlas_uv(uj + vec2<f32>(-o.x, -o.y)), zj - e.x - e.y)
          + textureSampleCompareLevel(shadow_tex, shadow_smp, atlas_uv(uj + vec2<f32>(o.x, -o.y)), zj + e.x - e.y)
          + textureSampleCompareLevel(shadow_tex, shadow_smp, atlas_uv(uj + vec2<f32>(-o.x, o.y)), zj - e.x + e.y)
          + textureSampleCompareLevel(shadow_tex, shadow_smp, atlas_uv(uj + vec2<f32>(o.x, o.y)), zj + e.x + e.y);
    return s * 0.25;
}

fn ambient_occ(px: vec2<f32>) -> f32 {
    if (u.params.z < 0.5) { return 1.0; }
    let t = 1.0 / vec2<f32>(textureDimensions(ao_tex));
    let uv = px / u.view.xy;
    let a = textureSampleLevel(ao_tex, lin_smp, uv + vec2<f32>(-t.x, -t.y), 0.0).r
          + textureSampleLevel(ao_tex, lin_smp, uv + vec2<f32>(t.x, -t.y), 0.0).r
          + textureSampleLevel(ao_tex, lin_smp, uv + vec2<f32>(-t.x, t.y), 0.0).r
          + textureSampleLevel(ao_tex, lin_smp, uv + vec2<f32>(t.x, t.y), 0.0).r;
    return a * 0.25;
}

// Occlusion at a fragment, smoothed over the half-resolution texels with weights by the depth
// difference: occlusion of a far surface does not bleed over a silhouette (no halos). The
// cheap level keeps the plain bilinear taps.
fn ambient_occ_at(px: vec2<f32>, world: vec3<f32>) -> f32 {
    if (u.params.z < 1.5) { return ambient_occ(px); }
    let div = u.view.z;
    let dims = vec2<i32>(textureDimensions(ao_tex));
    let dsz = vec2<i32>(textureDimensions(depth_tex)) - vec2<i32>(1);
    let f = px / div - vec2<f32>(0.5);
    let b = vec2<i32>(floor(f));
    let t = fract(f);
    let dc = eye_len(world);
    let sigma = 0.03 * dc + 0.05;
    var sum = 0.0;
    var wsum = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let o = vec2<i32>(k & 1, k >> 1);
        let tp = clamp(b + o, vec2<i32>(0), dims - vec2<i32>(1));
        let wb = select(1.0 - t.x, t.x, o.x == 1) * select(1.0 - t.y, t.y, o.y == 1);
        let sp = clamp(vec2<i32>((vec2<f32>(tp) + 0.5) * div), vec2<i32>(0), dsz);
        let sd = textureLoad(depth_tex, sp, 0).x;
        var wd = 0.0;
        if (sd > 0.0) {
            wd = exp(-abs(eye_len(world_at(vec2<f32>(sp) + 0.5, sd)) - dc) / sigma);
        }
        let w = wb * wd + 1e-4 * wb;
        sum = sum + textureLoad(ao_tex, tp, 0).r * w;
        wsum = wsum + w;
    }
    return sum / wsum;
}

// Multi-bounce occlusion (published fit): light bounced between nearby surfaces lifts the
// occlusion of bright materials, so corners of light walls do not go dirty grey.
fn ao_bounce(ao: f32, albedo: vec3<f32>) -> vec3<f32> {
    let a = 2.0404 * albedo - vec3<f32>(0.3324);
    let b = -4.7951 * albedo + vec3<f32>(0.6417);
    let c = 2.7552 * albedo + vec3<f32>(0.6903);
    return max(vec3<f32>(ao), ((vec3<f32>(ao) * a + b) * ao + c) * ao);
}

@fragment
fn fs_ground(i: VOut) -> @location(0) vec4<f32> {
    facet = vec3<f32>(0.0, 0.0, 1.0);
    let s = sun_light_at(i.world, facet, 0.0);
    let ao = ambient_occ_at(i.clip.xy, i.world);
    let fade = 1.0 - smoothstep(u.eye.w * 1.2, u.eye.w * 3.0, distance(i.world.xy, orbit_eye().xy));
    if (painted_sky()) {
        // the painted meadow itself, opaque: it hides what lies in the ground, loses the sun in
        // shadow and the sky where it is occluded
        if (u.eye.z < u.view.w) { discard; }
        let t = eye_len(i.world);
        // the same air as on the walls, or the meadow by the model is a clear disc in the mist
        return vec4<f32>(haze_air(ground_at(i.world.xy, t, s, ao, true) * u.tone.x, t, i.world.z), fade);
    }
    let k = clamp((1.0 - s) * mix(0.22, 0.38, u.params.x) + (1.0 - ao) * 0.45, 0.0, 0.6);
    // shadow over a light shading of the ground: "over" of two layers in one output
    let tint = mix(vec3<f32>(0.60, 0.60, 0.58), vec3<f32>(0.20, 0.22, 0.25), u.params.x);
    let g = 0.10;
    let a = 1.0 - (1.0 - k) * (1.0 - g);
    return vec4<f32>(tint * g * (1.0 - k) / a, a * fade);
}

// face tag without the category bits and, for plain tags, without the texture layer (bits 16-23)
fn base_tag(t: u32) -> u32 {
    if ((t & 0xF0000000u) == 0u) { return t & 0xF0007FFFu; }
    // a leaf card keeps its data in the low colour bits: the colour is their middle
    if (is_card(t)) { return (t & 0xF0F8F8F8u) | 0x040404u; }
    return t & 0xF0FFFFFFu;
}

// texture layer + 1 of a plain face tag, 0 when none (flag tags carry colour in those bits)
fn tex_layer(t: u32) -> u32 {
    if ((t & 0xF0000000u) != 0u) { return 0u; }
    return (t >> 16u) & 255u;
}

fn palette(t: u32) -> vec3<f32> {
    // colour in the tag (sRGB 0xRRGGBB) - network systems
    if ((t & 0xC0000000u) == 0x40000000u) {
        let c = vec3<f32>(f32((t >> 16u) & 255u), f32((t >> 8u) & 255u), f32(t & 255u)) / 255.0;
        return srgb_to_linear(c);
    }
    switch (t) {
        case 5u: { return vec3<f32>(0.55, 0.40, 0.27); }   // door
        case 6u: { return vec3<f32>(0.90, 0.91, 0.93); }   // window
        case 8u: { return vec3<f32>(0.30, 0.52, 0.62); }   // glass
        case 9u: { return vec3<f32>(0.30, 0.33, 0.37); }   // mullion
        case 10u: { return vec3<f32>(0.66, 0.68, 0.71); }  // blind panel
        case 11u: { return vec3<f32>(0.74, 0.73, 0.70); }  // floor slab
        case 20u: { return vec3<f32>(0.62, 0.52, 0.40); }  // terrain soil
        case 21u: { return vec3<f32>(0.45, 0.62, 0.36); }  // lawn
        case 22u: { return vec3<f32>(0.36, 0.37, 0.39); }  // asphalt
        case 23u: { return vec3<f32>(0.68, 0.65, 0.58); }  // gravel
        case 24u: { return vec3<f32>(0.74, 0.66, 0.58); }  // paving
        case 25u: { return vec3<f32>(0.38, 0.58, 0.76); }  // water
        case 26u: { return vec3<f32>(0.042, 0.198, 0.665); } // building axis
        case 27u: { return vec3<f32>(0.254, 0.274, 0.301); } // reference plane
        default: {}
    }
    switch (t % 4u) {
        case 0u: { return vec3<f32>(0.86, 0.85, 0.82); }
        case 1u: { return vec3<f32>(0.70, 0.66, 0.60); }
        case 2u: { return vec3<f32>(0.80, 0.82, 0.86); }
        default: { return vec3<f32>(0.58, 0.62, 0.68); }
    }
}

// a face of a painted material wears its colour in the flat styles, whatever its class
fn flat_colour(t: u32) -> vec3<f32> {
    let l = tex_layer(t);
    if (l > 0u && l <= 64u) {
        let p = u.paint[(l - 1u) / 4u][(l - 1u) % 4u];
        if (p > 0u) { return palette(0x40000000u | (p - 1u)); }
    }
    return palette(base_tag(t));
}

fn mark(c0: vec3<f32>, n: vec3<f32>, to_eye: vec3<f32>, selected: bool, hovered: bool, e: u32) -> vec3<f32> {
    // show-as-built recolour: fades from the track colour to the element's own
    let tn = anim_tint(e);
    let c = mix(c0, tn.xyz, tn.w);
    if (selected) {
        // selection: accent fill and silhouette halo (stronger at grazing angles)
        let rim = pow(1.0 - abs(dot(n, normalize(to_eye))), 2.0);
        return mix(c, u.accent.xyz, 0.45) + u.accent.xyz * rim * 0.55;
    }
    if (hovered) {
        // hover: own colour and a light silhouette outline, no selection fill
        let rim = pow(1.0 - abs(dot(n, normalize(to_eye))), 2.0);
        return mix(c, u.hover.xyz, 0.3) + u.hover.xyz * rim * 0.35;
    }
    return c;
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    return shade(i);
}

struct LineOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Depth of an edge fragment, 0 (the far end) for a hidden one. Faces keep their true depth, so an
// edge and its own faces differ by up to a pixel of slope: the pre-pass tells where the element
// of the edge is seen, and there the edge comes before its faces. Where another element is seen,
// the edge is hidden as soon as it lies behind it, whatever the slope and the distance.
fn line_depth(i: VOut, px: f32) -> f32 {
    let z = i.clip.z;
    let ip = vec2<i32>(i.clip.xy);
    let last = vec2<i32>(textureDimensions(depth_tex)) - vec2<i32>(1);
    let tol = 1e-4 + 1e-6 * max(max(abs(i.world.x), abs(i.world.y)), abs(i.world.z));
    // the pixel itself first: most hidden lines lie under the face seen there, and then no
    // neighbour has to be asked for its plane
    let at = clamp(ip, vec2<i32>(0), last);
    let seen = textureLoad(id_tex, at, 0);
    let d = textureLoad(depth_tex, at, 0).x;
    let id = seen.x;
    // An edge in the plane of the face seen here lies on that face: it shows, whosever the face
    // is (two bodies flush with each other share the plane of their joint). The test is in world
    // space, not depth: both sides are f32 world points and a plane from the same pixel, so the
    // error is a few ulp of the coordinates (1 mm at 1 km), whatever the distance, slope or depth
    // format. Anything under a face (a covered bar) is off its plane by its full cover.
    let o = bitcast<vec2<f32>>(seen.yz);
    let m = plane_normal(o);
    let w = bitcast<f32>(seen.w);
    let on_face = d > z && id != GROUND_ID && abs(o.x) <= 1.0 && abs(dot(m, i.world) - w) <= tol;
    if (on_face) {
        // the whole edge lies in the face, not just the point: an end of a short edge buried under
        // a face is extrapolated onto it by up to a pixel, while its first end stays under the cover
        let tol0 = 1e-4 + 1e-6 * max(max(abs(i.start.x), abs(i.start.y)), abs(i.start.z));
        if (abs(dot(m, i.start) - w) <= tol0) { return min(d * 1.00001, 1.0); }
    }
    // An edge of the body seen here, more than a pixel under the face seen, is on its hidden side.
    // Depths cannot tell: on a slanted face two pixels span more than a thin body is thick.
    if (id == i.elem && abs(o.x) <= 1.0) {
        // `px` runs along the line: a line pointing away from the eye has a longer one
        let along = i.world - i.start;
        let away = u.eye.xyz - i.world;
        let across = length(cross(along, away)) / max(length(along) * length(away), 1e-20);
        let side = sign(dot(m, u.eye.xyz) - w);
        if (length(along) > 0.0 && side * (dot(m, i.world) - w) < -(tol + px * across)) { return min(z, d * 0.9999); }
    }
    var lo = 2.0;
    var hi = 0.0;
    var under = false;
    if (id == i.elem) {
        lo = min(lo, d);
        hi = max(hi, d);
    } else if (id != GROUND_ID) {
        under = behind_plane(seen, i.world, tol, px);
    }
    for (var k = 0; k < 9; k = k + 1) {
        if (k == 4) { continue; }
        let q = clamp(ip + vec2<i32>(k % 3 - 1, k / 3 - 1), vec2<i32>(0), last);
        let e = textureLoad(id_tex, q, 0).x;
        if (e == i.elem) {
            let dq = textureLoad(depth_tex, q, 0).x;
            lo = min(lo, dq);
            hi = max(hi, dq);
        } else if (!under && e != GROUND_ID) {
            under = behind_plane(textureLoad(id_tex, q, 0), i.world, tol, px);
        }
    }
    if (hi > 0.0) {
        if (z >= d || z >= (2.0 * lo - hi) * 0.9999) { return min(max(z, hi) * 1.00001, 1.0); }
        // an edge on the far side of its own body: its faces hide it
        if (id == i.elem) { return z; }
    }
    // the point is on the face but the edge is not: an end extrapolated onto it from under the
    // cover. Its depth equals the face's, so the plain depth return below would pass it
    if (on_face && hi <= 0.0) { return 0.0; }
    // the line is a pixel wide: one that ends under the outline of another element stays under it
    if (under && (hi <= 0.0 || id != GROUND_ID)) { return 0.0; }
    return min(z * 1.00001, 1.0);
}

@fragment
fn fs_line(i: VOut) -> LineOut {
    var o: LineOut;
    // the world size of a pixel along the line, before any branch
    let px = max(length(dpdx(i.world)), length(dpdy(i.world)));
    let px_m = length(dpdx(i.world)) + length(dpdy(i.world));
    // far behind what is seen here: out after one read, before the dear part below
    let gate = textureLoad(gate_tex, min(vec2<i32>(i.clip.xy), vec2<i32>(textureDimensions(gate_tex)) - vec2<i32>(1)), 0).x;
    if (i.clip.z >= gate) { o.depth = line_depth(i, px); }
    // the far end is also the cleared depth: a hidden line must not pass where nothing is drawn
    if (o.depth <= 0.0) { discard; } else { o.color = line_ink_at(i, px_m); }
    return o;
}

// Ghost pass: only the faces of ghost categories, before everything else and without depth, so
// the solid categories are drawn over them untouched. Panes are ghosts like walls; edges, fills
// and drawing aids stay out.
@vertex
fn vs_ghost(v: VIn) -> VOut {
    var o = xform(v);
    let t = o.tag & 0xF0007FFFu;
    let face = o.tag < 0x80000000u && (o.tag & 0xF0000000u) != 0x10000000u && t != 26u && t != 27u;
    if (face && cat_cov(o.tag) < 0.0) {
        o.clip = u.view_proj * vec4<f32>(o.world, 1.0);
    } else {
        o.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    }
    return o;
}

// Selected and hovered, for the panes that are not opaque faces.
fn picked(i: VOut) -> vec2<bool> {
    return vec2<bool>(is_selected(i.elem), is_hovered(i.elem));
}

// A pale face, a little denser where it turns from the eye: many layers settle at the pale
// colour instead of going dark.
@fragment
fn fs_ghost(i: VOut) -> @location(0) vec4<f32> {
    if (clipped(i.world)) { discard; }
    let ea = anim_alpha(i.elem);
    if (ea < 1.0 && bayer4(i.clip.xy) > ea) { discard; }
    let n = normalize(i.nrm);
    let to_eye = u.eye.xyz - i.world;
    let turn = 1.0 - abs(dot(n, normalize(to_eye)));
    let up = 0.92 + 0.08 * abs(n.z);
    let pale = mix(vec3<f32>(0.62, 0.66, 0.72), vec3<f32>(0.20, 0.23, 0.28), u.params.x) * up;
    let p = picked(i);
    let selected = p.x;
    let hovered = p.y;
    if (selected || hovered) {
        return vec4<f32>(mark(pale, n, to_eye, selected, hovered, i.elem), select(0.35, 0.6, selected));
    }
    let a = -cat_cov(i.tag) * (1.0 + 1.5 * turn * turn);
    return vec4<f32>(pale, a);
}

// X-ray: every face at the style's coverage, blended (no depth write), so the frame stays even.
@fragment
fn fs_xray(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    let c = shade(i);
    return vec4<f32>(c.rgb, c.a * u.style.y);
}

// Where the view ray through pixel `px` meets the horizontal plane at height `z`.
fn ray_on_plane(px: vec2<f32>, z: f32) -> vec3<f32> {
    let a = world_at(px, 1.0);
    let d = world_at(px, 0.5) - a;
    if (abs(d.z) < 1e-9) { return a + d * 1e9; }
    let t = (z - a.z) / d.z;
    if (t < 0.0) { return a + d * 1e9; }
    return a + d * t;
}

// Metres of a horizontal plane at height `z` that one pixel at `px` covers (the larger of its
// two sides): grows with distance and towards grazing views, in perspective and in ortho alike.
fn ground_px_m(px: vec2<f32>, z: f32) -> f32 {
    let p = ray_on_plane(px, z);
    let dx = distance(ray_on_plane(px + vec2<f32>(1.0, 0.0), z), p);
    let dy = distance(ray_on_plane(px + vec2<f32>(0.0, 1.0), z), p);
    return max(dx, dy);
}

// Edges and the ground grid, apart from `shade`: a software adapter runs every branch of the
// function a fragment is in, so a line must not pay for the materials of a face.
fn line_ink(i: VOut) -> vec4<f32> {
    return line_ink_at(i, length(dpdx(i.world)) + length(dpdy(i.world)));
}

fn line_ink_at(i: VOut, px_m: f32) -> vec4<f32> {
    let p = picked(i);
    let selected = p.x;
    let hovered = p.y;
    let dark = u.params.x;
    if ((i.tag & 0xF0FFFFFFu) == 0x80000000u) {
        if (clipped(i.world)) { discard; }
        let ea = anim_alpha(i.elem);
        if (ea < 1.0 && bayer4(i.clip.xy) > ea) { discard; }
        if (u.fx.x < 0.5 && !selected && !hovered) { discard; }
        // crease edges: selected one in accent, others thin, lighter in the dark theme
        if (selected) { return vec4<f32>(u.accent.xyz, 1.0); }
        if (hovered) { return vec4<f32>(u.hover.xyz, 1.0); }
        var c = mix(vec3<f32>(0.10, 0.11, 0.13), vec3<f32>(0.04, 0.045, 0.055), dark);
        // wireframe and x-ray in the dark theme: light edges over a dark background
        if (dark > 0.5 && u.style.x > 2.5) { c = vec3<f32>(0.78, 0.81, 0.86); }
        // a pixel wider than a few centimetres sees many members: thinner ink, no grey haze
        return vec4<f32>(c, mix(0.55, 0.7, dark) * mix(1.0, 0.45, smoothstep(0.03, 0.25, px_m)));
    }
    // ground grid: thin, fades with distance from the look-at point (relative to camera distance)
    // and where its lines come closer than a few pixels apart, which would beat into moire
    let d = distance(i.world.xy, orbit_eye().xy);
    let m = ground_px_m(i.clip.xy, i.world.z);
    var fade = 1.0 - smoothstep(u.eye.w * 0.35, u.eye.w * 1.35, d);
    if (i.tag == 0x80000001u) { fade = fade * (1.0 - smoothstep(0.12, 0.25, m)); }
    if (i.tag == 0x80000002u) { fade = fade * (1.0 - smoothstep(0.6, 1.25, m)); }
    switch (i.tag) {
        case 0x80000001u: {
            let c = mix(vec3<f32>(0.42, 0.45, 0.50), vec3<f32>(0.55, 0.60, 0.68), dark);
            return vec4<f32>(c, mix(0.14, 0.07, dark) * fade);
        }
        case 0x80000002u: {
            let c = mix(vec3<f32>(0.38, 0.41, 0.46), vec3<f32>(0.60, 0.65, 0.74), dark);
            return vec4<f32>(c, mix(0.28, 0.15, dark) * fade);
        }
        case 0x80000003u: { return vec4<f32>(0.78, 0.28, 0.25, mix(0.75, 0.55, dark) * fade); }
        default: { return vec4<f32>(0.28, 0.62, 0.32, mix(0.75, 0.55, dark) * fade); }
    }
}

// Faces, edges and grid of the main pass.
fn shade(i: VOut) -> vec4<f32> {
    let gx = dpdx(i.uv);
    let gy = dpdy(i.uv);
    let wx = dpdx(i.world);
    let wy = dpdy(i.world);
    let selected = is_selected(i.elem);
    let hovered = is_hovered(i.elem);
    let dark = u.params.x;
    if (i.tag >= 0x80000000u) { return line_ink(i); }
    if (clipped(i.world) || face_dropped(i.tag, i.clip.xy, i.elem)) { discard; }
    var tone = 1.0;
    if (is_card(i.tag)) {
        let tx = card_texel(i.uv, gx, gy, i.tag);
        if (tx.x < 0.5) { discard; }
        tone = card_tone(i.tag, tx.y);
    }
    var n = normalize(i.nrm);
    if (is_card(i.tag) || ((i.tag & 0xF0008000u) == 0x8000u)) { n = normalize(i.snrm); }
    let to_eye = u.eye.xyz - i.world;
    if (!is_card(i.tag)) { n = eye_side(n, wx, wy, to_eye); }
    let l = normalize(-u.light_dir.xyz);
    if ((i.tag & 0xF0000000u) == 0x10000000u) {
        // section fill (poche): material colour from the tag, unlit
        let pc = vec3<f32>(f32((i.tag >> 16u) & 255u), f32((i.tag >> 8u) & 255u), f32(i.tag & 255u)) / 255.0;
        return vec4<f32>(mark(srgb_to_linear(pc), n, to_eye, selected, hovered, i.elem), 1.0);
    }
    if (u.style.x > 1.5 && u.style.x < 2.5) {
        // hidden lines: paper-coloured faces cover invisible edges
        return vec4<f32>(mark(vec3<f32>(0.96, 0.96, 0.95), n, to_eye, selected, hovered, i.elem), 1.0);
    }
    if (u.style.x > 0.5 && u.style.x < 1.5) {
        // consistent colours: category colour, slight per-face tint by slope, no shadows
        let k = 0.8 + 0.2 * abs(dot(n, normalize(vec3<f32>(0.35, 0.55, 0.76))));
        return vec4<f32>(mark(flat_colour(i.tag) * k, n, to_eye, selected, hovered, i.elem), 1.0);
    }

    // hemisphere (sky/ground) + sun with soft transition and shadow + counter fill light
    let hemi = sky_ambient(n);
    let wrap = clamp((dot(n, l) + 0.2) / 1.2, 0.0, 1.0);
    let sun = wrap * sun_light(i.world, n);
    let fill = max(dot(n, normalize(vec3<f32>(0.6, 0.8, 0.3))), 0.0) * 0.10;
    let amb = u.light_dir.w;
    var base = flat_colour(i.tag) * tone;
    // an imported service body has no system and so no colour: it still reads apart from a ghost
    if ((i.tag & 0xFF000000u) == 0x08000000u && ghosts_on()) { base = vec3<f32>(0.10, 0.36, 0.42); }
    var ao = ambient_occ_at(i.clip.xy, i.world);
    if (u.params.z < 0.5) {
        // no effects: ground-contact shading approximation
        ao = mix(0.8, 1.0, smoothstep(0.0, 0.9, i.world.z - u.view.w));
    }
    let aoc = ao_bounce(ao, clamp(base, vec3<f32>(0.0), vec3<f32>(1.0)));
    var c = base * ((hemi * amb + fill) * aoc + vec3<f32>(1.0, 0.97, 0.92) * (1.0 - amb) * sun * mix(0.85, 1.0, ao));
    c = haze(tone_neutral(c), eye_len(i.world), i.world.z);
    return vec4<f32>(mark(c, n, to_eye, selected, hovered, i.elem), 1.0);
}

// Glass: tinted, Fresnel sky reflection and sun glint; order - far to near.
@fragment
fn fs_glass(i: VOut) -> @location(0) vec4<f32> {
    set_facet(i, dpdx(i.world), dpdy(i.world));
    return glass_pane(i, false);
}

// The pane; `hdr`: linear light for the accumulation buffer, the tone curve comes later.
fn glass_pane(i: VOut, hdr: bool) -> vec4<f32> {
    if (clipped(i.world) || (u.style.x > 2.5 && u.style.x < 3.5)) { discard; }
    let p = picked(i);
    let selected = p.x;
    let hovered = p.y;
    var n = normalize(i.nrm);
    let to_eye = u.eye.xyz - i.world;
    if (dot(n, to_eye) < 0.0) { n = -n; }
    let v = normalize(to_eye);
    // Schlick reflectance of glass (F0 0.04): clear face-on, mirror-like at grazing angles
    let fres = 0.04 + 0.96 * pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 5.0);
    let l = normalize(-u.light_dir.xyz);
    let h = normalize(l + v);
    let spec = pow(max(dot(n, h), 0.0), 90.0) * sun_light(i.world, n);
    let r = reflect(-v, n);
    let skyc = sky_dir(r);
    // network shell (insulation): system colour, weaker reflection
    let shell = (i.tag & 0xE0000000u) == 0x60000000u;
    var tint = palette(8u) * (0.55 + 0.45 * max(dot(n, l), 0.0));
    if (shell) { tint = palette(i.tag & 0x5FFFFFFFu) * (0.7 + 0.3 * max(dot(n, l), 0.0)); }
    var c = mix(tint, skyc, select(0.25 + fres * 0.6, 0.1 + fres * 0.3, shell)) + vec3<f32>(spec * 0.9);
    if (!hdr) { c = tone_neutral(c); }
    c = mark(c, n, to_eye, selected, hovered, i.elem);
    // the pane darkens what is behind it a little, more where it reflects
    var a = clamp(0.30 + fres * 0.6 + spec, 0.0, 0.9);
    if (shell) { a = clamp(0.22 + fres * 0.35, 0.0, 0.7); }
    // a material's own transparency (`tag_see`): 0.10 .. 0.94 face-on
    if ((i.tag & 0xF0000000u) == 0x70000000u) {
        let s = ((i.tag >> 14u) & 4u) | ((i.tag >> 7u) & 2u) | (i.tag & 1u);
        let a0 = 0.1 + 0.12 * f32(s);
        a = clamp(a0 + fres * (1.0 - a0) * 0.35 + spec * 0.3, 0.0, 0.97);
    }
    return vec4<f32>(c, a * cat_cov(i.tag) * anim_alpha(i.elem));
}
