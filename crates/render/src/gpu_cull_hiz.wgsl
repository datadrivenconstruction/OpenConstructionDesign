// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// depth pyramid: level 0 is the depth itself, each next level keeps the farthest (smallest) of
// its 2x2 children. The texture is a power of two each way and repeats the depth's edge past the
// picture, so a parent always covers all its children
@group(0) @binding(0) var depth_in: texture_depth_2d;
@group(0) @binding(1) var lvl_in: texture_2d<f32>;
@group(0) @binding(2) var lvl_out: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn hiz_copy(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = textureDimensions(lvl_out);
    if (id.x >= d.x || id.y >= d.y) {
        return;
    }
    let at = min(id.xy, textureDimensions(depth_in) - vec2<u32>(1u));
    textureStore(lvl_out, id.xy, vec4<f32>(textureLoad(depth_in, at, 0), 0.0, 0.0, 1.0));
}

// a multisampled depth: per pixel the sample farthest from the eye (smallest, reversed depth), so
// what covers only some samples of a pixel is never behind it
@group(0) @binding(3) var depth_ms: texture_depth_multisampled_2d;

@compute @workgroup_size(8, 8)
fn hiz_copy_ms(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = textureDimensions(lvl_out);
    if (id.x >= d.x || id.y >= d.y) {
        return;
    }
    let at = min(id.xy, textureDimensions(depth_ms) - vec2<u32>(1u));
    var deep = 1.0;
    for (var s = 0; s < i32(textureNumSamples(depth_ms)); s += 1) {
        deep = min(deep, textureLoad(depth_ms, at, s));
    }
    textureStore(lvl_out, id.xy, vec4<f32>(deep, 0.0, 0.0, 1.0));
}

@compute @workgroup_size(8, 8)
fn hiz_down(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = textureDimensions(lvl_out);
    if (id.x >= d.x || id.y >= d.y) {
        return;
    }
    let last = textureDimensions(lvl_in) - vec2<u32>(1u);
    var deep = 1.0;
    for (var y = 0u; y < 2u; y += 1u) {
        for (var x = 0u; x < 2u; x += 1u) {
            deep = min(deep, textureLoad(lvl_in, min(id.xy * 2u + vec2<u32>(x, y), last), 0).x);
        }
    }
    textureStore(lvl_out, id.xy, vec4<f32>(deep, 0.0, 0.0, 1.0));
}
