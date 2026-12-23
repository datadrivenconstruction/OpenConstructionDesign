// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Weighted-blended OIT, last step: the mean pane colour over the frame with the coverage of all
// panes as alpha (source-over blend). Standalone module: texel loads only.
@group(0) @binding(0) var accum_tex: texture_2d<f32>;
@group(0) @binding(1) var reveal_tex: texture_2d<f32>;

@vertex
fn vs_oit(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
}

@fragment
fn fs_oit_resolve(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let q = vec2<i32>(p.xy);
    let rev = textureLoad(reveal_tex, q, 0).x;
    let acc = textureLoad(accum_tex, q, 0);
    // no pane here: alpha 0 leaves the frame as it is
    if (rev >= 0.999 || !(acc.a > 1e-5)) { return vec4<f32>(0.0); }
    // a sum past half-float range has lost its colour: a neutral pane, never a vanished one
    if (!(acc.a < 65000.0)) { return vec4<f32>(0.35, 0.45, 0.55, 1.0 - rev); }
    return vec4<f32>(acc.rgb / acc.a, 1.0 - rev);
}
