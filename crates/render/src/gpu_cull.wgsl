// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Placement culling on the GPU, two passes per frame:
// early - what was visible last frame and is inside the frustum (drawn first, builds the depth);
// late  - everything inside the frustum and not behind that depth, minus what early drew.
// The tests mirror `gpu_cull.rs` (`box_outside`, `screen_rect`, `HizPyramid::occluded`).

struct Frame {
    vp: mat4x4<f32>,
    planes: array<vec4<f32>, 6>,
    // pyramid width, height, level count, occlusion on (1) / off (0)
    size: vec4<f32>,
};

struct Group {
    // instance count, draw segments, unused, unused
    n: vec4<u32>,
    // the mesh box in the row's own space (compressed coordinates), padded by one step
    qmin: vec4<f32>,
    qmax: vec4<f32>,
};

@group(0) @binding(0) var<uniform> fr: Frame;
@group(0) @binding(1) var hiz: texture_2d<f32>;

@group(1) @binding(0) var<uniform> g: Group;
@group(1) @binding(1) var<storage, read> src: array<mat4x4<f32>>;
@group(1) @binding(2) var<storage, read_write> out_e: array<mat4x4<f32>>;
@group(1) @binding(3) var<storage, read_write> out_l: array<mat4x4<f32>>;
@group(1) @binding(4) var<storage, read_write> vis: array<u32>;
@group(1) @binding(5) var<storage, read_write> cnt: array<atomic<u32>, 2>;
// DrawIndexedIndirect records, 5 words each: early segments, then late segments
@group(1) @binding(6) var<storage, read_write> args: array<u32>;

struct Box {
    c: vec3<f32>,
    e: vec3<f32>,
};

// exact world box of the row-space box: centre moved, extent through |axes|
fn world_box(m: mat4x4<f32>) -> Box {
    let a = m[0].xyz;
    let b = m[1].xyz;
    let c = m[2].xyz;
    let qc = (g.qmin.xyz + g.qmax.xyz) * 0.5;
    let qe = (g.qmax.xyz - g.qmin.xyz) * 0.5;
    var o: Box;
    o.c = a * qc.x + b * qc.y + c * qc.z + m[3].xyz;
    o.e = abs(a) * qe.x + abs(b) * qe.y + abs(c) * qe.z;
    return o;
}

fn outside(bx: Box) -> bool {
    for (var k = 0u; k < 6u; k += 1u) {
        let p = fr.planes[k];
        // rounding of the terms that cancel, as `PLANE_SLACK`
        let slack = 8.0e-7 * (dot(abs(p.xyz), abs(bx.c)) + abs(p.w));
        if (dot(p.xyz, bx.c) + p.w + dot(abs(p.xyz), bx.e) < -slack) {
            return true;
        }
    }
    return false;
}

fn occluded(bx: Box) -> bool {
    if (fr.size.w < 0.5) {
        return false;
    }
    var lo = vec2<f32>(1e30);
    var hi = vec2<f32>(-1e30);
    var zmax = 0.0;
    for (var k = 0u; k < 8u; k += 1u) {
        let s = vec3<f32>(f32(k & 1u), f32((k >> 1u) & 1u), f32((k >> 2u) & 1u)) * 2.0 - 1.0;
        let c = fr.vp * vec4<f32>(bx.c + bx.e * s, 1.0);
        // crosses the eye plane: the screen rectangle is unbounded
        if (c.w <= 1e-5) {
            return false;
        }
        let n = c.xyz / c.w;
        lo = min(lo, n.xy);
        hi = max(hi, n.xy);
        zmax = max(zmax, n.z);
    }
    let w = fr.size.x;
    let h = fr.size.y;
    // one pixel of margin: sub-pixel jitter of accumulated frames and rasterisation rules
    let x0 = clamp((lo.x * 0.5 + 0.5) * w - 1.0, 0.0, w);
    let x1 = clamp((hi.x * 0.5 + 0.5) * w + 1.0, 0.0, w);
    let y0 = clamp((0.5 - hi.y * 0.5) * h - 1.0, 0.0, h);
    let y1 = clamp((0.5 - lo.y * 0.5) * h + 1.0, 0.0, h);
    if (x1 <= x0 || y1 <= y0) {
        return false;
    }
    let ix0 = u32(floor(x0));
    let iy0 = u32(floor(y0));
    let ix1 = min(u32(ceil(x1)), u32(w)) - 1u;
    let iy1 = min(u32(ceil(y1)), u32(h)) - 1u;
    let levels = u32(fr.size.z);
    var l = 0u;
    while (l + 1u < levels && ((ix1 >> l) - (ix0 >> l) > 1u || (iy1 >> l) - (iy0 >> l) > 1u)) {
        l += 1u;
    }
    let dim = textureDimensions(hiz, l) - vec2<u32>(1u);
    var deep = 1.0;
    for (var y = iy0 >> l; y <= (iy1 >> l); y += 1u) {
        for (var x = ix0 >> l; x <= (ix1 >> l); x += 1u) {
            deep = min(deep, textureLoad(hiz, min(vec2<u32>(x, y), dim), i32(l)).x);
        }
    }
    // reverse depth: the box's nearest point is behind the farthest occluder of the area
    // the slack of `DEPTH_SLACK`: faces in one plane must not hide each other
    return zmax * (1.0 + 1.0e-4) + 1.0e-7 < deep;
}

@compute @workgroup_size(1)
fn reset() {
    atomicStore(&cnt[0], 0u);
    atomicStore(&cnt[1], 0u);
}

@compute @workgroup_size(64)
fn early(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.n.x || vis[i] == 0u) {
        return;
    }
    let m = src[i];
    if (outside(world_box(m))) {
        return;
    }
    out_e[atomicAdd(&cnt[0], 1u)] = m;
}

@compute @workgroup_size(1)
fn args_early() {
    let c = atomicLoad(&cnt[0]);
    for (var s = 0u; s < g.n.y; s += 1u) {
        args[s * 5u + 1u] = c;
    }
}

@compute @workgroup_size(64)
fn late(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= g.n.x) {
        return;
    }
    let m = src[i];
    let bx = world_box(m);
    let seen = !outside(bx) && !occluded(bx);
    if (seen && vis[i] == 0u) {
        out_l[atomicAdd(&cnt[1], 1u)] = m;
    }
    vis[i] = select(0u, 1u, seen);
}

@compute @workgroup_size(1)
fn args_late() {
    let c = atomicLoad(&cnt[1]);
    for (var s = 0u; s < g.n.y; s += 1u) {
        args[(g.n.y + s) * 5u + 1u] = c;
    }
}
