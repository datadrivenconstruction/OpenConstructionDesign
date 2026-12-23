// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Lines of a section cut: one screen-space quad per segment, square ends so corners have no gap.
// Appended to common.wgsl (uniforms `u`, `clipped`, `vertex_hidden`, `is_selected`).

struct CutOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) alpha: f32,
    @location(2) @interpolate(flat) elem: u32,
};

fn cut_screen(c: vec4<f32>) -> vec2<f32> {
    return c.xy / c.w * u.view.xy * 0.5;
}

@vertex
fn vs_cut(
    @builtin(vertex_index) vi: u32,
    @location(0) a: vec3<f32>,
    @location(1) width: f32,
    @location(2) b: vec3<f32>,
    @location(3) shift: vec3<f32>,
    @location(4) elem: u32,
    @location(5) tag: u32,
) -> CutOut {
    var o: CutOut;
    o.elem = elem;
    var corner = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let k = corner[vi % 6u];
    // a hair towards the eye: the line lies on its own fill
    let near = 1e-4;
    var ca = u.view_proj * vec4<f32>(a + (u.eye.xyz - a) * 0.001, 1.0);
    var cb = u.view_proj * vec4<f32>(b + (u.eye.xyz - b) * 0.001, 1.0);
    if (vertex_hidden(tag) || (ca.w < near && cb.w < near)) {
        o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return o;
    }
    if (ca.w < near) { ca = mix(ca, cb, (near - ca.w) / (cb.w - ca.w)); }
    if (cb.w < near) { cb = mix(cb, ca, (near - cb.w) / (ca.w - cb.w)); }
    var d = cut_screen(cb) - cut_screen(ca);
    let len = length(d);
    if (len > 1e-6) { d = d / len; } else { d = vec2<f32>(1.0, 0.0); }
    let across = vec2<f32>(-d.y, d.x);
    // at least 2.8 px for a strong line: under 4x MSAA it then fills two whole pixels wherever it falls
    let px = max(width * clamp(u.view.y / 450.0, 2.8, 8.0), 1.0);
    let at_b = k.x > 0.5;
    var c = ca;
    var w = a;
    var along = -1.0;
    if (at_b) {
        c = cb;
        w = b;
        along = 1.0;
    }
    let off = (across * k.y + d * along) * px * 0.5;
    o.pos = vec4<f32>(c.xy + off / (u.view.xy * 0.5) * c.w, c.z, c.w);
    o.world = w;
    o.alpha = 1.0;
    if (any(shift != vec3<f32>(0.0))) {
        // hatch: gone before the lines come closer than a few pixels, so it never flickers
        let beside = u.view_proj * vec4<f32>(w + shift, 1.0);
        let gap = abs(dot(cut_screen(beside) - cut_screen(u.view_proj * vec4<f32>(w, 1.0)), across));
        o.alpha = 0.6 * smoothstep(3.0, 6.0, gap);
    }
    return o;
}

@fragment
fn fs_cut(i: CutOut) -> @location(0) vec4<f32> {
    if (i.alpha < 0.01 || clipped(i.world)) { discard; }
    if (is_selected(i.elem)) { return vec4<f32>(u.accent.xyz, i.alpha); }
    if (is_hovered(i.elem)) { return vec4<f32>(u.hover.xyz, i.alpha); }
    return vec4<f32>(0.012, 0.014, 0.018, i.alpha);
}
