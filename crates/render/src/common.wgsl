// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
struct U {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    light_vp: mat4x4<f32>,
    light_dir: vec4<f32>,   // xyz: light direction, w: ambient fraction
    eye: vec4<f32>,         // xyz: eye, w: camera distance
    sel: vec4<u32>,         // [x, y): selected elements, [z, w): under the cursor
    accent: vec4<f32>,      // selection colour (linear)
    hover: vec4<f32>,       // hover colour (linear)
    params: vec4<f32>,      // x: dark theme, y: effects, z: shading quality 0/1/2, w: shadows
    clip_min: vec4<f32>,    // w > 0.5: clip box enabled
    clip_max: vec4<f32>,
    view: vec4<f32>,        // xy: frame size in pixels, z: shading-frame divisor, w: ground level
    style: vec4<f32>,       // x: style 0 shaded/1 colours/2 hidden lines/3 wireframe/4 x-ray, y: x-ray coverage, z: no fills, w: ortho eye offset
    cats: array<vec4<f32>, 4>, // coverage of categories 0..15 (tag bits 24-27); below 0: a ghost of that opacity
    room: array<vec4<f32>, 13>, // indoors: x panes, y bounced share, z exposure, w share (0 outdoors); per pane (centre, area), (normal, 0)
    paint: array<vec4<u32>, 16>, // flat-style colour + 1 of each texture layer, four a row
    sun: vec4<f32>,         // xyz: sunlight of the realistic style (linear), w: exposure factor (CPU side)
    post: vec4<f32>,        // x: flags 1 HDR faces, 2 painted sky, 4 reflections, 8 reflections read the frame before; y: bloom share, z: accumulation sample, w: sun radius
    csm: array<mat4x4<f32>, 3>, // sun cascades near to far (`cascades.rs`)
    csm_far: vec4<f32>,     // xyz: far eye distance per cascade, w: count (<= 1: the single light_vp)
    prev_vp: mat4x4<f32>,   // view-projection of the frame before (reflections of a moving frame)
    live: vec4<f32>,        // x: noise seed of a moving frame's reflections, w: size of the model, m
    fx: vec4<f32>,          // x: edges of unselected chunks, y: silhouette, w: surface detail
    sel_n: vec4<u32>,       // x: ranges in sel_tex (0: sel.xy alone), y: texels per row, z: generation
    wind: vec4<f32>,        // x: foliage sway, m at 10 m (0: still), y: time, s, z: 1 no image relief (lite level)
    sky: array<vec4<f32>, 3>, // linear colours: zenith, horizon (w: haze density), ground
    look: vec4<f32>,        // x: edge width in pixels, y: normal-edge weight, z: penumbra, w: edge smoothing on
    tone: vec4<f32>,        // x: exposure before the tone curve (realistic), y: sun below the horizon, z: 1 / bloom levels, w: realistic style
    grade: array<vec4<f32>, 5>, // picture settings (`grade.rs`): white balance gains, curve; contrast, saturation, vignette, on; exposure and lens (CPU side); occlusion reach and strength (0: 1)
    cut_plane: vec4<f32>,   // xyz: normal towards the cut side (zero: none), w: distance
    cut_turn: vec4<f32>,    // turn of the box about Z: cos, sin, centre xy
};
@group(0) @binding(0) var<uniform> u: U;

// Left out of the programs of a view that has no use for it (`Feat`): a software rasteriser pays for
// code a uniform only switches off, and the same pixels come out either way.
override HAS_CUT: bool = true;
override SUN_MAPS: u32 = 2u; // 0 no sun shadows, 1 a single map, 2 cascades
// whole selection: sorted merged [start, end) element ranges, one per texel, rows of sel_n.y
@group(0) @binding(1) var sel_tex: texture_2d<u32>;

// show-as-built animation (reveal.rs): two texels per element, (offset.xyz, alpha) then
// (tint.rgb linear, mix); read only while sel_n.w holds an element count, else nothing is touched
@group(0) @binding(2) var anim_tex: texture_2d<f32>;
const ANIM_ROW: u32 = 2048u;

// Marked elements (`reveal::Marked`): the texture holds the look of the rest (texel 0 tint, texel 2
// alpha) and of the marked ones (texel 1), then sorted [start, end) ranges as 16-bit halves.
const ANIM_MARKED: u32 = 0x800000u;
const MARKED_FIRST: u32 = 4u;

// a pale element throws its whole shadow: the maps do not change with the marked set
var<private> whole_shadow: bool = false;

fn anim_marked() -> bool { return (u.sel_n.w & ANIM_MARKED) != 0u; }

fn anim_on(e: u32) -> bool { return e < (u.sel_n.w & 0xFFFFFFu); }

fn anim_at(t: u32) -> vec4<f32> {
    return textureLoad(anim_tex, vec2<i32>(i32(t % ANIM_ROW), i32(t / ANIM_ROW)), 0);
}

fn anim_texel(e: u32, k: u32) -> vec4<f32> {
    return anim_at(e * 2u + k);
}

fn is_marked(e: u32) -> bool {
    var lo = 0u;
    var hi = u.sel_n.w & 0x7FFFFFu;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        let r = anim_at(MARKED_FIRST + mid);
        if (((u32(r.x) << 16u) | u32(r.y)) <= e) { lo = mid + 1u; } else { hi = mid; }
    }
    if (lo == 0u) { return false; }
    let r = anim_at(MARKED_FIRST + lo - 1u);
    return e < ((u32(r.z) << 16u) | u32(r.w));
}

fn anim_off(e: u32) -> vec3<f32> {
    if (anim_marked() || !anim_on(e)) { return vec3<f32>(0.0); }
    return anim_texel(e, 0u).xyz;
}

fn anim_alpha(e: u32) -> f32 {
    if (anim_marked()) { return select(anim_at(2u).x, 1.0, whole_shadow || is_marked(e)); }
    if (!anim_on(e)) { return 1.0; }
    return anim_texel(e, 0u).w;
}

fn anim_tint(e: u32) -> vec4<f32> {
    if (anim_marked()) { return anim_at(select(0u, 1u, is_marked(e))); }
    if (!anim_on(e)) { return vec4<f32>(0.0); }
    return anim_texel(e, 1u);
}

fn sel_range(k: u32) -> vec2<u32> {
    let w = max(u.sel_n.y, 1u);
    return textureLoad(sel_tex, vec2<i32>(i32(k % w), i32(k / w)), 0).xy;
}

// element in the selection: [sel.x, sel.y) bounds it; a set of 2+ ranges is binary searched
fn is_selected(e: u32) -> bool {
    if (e < u.sel.x || e >= u.sel.y) { return false; }
    let n = u.sel_n.x;
    if (n < 2u) { return true; }
    var lo = 0u;
    var hi = n;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        if (sel_range(mid).x <= e) { lo = mid + 1u; } else { hi = mid; }
    }
    // lo >= 1: the first range starts at sel.x <= e
    return lo > 0u && e < sel_range(lo - 1u).y;
}

fn is_hovered(e: u32) -> bool {
    return e >= u.sel.z && e < u.sel.w;
}

fn clipped(p: vec3<f32>) -> bool {
    if (!HAS_CUT) { return false; }
    // f32 gets coarser with distance, as in clip::tolerance
    let t = max(1e-4, max(abs(p.x), max(abs(p.y), abs(p.z))) * 4.8e-7);
    // a turned box is tested in its own axes
    var q = p;
    if (u.cut_turn.y != 0.0) {
        let r = p.xy - u.cut_turn.zw;
        let c = u.cut_turn.x;
        let s = u.cut_turn.y;
        q = vec3<f32>(u.cut_turn.z + c * r.x + s * r.y, u.cut_turn.w - s * r.x + c * r.y, p.z);
    }
    let boxed = u.clip_min.w > 0.5 && (any(q < u.clip_min.xyz - vec3<f32>(t)) || any(q > u.clip_max.xyz + vec3<f32>(t)));
    return boxed || (any(u.cut_plane.xyz != vec3<f32>(0.0)) && dot(u.cut_plane.xyz, p) > u.cut_plane.w + max(t, abs(u.cut_plane.w) * 4.8e-7));
}

// world point from pixel coordinates and frame depth
fn world_at(px: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec2<f32>(px.x / u.view.x * 2.0 - 1.0, 1.0 - px.y / u.view.y * 2.0);
    let h = u.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    return h.xyz / h.w;
}

// 4x4 (Bayer) screen-door transparency threshold for a frame pixel
fn bayer4(px: vec2<f32>) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let x = u32(px.x) & 3u;
    let y = u32(px.y) & 3u;
    return (m[y * 4u + x] + 0.5) / 16.0;
}

// category coverage (tag bits 24-27): 1 - as is, 0 - hidden
fn cat_cov(tag: u32) -> f32 {
    let k = (tag >> 24u) & 15u;
    return u.cats[k >> 2u][k & 3u];
}

// some category is drawn as a ghost (`TempCats::Focus`)
fn ghosts_on() -> bool {
    let z = vec4<f32>(0.0);
    return any(u.cats[0] < z) || any(u.cats[1] < z) || any(u.cats[2] < z) || any(u.cats[3] < z);
}

// vertex is not drawn: category hidden (a ghost has its own pass) or section fill disabled
fn vertex_hidden(tag: u32) -> bool {
    // axes and reference planes (tags 26, 27) are drawing aids: not in the realistic style
    let t = tag & 0xF0007FFFu;
    if (u.tone.w > 0.5 && (t == 26u || t == 27u)) { return true; }
    return cat_cov(tag) <= 0.0 || (u.style.z > 0.5 && (tag & 0xF0000000u) == 0x10000000u);
}

// distance "from the eye" for effects: in ortho the eye is virtual - the offset is subtracted
fn eye_len(p: vec3<f32>) -> f32 {
    return max(length(p - u.eye.xyz) - u.style.w, 0.02 * u.eye.w);
}

// orbit eye: in ortho, forward from the virtual eye by the offset (ground centre and grid fade)
fn orbit_eye() -> vec3<f32> {
    if (u.style.w <= 0.0) { return u.eye.xyz; }
    let a = u.inv_view_proj * vec4<f32>(0.0, 0.0, 1.0, 1.0);
    let b = u.inv_view_proj * vec4<f32>(0.0, 0.0, 0.5, 1.0);
    let f = normalize(b.xyz / b.w - a.xyz / a.w);
    return u.eye.xyz + f * u.style.w;
}

// face coverage: category transparency (x-ray faces are blended, not dropped); 1 - opaque (edges ignore
// category transparency)
fn coverage(tag: u32, e: u32) -> f32 {
    var c = anim_alpha(e);
    if ((tag & 0x80000000u) == 0u) { c = c * cat_cov(tag); }
    return c;
}

// face is not drawn: wireframe or screen-door transparency (identical in the pre-pass and in colour)
fn face_dropped(tag: u32, px: vec2<f32>, e: u32) -> bool {
    if (u.style.x > 2.5 && u.style.x < 3.5) { return true; }
    let c = coverage(tag, e);
    return c < 1.0 && bayer4(px) > c;
}

// Sky seen from direction `d` (z up): horizon band, zenith above, ground below.
fn sky_dir(d: vec3<f32>) -> vec3<f32> {
    let up = clamp(d.z, -1.0, 1.0);
    // what a surface mirrors near the horizon is darker than the pale band painted behind the model
    let hz = u.sky[1].xyz * 0.72;
    if (up >= 0.0) { return mix(hz, u.sky[0].xyz, pow(up, 0.55)); }
    return mix(hz, u.sky[2].xyz, smoothstep(0.0, 0.45, -up));
}

// Diffuse ambient light for a surface normal: ground below, sky above, the same colours the
// viewport background is painted with.
// The normal turned to the side of the face the eye sees. The side is the triangle's own (from
// the screen derivatives): a smooth normal leaning past the eye at a grazing angle keeps its side.
fn eye_side(n: vec3<f32>, dpx: vec3<f32>, dpy: vec3<f32>, to_eye: vec3<f32>) -> vec3<f32> {
    let g = cross(dpx, dpy);
    let s = select(dot(n, to_eye), dot(g, to_eye) * dot(g, n), dot(g, g) > 1e-24);
    return select(n, -n, s < 0.0);
}

fn sky_ambient(n: vec3<f32>) -> vec3<f32> {
    let top = mix(u.sky[1].xyz, u.sky[0].xyz, 0.6);
    return mix(u.sky[2].xyz, top, n.z * 0.5 + 0.5);
}

// 1 under a clear sky with the sun near the horizon, 0 from mid-morning on, under cloud and in
// the viewport's own light (`FrameUniforms::low_sun`).
fn low_sun() -> f32 { return u.wind.w; }

// Skylight while the sun is low: what the sun does not reach sees the blue of the open sky, so
// shadows turn cool against the warm light.
fn cool_fill(c: vec3<f32>) -> vec3<f32> {
    let k = low_sun();
    let w = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return mix(c, w * vec3<f32>(0.80, 0.97, 1.26), 0.7 * k) * (1.0 - 0.25 * k);
}

// Exact sRGB decode (piecewise): the inverse of the transfer the sRGB target applies on write,
// so a material colour comes back unchanged.
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// Filmic curve (published fit): contrast and soft shoulder, for the realistic style.
fn tone_filmic(c: vec3<f32>) -> vec3<f32> {
    return c * (2.51 * c + vec3<f32>(0.03)) / (c * (2.43 * c + vec3<f32>(0.59)) + vec3<f32>(0.14));
}

// Hable's film curve, white at 11.2, with its exposure bias of 2.
fn tone_hable(c: vec3<f32>) -> vec3<f32> {
    let f = fn_hable(c * 2.0) / fn_hable(vec3<f32>(11.2));
    return f;
}

fn fn_hable(x: vec3<f32>) -> vec3<f32> {
    return ((x * (0.15 * x + 0.05) + 0.004) / (x * (0.15 * x + 0.5) + 0.06)) - 0.0667;
}

// The tone curve of the realistic style with the picture settings of the view; `at` is the
// place in the frame, 0..1. Without settings the neutral curve alone.
fn tone_out(c0: vec3<f32>, at: vec2<f32>) -> vec3<f32> {
    if (u.grade[1].w < 0.5) { return tone_neutral(c0); }
    let c = max(c0, vec3<f32>(0.0)) * u.grade[0].xyz;
    let curve = u32(u.grade[0].w + 0.5);
    var t = tone_neutral(c);
    if (curve == 1u) { t = tone_hable(c); }
    if (curve == 2u) { t = tone_filmic(c); }
    let y = dot(t, vec3<f32>(0.2126, 0.7152, 0.0722));
    t = max(mix(vec3<f32>(y), t, u.grade[1].y), vec3<f32>(0.0));
    // contrast around the mid grey, in stops
    t = 0.18 * pow(t / 0.18 + vec3<f32>(1e-6), vec3<f32>(u.grade[1].x));
    let q = at * 2.0 - vec2<f32>(1.0);
    t = t * (1.0 - u.grade[1].z * smoothstep(0.35, 1.6, dot(q, q)));
    return min(t, vec3<f32>(1.0));
}

// Neutral curve: colours below the shoulder pass unchanged (material colours stay true),
// only values near white are compressed and slightly desaturated.
fn tone_neutral(c0: vec3<f32>) -> vec3<f32> {
    let start = 0.76;
    let d = 1.0 - start;
    var c = max(c0, vec3<f32>(0.0));
    let x = min(c.x, min(c.y, c.z));
    let off = select(0.04, x - 6.25 * x * x, x < 0.08);
    c = c - vec3<f32>(off);
    let peak = max(c.x, max(c.y, c.z));
    if (peak < start) { return c + vec3<f32>(off); }
    let np = 1.0 - d * d / (peak + d - start);
    c = c * (np / peak);
    let g = 1.0 - 1.0 / (0.15 * (peak - np) + 1.0);
    return mix(c, vec3<f32>(np), g);
}

// The realistic faces write linear HDR for the accumulation buffer: the tone curve comes at the
// frame output (`fs_present`).
fn hdr_out() -> bool {
    return (u32(u.post.x + 0.5) & 1u) != 0u;
}

// Rotation of a per-pixel noise by the accumulation sample (golden ratio steps): sample 0 is the
// noise as it was, later samples spread it evenly.
fn sample_turn(noise: f32) -> f32 {
    return fract(noise + u.post.z * 0.618034);
}

// Haze towards the horizon colour: by distance (density sky[1].w) and as a ground mist that thins
// with height (sky[0].w: share per metre at ground level, sky[2].w: height it thins over).
// Both 0 (plan, ortho) leave `c` untouched.
fn haze(c: vec3<f32>, dist: f32, z: f32) -> vec3<f32> {
    var res = c;
    let k = u.sky[1].w;
    if (k > 0.0) {
        // starts well beyond the camera distance and the model, so the model itself keeps its
        // colours, also for a walker or before a detail
        let x = max(dist / max(max(u.eye.w * 10.0, u.live.w * 5.0), 1.0) - 0.3, 0.0);
        let f = 1.0 - exp(-x * x * 3.0 * k);
        res = mix(res, u.sky[1].xyz, clamp(f, 0.0, 0.5));
    }
    return haze_air(res, dist, z);
}

// The air the view asks for, on top of the sky's own haze: by distance above 1, and the mist.
fn haze_air(c: vec3<f32>, dist: f32, z: f32) -> vec3<f32> {
    var res = c;
    // above 1 the view's distance haze also counts metres, so it reaches the model itself
    if (u.live.z > 0.0) { res = mix(res, u.sky[1].xyz, min(1.0 - exp(-u.live.z * dist), 0.85)); }
    let sigma = u.sky[0].w;
    if (sigma > 0.0) {
        // exponential fog integrated along the ray from the eye, in closed form
        let h = max(u.sky[2].w, 0.1);
        let a = max(u.eye.z - u.view.w, 0.0) / h;
        let b = max(z - u.view.w, 0.0) / h;
        var mean = exp(-a);
        if (abs(b - a) > 1e-3) { mean = (exp(-a) - exp(-b)) / (b - a); }
        res = mix(res, u.sky[1].xyz, min(1.0 - exp(-sigma * dist * mean), 0.85));
    }
    return res;
}

// The same air over what is painted behind the model, from `o` along `d`: the open ground as far
// as it lies, the sky through the whole layer of mist above the eye.
fn haze_behind(c: vec3<f32>, o: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    if (d.z < 0.0) {
        let t = (u.view.w - o.z) / min(d.z, -1e-5);
        if (t <= 0.0) { return c; }
        return haze_air(c, t, u.view.w);
    }
    let sigma = u.sky[0].w;
    if (sigma <= 0.0) { return c; }
    let h = max(u.sky[2].w, 0.1);
    let through = sigma * exp(-max(o.z - u.view.w, 0.0) / h) * h / max(d.z, 1e-4);
    return mix(c, u.sky[1].xyz, min(1.0 - exp(-through), 0.85));
}

// Lattice hash for value noise: integer cell coordinates, odd multipliers, then a public-domain
// 32-bit avalanche finalizer (xorshift-multiply). Integer maths, so equal on every GPU.
fn hash21(p: vec2<f32>) -> f32 {
    let c = vec2<u32>(bitcast<u32>(i32(floor(p.x))), bitcast<u32>(i32(floor(p.y))));
    var h = (c.x * 0x9e3779b1u) ^ (c.y * 0x85ebca77u);
    h = h ^ (h >> 16u);
    h = h * 0x7feb352du;
    h = h ^ (h >> 15u);
    h = h * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

fn vnoise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (vec2<f32>(3.0) - 2.0 * f);
    return mix(mix(hash21(i), hash21(i + vec2<f32>(1.0, 0.0)), s.x),
               mix(hash21(i + vec2<f32>(0.0, 1.0)), hash21(i + vec2<f32>(1.0, 1.0)), s.x), s.y);
}


// The sky is painted behind the model (flag 2 of `post.x`): reflections then mirror that sky.
fn painted_sky() -> bool {
    return (u32(u.post.x + 0.5) & 2u) != 0u;
}

// The view asked for no painted ground (flag 16 of `post.x`).
fn no_ground() -> bool {
    return (u32(u.post.x + 0.5) & 16u) != 0u;
}

// The open ground seen from `o` along `d` (d.z < 0): a plane at the ground level lit like a
// model face (sky from above, the sun), mottled meadow tones, fading into the horizon haze.
fn ground_env(o: vec3<f32>, d: vec3<f32>, detail: bool) -> vec3<f32> {
    let far = u.sky[1].xyz;
    if (no_ground()) { return far; }
    let t = (u.view.w - o.z) / min(d.z, -1e-5);
    if (t <= 0.0) { return far; }
    return ground_at((o + d * t).xy, t, 1.0, 1.0, detail);
}

// The ground at `p`, `t` from the eye: `s` the sunlight and `ao` the open sky that reach it.
// `detail` off: one even tone, for what only shows in a reflection.
fn ground_at(p: vec2<f32>, t: f32, s: f32, ao: f32, detail: bool) -> vec3<f32> {
    let far = u.sky[1].xyz;
    // detail finer than a pixel at that distance would only shimmer: it fades out
    let fine = 1.0 - smoothstep(15.0, 60.0, t);
    let wide = 1.0 - smoothstep(250.0, 1200.0, t);
    // patches over tens of metres, clumps over metres, tufts close by
    var patchy = 0.5;
    var mott = 1.0;
    if (detail) {
        let mid = 1.0 - smoothstep(60.0, 260.0, t);
        patchy = vnoise2(p * 0.035 + vec2<f32>(3.7, 8.1));
        mott = 1.0 + wide * 0.30 * (patchy - 0.5) + mid * 0.24 * (vnoise2(p * 0.21) - 0.5) + fine * 0.26 * (vnoise2(p * 1.1) - 0.5);
    }
    let tint = mix(vec3<f32>(0.17, 0.29, 0.12), vec3<f32>(0.25, 0.31, 0.16), smoothstep(0.2, 0.85, patchy) * wide);
    let l = normalize(-u.light_dir.xyz);
    // blades stand up, so a low sun still lights a meadow
    let sun = u.sun.xyz * (1.0 + 0.45 * low_sun()) * max(l.z, 0.6) * (1.0 - step(0.5, u.tone.y));
    let top = mix(u.sky[1].xyz, u.sky[0].xyz, 0.6);
    // between the blades little light comes back, so the contact at a wall's foot is dark
    let fill = cool_fill(top) * 0.62 * ao * ao;
    let beam = sun * s * mix(1.0, ao, 0.8);
    // the eye adapts to the colour of the light: grass stays green under a low orange sun
    let grey = vec3<f32>(0.2126, 0.7152, 0.0722);
    let lit = tint * mott * (mix(fill, vec3<f32>(dot(fill, grey)), 0.4) + mix(beam, vec3<f32>(dot(beam, grey)), 0.6));
    // near ground keeps its own colour, the far one dissolves in the air
    let q = t / max(u.eye.w * 6.0, 120.0);
    // towards the skyline the ground goes over into the air, so no dark edge stands against it
    let dip = 1.0 - smoothstep(0.0, 0.035, (u.eye.z - u.view.w) / max(t, 1e-3));
    let k = max(1.0 - exp(-q * q), 0.9 * dip * dip);
    return mix(lit, far, clamp(k, 0.0, 1.0));
}

// The analytic sky from `o` along `d`: horizon band, zenith above, the ground plane below, the
// air glowing around the sun and, with `disc`, the sun's disc (radiance, before exposure).
fn sky_env(o: vec3<f32>, d: vec3<f32>, disc: bool) -> vec3<f32> {
    if (d.z < 0.0) { return ground_env(o, d, disc); }
    var c = mix(u.sky[1].xyz, u.sky[0].xyz, pow(clamp(d.z, 0.0, 1.0), 0.42));
    if (u.post.w < 0.02 && u.tone.y < 0.5) {
        // deeper blue towards the zenith, so the gradient shows through the tone curve
        c = c * mix(vec3<f32>(1.0), vec3<f32>(0.58, 0.76, 1.0), smoothstep(0.0, 0.7, d.z));
        // a clear sky (small sun disc) carries thin fair-weather clouds on a high layer
        let q = d.xy / (d.z + 0.12) * 1.5;
        let f = 0.55 * vnoise2(q * 1.3) + 0.28 * vnoise2(q * 2.9 + vec2<f32>(3.1, 1.7)) + 0.17 * vnoise2(q * 6.3 + vec2<f32>(7.7, 5.2));
        let cover = smoothstep(0.50, 0.82, f) * smoothstep(0.02, 0.22, d.z) * 0.8;
        c = mix(c, u.sky[1].xyz * 0.65 + u.sun.xyz * 0.32, cover);
    }
    if (u.tone.y < 0.5) {
        let s = normalize(-u.light_dir.xyz);
        let cg = max(dot(d, s), 0.0);
        c = c + u.sun.xyz * (0.6 * pow(cg, 400.0) + 0.06 * pow(cg, 8.0));
        if (disc) {
            let r = max(u.post.w, 0.004);
            c = c + u.sun.xyz * 40.0 * smoothstep(cos(r * 1.15), cos(r * 0.85), cg);
        }
    }
    return c;
}

// What a surface at `o` mirrors along `d`: the painted sky, else the viewport's sky bands.
fn env_at(o: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    if (painted_sky()) { return sky_env(o, d, false); }
    return sky_dir(d);
}
