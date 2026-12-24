
struct LineV {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) elem: u32,
    @location(2) @interpolate(flat) tag: u32,
    @location(3) @interpolate(flat) start: vec3<f32>,
};

@vertex
fn vs_line_slim(v: VIn) -> LineV {
    let o = xform(v);
    return LineV(vec4<f32>(o.clip.xy, o.clip.z * LINE_LIFT, o.clip.w), o.world, o.elem, o.tag, o.start);
}

@fragment
fn fs_line_slim(l: LineV) -> @location(0) vec4<f32> {
    var i: VOut;
    i.clip = l.clip;
    i.world = l.world;
    i.elem = l.elem;
    i.tag = l.tag;
    i.start = l.start;
    return fs_line_soft_body(i);
}
