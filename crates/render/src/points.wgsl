// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Point cloud splats: one screen-aligned square per instance, fixed size in pixels.
// Appended to common.wgsl (uniforms `u`, `clipped`).

struct PtOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_points(@builtin(vertex_index) vi: u32, @location(0) p: vec4<f32>, @location(1) rgb: vec4<f32>) -> PtOut {
    var o: PtOut;
    o.color = pow(rgb.rgb, vec3<f32>(2.2));
    if (clipped(p.xyz)) {
        // outside the section box: a degenerate square off screen
        o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    var corner = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = u.view_proj * vec4<f32>(p.xyz, 1.0);
    // p.w: point size in pixels
    let half_px = p.w * 0.5;
    let off = corner[vi % 6u] * half_px * 2.0 / max(u.view.xy, vec2<f32>(1.0));
    o.pos = vec4<f32>(c.xy + off * c.w, c.z, c.w);
    return o;
}

@fragment
fn fs_points(i: PtOut) -> @location(0) vec4<f32> {
    return vec4<f32>(i.color, 1.0);
}
