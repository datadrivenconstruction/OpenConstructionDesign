// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Fullscreen passes: depth-based ambient occlusion (GTAO) and frame output to the window.

// depth read as a plain float texture: GL has no texel load from depth textures
@group(1) @binding(0) var depth_tex: texture_2d<f32>;
@group(1) @binding(1) var frame_tex: texture_2d<f32>;
@group(1) @binding(2) var frame_smp: sampler;
// accumulation path: the mean so far (resolve) or the bloom (frame output)
@group(1) @binding(3) var aux_tex: texture_2d<f32>;
// the pre-pass: x the element, yzw the plane of its face (octahedral xy, offset); x of the
// plane = 4 marks a pixel without one (same layout as `id_tex` in mesh.wgsl)
@group(1) @binding(4) var id_tex: texture_2d<u32>;

struct FOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> FOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: FOut;
    o.clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    return o;
}

fn depth_px(p: vec2<i32>) -> f32 {
    let s = vec2<i32>(textureDimensions(depth_tex)) - vec2<i32>(1);
    return textureLoad(depth_tex, clamp(p, vec2<i32>(0), s), 0).x;
}

// Ground-truth ambient occlusion (Jimenez et al. 2016, "Practical Realtime Strategies for Accurate
// Indirect Occlusion"), written for this renderer in world coordinates. Per pixel one slice through
// the view ray along a noise-turned screen direction; the horizon on each side comes from a short
// march over the depth buffer, and the cosine-weighted visible arc is integrated in closed form.
// The falloff towards the radius and the lowest-horizon start follow XeGTAO (MIT, see NOTICE).
// The main pass does the blur; the accumulating still frame averages the slices.
const GTAO_PI: f32 = 3.14159265;

// Largest cosine of the horizon angle (against the view vector) along one screen direction. `n`:
// normal, `tdir`: the slice's direction in the tangent plane, `low`: its cosine against the view
// vector (the horizon of an open surface), `cg`: that of the normal within the slice, `pl2`: the
// normal's share in the slice. A sample is measured by its height over the tangent plane, so a
// pixel read beside the slice line cannot make a flat surface shade itself.
fn gtao_horizon(p: vec3<f32>, n: vec3<f32>, px: vec2<f32>, sdir: vec2<f32>, tdir: vec3<f32>, rpx: f32, r: f32, jit: f32, steps: i32, low: f32, cg: f32, pl2: f32) -> f32 {
    var c = low;
    let near_r = r * 0.385;
    let span = r * 0.615;
    for (var j = 0; j < steps; j = j + 1) {
        let t = (f32(j) + jit) / f32(steps);
        let s = max(t * t * rpx, f32(j) + 1.0);
        let at = floor(px + sdir * s) + 0.5;
        let sd = depth_px(vec2<i32>(at));
        if (sd <= 0.0) { continue; }
        let h = world_at(at, sd) - p;
        let dl = length(h);
        if (dl < 1e-4) { continue; }
        // 1% of the distance is depth and normal noise
        let up = min(max(dot(h, n) - 0.01 * dl, 0.0) / pl2, dl);
        var along = sqrt(max(dl * dl - up * up, 0.0));
        if (up > 0.5 * dl && dot(h, tdir) < 0.0) { along = -along; }
        // beyond the radius a sample says nothing (thin things do not cast far shadows)
        let w = clamp(1.0 - (dl - near_r) / span, 0.0, 1.0);
        c = max(c, mix(low, (along * low + up * cg) / dl, w));
    }
    return c;
}

// Occlusion of one slice, 1 = open. The open arc of a slice is above or below 1 by its turn and 1
// only in the mean over all turns; taking the closed part off that mean keeps an open surface at 1
// in every slice. Below 0 is legal here: the mean over the slices is what counts.
fn gtao_slice(gam: f32, pl2: f32, c0: f32, c1: f32) -> f32 {
    let sg = sin(gam);
    let cg = cos(gam);
    let h1 = gam + min(acos(clamp(c1, -1.0, 1.0)) - gam, 0.5 * GTAO_PI);
    let h0 = gam + max(-acos(clamp(c0, -1.0, 1.0)) - gam, -0.5 * GTAO_PI);
    let seen = 0.25 * ((cg + 2.0 * h0 * sg - cos(2.0 * h0 - gam)) + (cg + 2.0 * h1 * sg - cos(2.0 * h1 - gam)));
    return 1.0 - pl2 * (cg + gam * sg - seen);
}

@fragment
fn fs_ssao(i: FOut) -> @location(0) vec4<f32> {
    let k = u.view.z;
    let ip = vec2<i32>(i.clip.xy * k);
    // the centre of the pixel the depth is read from: the shading frame's own centre lies between pixels
    let pc = vec2<f32>(ip) + 0.5;
    let d = depth_px(ip);
    if (d <= 0.0) { return vec4<f32>(1.0); }
    let p = world_at(pc, d);
    let s = i32(k);
    let pr = world_at(pc + vec2<f32>(k, 0.0), depth_px(ip + vec2<i32>(s, 0)));
    let pl = world_at(pc - vec2<f32>(k, 0.0), depth_px(ip - vec2<i32>(s, 0)));
    let pd = world_at(pc + vec2<f32>(0.0, k), depth_px(ip + vec2<i32>(0, s)));
    let pu = world_at(pc - vec2<f32>(0.0, k), depth_px(ip - vec2<i32>(0, s)));
    var dx = pr - p;
    if (length(p - pl) < length(dx)) { dx = p - pl; }
    var dy = pd - p;
    if (length(p - pu) < length(dy)) { dy = p - pu; }
    var n = normalize(cross(dx, dy));
    let to_eye = u.eye.xyz - p;
    if (dot(n, to_eye) < 0.0) { n = -n; }
    let v = normalize(to_eye);
    let dist = eye_len(p);
    // a still realistic frame reaches from the corner's crease to the room's scale
    let wide = select(1.0, 1.0 + 3.0 * fract(u.post.z * 0.618034), hdr_out() && u.post.z > 0.5);
    let reach = select(1.0, u.grade[4].x, u.grade[4].x > 0.0);
    let radius = clamp(dist * 0.035, 0.25, 0.9) * wide * reach;
    // two interleaved-gradient noises (Jimenez 2014): the slice's turn and the steps' offset
    let n1 = sample_turn(fract(52.9829189 * fract(dot(i.clip.xy, vec2<f32>(0.06711056, 0.00583715)))));
    let n2 = sample_turn(fract(52.9829189 * fract(dot(i.clip.xy, vec2<f32>(0.00583715, 0.06711056)))));
    let phi = n1 * GTAO_PI;
    let sdir = vec2<f32>(cos(phi), sin(phi));
    // the slice direction in the world: one screen step at the pixel's own depth, made square to the view
    let step_w = world_at(pc + sdir * 4.0, d) - p;
    var dirw = step_w - v * dot(step_w, v);
    if (length(dirw) < 1e-6) { return vec4<f32>(1.0); }
    dirw = normalize(dirw);
    let axis = normalize(cross(dirw, v));
    let proj = n - axis * dot(n, axis);
    let pl2 = length(proj);
    if (pl2 < 1e-4) { return vec4<f32>(1.0); }
    let gam = select(-1.0, 1.0, dot(proj, dirw) >= 0.0) * acos(clamp(dot(proj, v) / pl2, -1.0, 1.0));
    let rpx = clamp(radius * 4.0 / max(length(step_w), 1e-6), 4.0, 0.2 * u.view.y);
    // steps per side: 3 on the cheap level, 5 on the others (the old kernel's 6 and 10 depth reads)
    let steps = select(3, 5, u.params.z > 1.5);
    let sg = sin(gam);
    let cg = cos(gam);
    // the open horizon lies a quarter turn off the normal: cos(gam + 90) ahead, cos(gam - 90) behind
    let tdir = dirw * cg - v * sg;
    let c1 = gtao_horizon(p, n, pc, sdir, tdir, rpx, radius, n2, steps, -sg, cg, pl2);
    let c0 = gtao_horizon(p, n, pc, -sdir, -tdir, rpx, radius, n2, steps, sg, cg, pl2);
    let strength = select(1.0, u.grade[4].y, u.grade[4].w > 0.5);
    let open = 1.0 - (1.0 - gtao_slice(gam, pl2, c0, c1)) * strength;
    // -0.6..1 in the 8-bit target; `ao_open` in mesh.wgsl undoes it and cuts to 0..1 after the blur
    let ao = clamp((open + 0.6) / 1.6, 0.0, 1.0);
    return vec4<f32>(ao, ao, ao, 1.0);
}

// The kernel before GTAO, for adapters and levels where GTAO is too dear or not measured
// (`FrameFx::gtao`). Hemisphere sampling in world coordinates: normal from neighbouring depth points (the side
// with the smaller jump), kernel rotation by per-pixel noise; the main pass does the blur.
@fragment
fn fs_ssao_kernel(i: FOut) -> @location(0) vec4<f32> {
    let k = u.view.z;
    let pc = i.clip.xy * k;
    let ip = vec2<i32>(pc);
    let d = depth_px(ip);
    if (d <= 0.0) { return vec4<f32>(1.0); }
    let p = world_at(pc, d);
    let s = i32(k);
    let pr = world_at(pc + vec2<f32>(k, 0.0), depth_px(ip + vec2<i32>(s, 0)));
    let pl = world_at(pc - vec2<f32>(k, 0.0), depth_px(ip - vec2<i32>(s, 0)));
    let pd = world_at(pc + vec2<f32>(0.0, k), depth_px(ip + vec2<i32>(0, s)));
    let pu = world_at(pc - vec2<f32>(0.0, k), depth_px(ip - vec2<i32>(0, s)));
    var dx = pr - p;
    if (length(p - pl) < length(dx)) { dx = p - pl; }
    var dy = pd - p;
    if (length(p - pu) < length(dy)) { dy = p - pu; }
    var n = normalize(cross(dx, dy));
    let to_eye = u.eye.xyz - p;
    if (dot(n, to_eye) < 0.0) { n = -n; }
    let dist = eye_len(p);
    // the samples of a still realistic frame reach from the corner's crease to the room's scale:
    // their mean is a contact shadow with a wide soft skirt
    let wide = select(1.0, 1.0 + 3.0 * fract(u.post.z * 0.618034), hdr_out() && u.post.z > 0.5);
    let reach = select(1.0, u.grade[4].x, u.grade[4].x > 0.0);
    let radius = clamp(dist * 0.035, 0.25, 0.9) * wide * reach;
    let t = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.x) > 0.8);
    let b1 = normalize(cross(n, t));
    let b2 = cross(n, b1);
    // interleaved gradient noise (published, Jimenez 2014); golden-angle spiral of samples below
    let noise = sample_turn(fract(52.9829189 * fract(dot(i.clip.xy, vec2<f32>(0.06711056, 0.00583715)))));
    let count = select(6, 10, u.params.z > 1.5);
    var occ = 0.0;
    for (var j = 0; j < count; j = j + 1) {
        let fj = f32(j);
        let a = (fj + noise) * 2.39996323;
        let r = sqrt((fj + 0.5) / f32(count));
        let h = sqrt(1.0 - r * r);
        let len = radius * mix(0.2, 1.0, fract(fj * 0.618034 + noise));
        let dir = b1 * (cos(a) * r) + b2 * (sin(a) * r) + n * h;
        let sp = p + dir * len;
        let c = u.view_proj * vec4<f32>(sp, 1.0);
        let ndc = c.xy / c.w;
        let spx = vec2<f32>((ndc.x * 0.5 + 0.5) * u.view.x, (0.5 - ndc.y * 0.5) * u.view.y);
        let sd = depth_px(vec2<i32>(spx));
        if (sd <= 0.0) { continue; }
        let q = world_at(spx, sd);
        let dq = eye_len(q);
        let ds = eye_len(sp);
        if (dq < ds - 0.02) {
            occ = occ + smoothstep(0.0, 1.0, radius / max(abs(dist - dq), 1e-3));
        }
    }
    let strength = select(1.0, u.grade[4].y, u.grade[4].w > 0.5);
    let ao = clamp(1.0 - occ / f32(count) * 1.15 * strength, 0.0, 1.0);
    // stored as `fs_ssao` stores it
    let stored = (ao + 0.6) / 1.6;
    return vec4<f32>(stored, stored, stored, 1.0);
}

fn eye_dist(p: vec2<i32>) -> f32 {
    let d = depth_px(p);
    if (d <= 0.0) { return 1e9; }
    return eye_len(world_at(vec2<f32>(p) + 0.5, d));
}

fn eye_pos(p: vec2<i32>) -> vec3<f32> {
    return world_at(vec2<f32>(p) + 0.5, depth_px(p));
}

// Edge smoothing for frames drawn without multisampling: pixels whose neighbours differ in
// brightness or coverage are blended with them, premultiplied so the backdrop edge is smoothed too.
fn smooth_edges(c: vec4<f32>, ip: vec2<i32>) -> vec4<f32> {
    let dim = vec2<i32>(textureDimensions(frame_tex));
    let hi = dim - vec2<i32>(1, 1);
    let n = textureLoad(frame_tex, clamp(ip + vec2<i32>(0, -1), vec2<i32>(0, 0), hi), 0);
    let s = textureLoad(frame_tex, clamp(ip + vec2<i32>(0, 1), vec2<i32>(0, 0), hi), 0);
    let e = textureLoad(frame_tex, clamp(ip + vec2<i32>(1, 0), vec2<i32>(0, 0), hi), 0);
    let w = textureLoad(frame_tex, clamp(ip + vec2<i32>(-1, 0), vec2<i32>(0, 0), hi), 0);
    let k = vec3<f32>(0.299, 0.587, 0.114);
    let lc = dot(c.rgb, k) * c.a + 0.5 * c.a;
    let ln = dot(n.rgb, k) * n.a + 0.5 * n.a;
    let ls = dot(s.rgb, k) * s.a + 0.5 * s.a;
    let le = dot(e.rgb, k) * e.a + 0.5 * e.a;
    let lw = dot(w.rgb, k) * w.a + 0.5 * w.a;
    let hi_l = max(max(max(ln, ls), max(le, lw)), lc);
    let lo_l = min(min(min(ln, ls), min(le, lw)), lc);
    let b = smoothstep(0.16, 0.5, hi_l - lo_l) * 0.5;
    if (b <= 0.0) { return c; }
    let p = vec4<f32>(c.rgb * c.a, c.a) * (1.0 - b)
        + (vec4<f32>(n.rgb * n.a, n.a) + vec4<f32>(s.rgb * s.a, s.a)
        + vec4<f32>(e.rgb * e.a, e.a) + vec4<f32>(w.rgb * w.a, w.a)) * (b * 0.25);
    return vec4<f32>(p.rgb / max(p.a, 1e-4), p.a);
}


fn seen_px(p: vec2<i32>) -> vec4<u32> {
    let s = vec2<i32>(textureDimensions(id_tex)) - vec2<i32>(1);
    return textureLoad(id_tex, clamp(p, vec2<i32>(0), s), 0);
}

fn seen_normal(s: vec4<u32>) -> vec3<f32> {
    let o = bitcast<vec2<f32>>(s.yz);
    return normalize(vec3<f32>(o, max(1.0 - abs(o.x) - abs(o.y), 0.0)));
}

// The planes of two pre-pass pixels are one plane: same normal (either way round) and the
// offsets n.p within a tolerance that grows with the distance (depth precision).
fn same_plane(c: vec4<u32>, n: vec4<u32>, nc: vec3<f32>, dist: f32) -> bool {
    let d = dot(nc, seen_normal(n));
    if (abs(d) < 0.9995) { return false; }
    let off_n = select(-bitcast<f32>(n.w), bitcast<f32>(n.w), d > 0.0);
    return abs(bitcast<f32>(c.w) - off_n) < max(0.002, dist * 0.0003);
}

// Pixels of element `id` in a row through `ip` along `step`, counted up to `cap`.
fn run_px(ip: vec2<i32>, id: u32, dir: vec2<i32>, cap: i32) -> i32 {
    var n = 1;
    for (var side = 0; side < 2; side = side + 1) {
        let s = dir * (1 - 2 * side);
        for (var k = 1; k <= cap && n < cap; k = k + 1) {
            if (seen_px(ip + s * k).x != id) { break; }
            n = n + 1;
        }
    }
    return n;
}

// Weight of a line by the narrower side of its element on screen: none under 3 pixels, full from
// 10 (of a 1080-line frame, so a scaled moving frame weighs the same), no steps between.
fn id_fade(ip: vec2<i32>, id: u32) -> f32 {
    let px = max(u.view.y / 1080.0, 0.5);
    let cap = i32(ceil(10.0 * px));
    let side = min(run_px(ip, id, vec2<i32>(1, 0), cap), run_px(ip, id, vec2<i32>(0, 1), cap));
    return smoothstep(3.0 * px, 10.0 * px, f32(side));
}

// Feature edge from the pre-pass at the pixel: a neighbour `w` pixels away on the same surface
// (depth close) that is another element, or a face turned more than 25 degrees (planes are
// unsigned, so |dot|). Counted over four neighbours and softened (1 of 4 = half), which keeps a
// diagonal line from stepping; the line is `w` pixels wide at any distance.
fn id_edge(ip: vec2<i32>, w: i32, dist: f32) -> f32 {
    let c = seen_px(ip);
    let ok = bitcast<f32>(c.y) < 3.0;
    var nc = vec3<f32>(0.0);
    if (ok) { nc = seen_normal(c); }
    var hits = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let d = select(select(vec2<i32>(0, -w), vec2<i32>(0, w), k == 1), select(vec2<i32>(-w, 0), vec2<i32>(w, 0), k == 3), k >= 2);
        let q = ip + d;
        let near = abs(eye_dist(q) - dist) < dist * 0.02 * f32(w);
        let n = seen_px(q);
        if (!near) { continue; }
        if (n.x != c.x) {
            // two elements in one plane that run on (a wall split in two) are one surface: no line
            if (!(ok && bitcast<f32>(n.y) < 3.0 && same_plane(c, n, nc, dist))) { hits = hits + 1.0; }
            continue;
        }
        if (ok && bitcast<f32>(n.y) < 3.0 && abs(dot(nc, seen_normal(n))) < 0.906) { hits = hits + 1.0; }
    }
    if (hits == 0.0) { return 0.0; }
    return smoothstep(0.0, 2.0, hits) * 0.6 * id_fade(ip, c.x);
}

// Frame output; outline from two cues, once per pixel and with no face redraw: a depth jump
// (a neighbour clearly farther: silhouette) and, when `look.y` > 0, a fold (a neighbour that
// leaves the tangent plane of the pixel). The width follows the frame height (`look.x`).
@fragment
fn fs_composite(i: FOut) -> @location(0) vec4<f32> {
    return composite(i);
}

// The sample mixed into the mean of the samples before it (32-bit buffers, weight in the shader).
@fragment
fn fs_resolve(i: FOut) -> @location(0) vec4<f32> {
    var c = composite(i);
    if (u.post.z < 0.5) { return select(vec4<f32>(0.0), c, finite4(c)); }
    let prev = textureLoad(aux_tex, vec2<i32>(i.clip.xy), 0);
    // one sample that is not a number would stay in the mean for good, and the bloom would
    // spread it into a black patch around the face: such a sample is left out
    if (!finite4(c)) { return select(vec4<f32>(0.0), prev, finite4(prev)); }
    if (!finite4(prev)) { return c; }
    return mix(prev, c, 1.0 / (u.post.z + 1.0));
}

// Every component a finite number (no NaN, no infinity), by the exponent bits.
fn finite4(v: vec4<f32>) -> bool {
    let e = bitcast<vec4<u32>>(v) & vec4<u32>(0x7f800000u);
    return all(e != vec4<u32>(0x7f800000u));
}

// Outline of the whole building between its ghosts and the empty background: the pixel just
// outside, inked by how much its neighbours cover.
fn ghost_outline(c: vec4<f32>, ip: vec2<i32>) -> vec4<f32> {
    let w = max(i32(round(u.look.x)), 1);
    let hi = vec2<i32>(textureDimensions(frame_tex)) - vec2<i32>(1);
    let z = vec2<i32>(0);
    let a = max(max(textureLoad(frame_tex, clamp(ip + vec2<i32>(w, 0), z, hi), 0).a,
                    textureLoad(frame_tex, clamp(ip - vec2<i32>(w, 0), z, hi), 0).a),
                max(textureLoad(frame_tex, clamp(ip + vec2<i32>(0, w), z, hi), 0).a,
                    textureLoad(frame_tex, clamp(ip - vec2<i32>(0, w), z, hi), 0).a));
    let k = smoothstep(0.02, 0.05, a) * 0.6;
    let ink = mix(vec3<f32>(0.30, 0.33, 0.38), vec3<f32>(0.50, 0.55, 0.62), u.params.x);
    return vec4<f32>(c.rgb + ink * k, c.a + k);
}

fn composite(i: FOut) -> vec4<f32> {
    let c0 = textureSampleLevel(frame_tex, frame_smp, i.uv, 0.0);
    let ip = vec2<i32>(i.uv * u.view.xy);
    var c = c0;
    if (u.look.w > 0.5) { c = smooth_edges(c0, ip); }
    if (u.fx.y > 0.5 && c0.a < 0.02 && ghosts_on()) { return ghost_outline(c, ip); }
    let d = depth_px(ip);
    if (c0.a < 0.99 || d <= 0.0 || u.fx.y < 0.5) { return c; }
    let w = max(i32(round(u.look.x)), 1);
    let dist = eye_len(world_at(vec2<f32>(ip) + 0.5, d));
    let far = max(max(eye_dist(ip + vec2<i32>(w, 0)), eye_dist(ip - vec2<i32>(w, 0))),
                  max(eye_dist(ip + vec2<i32>(0, w)), eye_dist(ip - vec2<i32>(0, w))));
    // diagonal neighbours round off the stair steps of the depth edge
    let dg = max(max(eye_dist(ip + vec2<i32>(w, w)), eye_dist(ip - vec2<i32>(w, w))),
                 max(eye_dist(ip + vec2<i32>(w, -w)), eye_dist(ip - vec2<i32>(w, -w))));
    let jump = max((far - dist) / dist, 0.7 * (dg - dist) / dist);
    var e = smoothstep(0.04, 0.12, jump) * 0.6;
    if (u.look.y > 0.0 && dist < 1e8) {
        // fold: the neighbours' offset from the tangent plane, as the sine of the angle to it
        let p = world_at(vec2<f32>(ip) + 0.5, d);
        let pr = eye_pos(ip + vec2<i32>(w, 0));
        let pl = eye_pos(ip - vec2<i32>(w, 0));
        let pd = eye_pos(ip + vec2<i32>(0, w));
        let pu = eye_pos(ip - vec2<i32>(0, w));
        var dx = pr - p;
        if (length(p - pl) < length(dx)) { dx = p - pl; }
        var dy = pd - p;
        if (length(p - pu) < length(dy)) { dy = p - pu; }
        let n = normalize(cross(dx, dy));
        // only neighbours on this surface count: a depth jump is the other cue's job
        let near = vec4<f32>(length(pr - p), length(pl - p), length(pd - p), length(pu - p));
        let lim = dist * 0.02 * f32(w);
        var fold = 0.0;
        if (near.x < lim) { fold = max(fold, abs(dot(n, pr - p)) / max(near.x, 1e-5)); }
        if (near.y < lim) { fold = max(fold, abs(dot(n, pl - p)) / max(near.y, 1e-5)); }
        if (near.z < lim) { fold = max(fold, abs(dot(n, pd - p)) / max(near.z, 1e-5)); }
        if (near.w < lim) { fold = max(fold, abs(dot(n, pu - p)) / max(near.w, 1e-5)); }
        e = max(e, smoothstep(0.30, 0.65, fold) * 0.5 * u.look.y);
    }
    // fx.y = 2: also the element and plane of the pre-pass (touching elements, exact folds)
    if (u.fx.y > 1.5) { e = max(e, id_edge(ip, w, dist)); }
    let ink = mix(vec3<f32>(0.16, 0.17, 0.20), vec3<f32>(0.03, 0.035, 0.045), u.params.x);
    return vec4<f32>(mix(c.rgb, ink, e), c.a);
}

// Bloom chain of the accumulation path (dual filter, Bjorge 2015): each step halves the size
// with five bilinear taps over 4 x 4 source texels, then the levels are added back up with a
// tent of eight taps. No threshold: every pixel spreads a little, so only light far above white
// shows a glow. Premultiplied colour, so the glow also reaches past the model's silhouette.
fn bloom_at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(frame_tex, frame_smp, uv, 0.0);
}

// First step from the 32-bit mean (not filterable): a 4 x 4 tent of texel loads. No Karis
// weights: the samples of a still view already steady a glint, and they would swallow its glow.
@fragment
fn fs_bloom_down0(i: FOut) -> @location(0) vec4<f32> {
    let last = vec2<i32>(textureDimensions(frame_tex)) - vec2<i32>(1);
    let o = vec2<i32>(i.clip.xy) * 2;
    var tent = array<f32, 4>(1.0, 3.0, 3.0, 1.0);
    var sum = vec4<f32>(0.0);
    var wsum = 0.0;
    for (var y = 0; y < 4; y = y + 1) {
        for (var x = 0; x < 4; x = x + 1) {
            let c = textureLoad(frame_tex, clamp(o + vec2<i32>(x - 1, y - 1), vec2<i32>(0), last), 0);
            let w = tent[x] * tent[y];
            sum = sum + c * w;
            wsum = wsum + w;
        }
    }
    return sum / wsum;
}

@fragment
fn fs_bloom_down(i: FOut) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(frame_tex));
    let uv = i.uv;
    return (4.0 * bloom_at(uv) + bloom_at(uv - t) + bloom_at(uv + t)
          + bloom_at(uv + vec2<f32>(t.x, -t.y)) + bloom_at(uv + vec2<f32>(-t.x, t.y))) / 8.0;
}

@fragment
fn fs_bloom_up(i: FOut) -> @location(0) vec4<f32> {
    let h = 0.5 / vec2<f32>(textureDimensions(frame_tex));
    var s = bloom_at(i.uv + vec2<f32>(-2.0 * h.x, 0.0)) + bloom_at(i.uv + vec2<f32>(2.0 * h.x, 0.0))
          + bloom_at(i.uv + vec2<f32>(0.0, -2.0 * h.y)) + bloom_at(i.uv + vec2<f32>(0.0, 2.0 * h.y));
    s = s + 2.0 * (bloom_at(i.uv + h) + bloom_at(i.uv - h)
          + bloom_at(i.uv + vec2<f32>(h.x, -h.y)) + bloom_at(i.uv + vec2<f32>(-h.x, h.y)));
    return s / 12.0;
}

// Frame output of the accumulation path: the mean of the samples with a share of its bloom,
// the tone curve (realistic faces wrote linear light), the sky behind the model when painted.
@fragment
fn fs_present(i: FOut) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(frame_tex));
    let ip = clamp(vec2<i32>(i.uv * vec2<f32>(dim)), vec2<i32>(0), dim - vec2<i32>(1));
    var c = textureLoad(frame_tex, ip, 0);
    if (u.post.y > 0.0) {
        // the levels add up to their count: tone.z normalises
        let b = textureSampleLevel(aux_tex, frame_smp, i.uv, 0.0) * u.tone.z;
        // light only: spreading the coverage would thin the model's edges and the ground's shadow
        c = vec4<f32>(mix(c.rgb, b.rgb, u.post.y), c.a);
    }
    let flags = u32(u.post.x + 0.5);
    if ((flags & 1u) != 0u) {
        // covered pixels take the curve on their own colour (the hue of a half-covered edge
        // stays); glow over the background is light added, curved as it is
        let a = clamp(c.a, 0.0, 1.0);
        let own = tone_out(c.rgb / max(a, 1e-3), i.uv) * a;
        c = vec4<f32>(mix(tone_out(c.rgb, i.uv), own, a), c.a);
    }
    if ((flags & 2u) != 0u && c.a < 1.0) {
        let ndc = vec2<f32>(i.uv.x * 2.0 - 1.0, 1.0 - i.uv.y * 2.0);
        let p0 = u.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
        let p1 = u.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
        let o = p0.xyz / p0.w;
        let d = normalize(p1.xyz / p1.w - o);
        // the sky with the sun's disc above the horizon, the open ground below it
        let sky = tone_out(sky_env(o, d, true) * u.tone.x, i.uv);
        return vec4<f32>(c.rgb + sky * (1.0 - clamp(c.a, 0.0, 1.0)), 1.0);
    }
    return c;
}
