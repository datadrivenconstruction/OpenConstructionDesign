// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// How far back an edge line can still show at each pixel (`fs_line` of mesh.wgsl leaves behind it).

@group(0) @binding(0) var depth_tex: texture_2d<f32>;
// as `id_tex` of mesh.wgsl: x is the element (the last two numbers: ground, nothing), y is the first plane coordinate, 4 for a pixel without a face
@group(0) @binding(1) var id_tex: texture_2d<u32>;

@vertex
fn vs_gate(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32((i << 1u) & 2u) * 2.0 - 1.0, 1.0 - f32(i & 2u) * 2.0, 0.0, 1.0);
}

// `line_depth` lifts a line over the faces seen within a pixel of it, by no more than twice their
// spread in depth. What lies farther back than that, and under the face seen here, is hidden.
@fragment
fn fs_gate(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {
    let ip = vec2<i32>(at.xy);
    // no face here to lie behind
    if (!(abs(bitcast<f32>(textureLoad(id_tex, ip, 0).y)) <= 1.0)) { return 0.0; }
    let last = vec2<i32>(textureDimensions(depth_tex)) - vec2<i32>(1);
    var lo = 2.0;
    var hi = 0.0;
    for (var k = 0; k < 9; k = k + 1) {
        let q = clamp(ip + vec2<i32>(k % 3 - 1, k / 3 - 1), vec2<i32>(0), last);
        // the ground is in the pre-pass only and never covers a line: open like the sky
        if (textureLoad(id_tex, q, 0).x >= 0xFFFFFFFEu) { return 0.0; }
        let d = textureLoad(depth_tex, q, 0).x;
        lo = min(lo, d);
        hi = max(hi, d);
    }
    return max((2.0 * lo - hi) * 0.998, 0.0);
}
