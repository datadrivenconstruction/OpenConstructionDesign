# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""patch main|join TREE: run-time switches of the probe; shaders TREE OUT: one mesh.wgsl per variant."""
import re, struct, sys, zlib, os

def sub(s, old, new, count=1):
    assert s.count(old) == count, (s.count(old), old[:70])
    return s.replace(old, new)

def edit(path, pairs):
    s = open(path, encoding="utf-8", newline="").read().replace("\r\n", "\n")
    for p in pairs:
        s = sub(s, *p)
    open(path, "w", encoding="utf-8", newline="\n").write(s)

def fn(s, name, new):
    """Replaces one top-level function, attributes kept."""
    a = s.index("\nfn %s(" % name) + 1
    return s[:a] + new.strip("\n") + s[s.index("\n}\n", a) + 2:]

def patch(kind, t):
    r = t + "/crates/render/src/"
    if os.path.exists(r + "line_gate.rs"):
        edit(r + "line_gate.rs", [("    #[cfg(not(test))]\n    false\n", '    #[cfg(not(test))]\n    {\n        let off = std::env::var_os("PROBE_NO_GATE").is_some();\n        static SAY: std::sync::Once = std::sync::Once::new();\n        SAY.call_once(|| println!("SWITCH early exit pass: {}", if off { "OFF" } else { "ON" }));\n        off\n    }\n')])
    if kind == "main":
        edit(r + "renderer.rs", [
            ('module("ddc-mesh", include_str!("mesh.wgsl"))', 'module("ddc-mesh", &probe_mesh())'),
            ('                include_str!("mesh.wgsl"),\n                include_str!("realistic.wgsl")', '                probe_mesh(),\n                include_str!("realistic.wgsl")'),
            ("if self.cpu && !all {", 'if self.cpu && !all && std::env::var_os("PROBE_ALL").is_none() {'),
        ])
        with open(r + "renderer.rs", "a", encoding="utf-8", newline="\n") as f:
            f.write('\n#[cfg(feature = "gpu")]\nfn probe_mesh() -> String {\n    std::env::var("PROBE_MESH").map_or_else(|_| include_str!("mesh.wgsl").into(), |p| std::fs::read_to_string(p).unwrap())\n}\n')
        return
    edit(r + "synth.rs", [("    renderer.set_fx(fx);\n    let setup_ms", '    renderer.set_fx(fx);\n    if std::env::var_os("PROBE_CULL").is_some() {\n        renderer.set_placement_cull(&rig.device, Some(wgpu::DownlevelFlags::all()));\n    }\n    let setup_ms')])
    edit(r + "chunks.rs", [
        ("let (i, f, _) = l.tri.indirect();", "let (i, f, s) = l.tri.indirect();"),
        ("gc.draw(pass, c.key, x, i, f,", "gc.draw(pass, c.key, x, 0..s.len(), i, f,"),
        ("let (.., segs) = l.tri.indirect();", "let (.., mut segs) = l.tri.indirect();\n                segs.extend(l.lines.indirect().2);"),
        ("""                    pass.set_vertex_buffer(1, b.slice(..));
                    n += l.lines.draw(pass, 0..*k);
""", """                    if let (Placed::Gpu, Some(gc), true) = (d.placed, &self.cull_gpu, std::env::var_os("PROBE_EDGE_LISTS").is_some()) {
                        let (i, f, s) = l.lines.indirect();
                        let at = l.tri.indirect().2.len();
                        let lists = [List::Early, List::Late];
                        let drawn: Option<u32> = lists.iter().map(|&x| gc.draw(pass, c.key, x, at..at + s.len(), i, f, |p, k| l.lines.bind_segment(p, k))).sum();
                        if let Some(d) = drawn {
                            n += d;
                            continue;
                        }
                    }
                    pass.set_vertex_buffer(1, b.slice(..));
                    n += l.lines.draw(pass, 0..*k);
"""),
    ])
    edit(r + "gpu_cull.rs", [
        ("            list: List,\n            index: &wgpu::Buffer,", "            list: List,\n            part: std::ops::Range<usize>,\n            index: &wgpu::Buffer,"),
        ("filter(|g| g.used == self.frame)?;\n            let segs", "filter(|g| g.used == self.frame && part.end <= g.segs.len())?;\n            let segs"),
        ("            for k in 0..segs {\n                bind(pass, k as usize);\n                pass.draw_indexed_indirect(&g.args, at + k * ARG_BYTES);\n            }\n            Some(segs as u32)",
         "            for (k, s) in part.clone().enumerate() {\n                bind(pass, k);\n                pass.draw_indexed_indirect(&g.args, at + s as u64 * ARG_BYTES);\n            }\n            Some(part.len() as u32)"),
    ])

PX = "    let px = max(length(dpdx(i.world)), length(dpdy(i.world)));\n"
INK = "    if (line_depth(i, px) <= 0.0) { discard; }\n"

def shaders(t, out):
    src = open(t + "/crates/render/src/mesh.wgsl", encoding="utf-8", newline="").read().replace("\r\n", "\n")
    v = {"base": src}
    v["nodepth"] = fn(src, "fs_line", "fn fs_line(i: VOut) -> @location(0) vec4<f32> {\n" + PX + "    let c = line_ink(i);\n" + INK + "    return c;\n}")
    v["noreads"] = fn(src, "fs_line", "fn fs_line(i: VOut) -> LineOut {\n    var o: LineOut;\n    o.color = line_ink(i);\n    o.depth = min(i.clip.z * 1.00001, 1.0);\n    return o;\n}")
    v["neither"] = fn(src, "fs_line", "fn fs_line(i: VOut) -> @location(0) vec4<f32> {\n    return line_ink(i);\n}")
    v["nothing"] = fn(src, "fs_line", "fn fs_line(i: VOut) -> @location(0) vec4<f32> {\n    return vec4<f32>(0.0, 0.0, 0.0, 0.5);\n}")
    v["flatseen"] = fn(src, "fs_seen", "fn fs_seen(i: VOut) -> @location(0) vec4<u32> {\n    cut_away(i, length(dpdx(i.world)) + length(dpdy(i.world)), dpdx(i.uv), dpdy(i.uv));\n    return vec4<u32>(i.elem, bitcast<u32>(4.0), 0u, 0u);\n}")
    v["oldsun"] = fn(src, "sun_map", """fn sun_map(p: vec3<f32>, n: vec3<f32>, own: f32) -> f32 {
    let tm = shadow_texel_m();
    let c = lvp * vec4<f32>(p + n * (tm * 0.7), 1.0);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z < 0.0) { return 1.0; }
    let row2 = vec3<f32>(lvp[0].z, lvp[1].z, lvp[2].z);
    let ndl = clamp(dot(n, normalize(-u.light_dir.xyz)), 0.05, 1.0);
    let slope = clamp(sqrt(1.0 - ndl * ndl) / ndl, 0.0, 3.0);
    let z = c.z + (0.5 + slope) * tm * length(row2);
    return sun_soft(uv, z, vec2<f32>(0.0), tm, length(row2));
}""")
    v["repair"] = repair(src)
    os.makedirs(out, exist_ok=True)
    for k, s in v.items():
        open("%s/%s.wgsl" % (out, k), "w", encoding="utf-8", newline="\n").write(s)

def repair(src):
    s = sub(src, """    var lo = 2.0;
    var hi = 0.0;
    var under = false;
    let tol = 1e-4 + 1e-6 * max(max(abs(i.world.x), abs(i.world.y)), abs(i.world.z));
    for (var k = 0; k < 9; k = k + 1) {
        let q = clamp(ip + vec2<i32>(k % 3 - 1, k / 3 - 1), vec2<i32>(0), last);
        let sq = textureLoad(id_tex, q, 0);
        let e = sq.x;
        let dq = textureLoad(depth_tex, q, 0).x;
        if (e == i.elem) {
            lo = min(lo, dq);
            hi = max(hi, dq);
        } else if (e != GROUND_ID) {
            under = under || behind_plane(sq, i.world, tol, px);
        }
    }
    let at = clamp(ip, vec2<i32>(0), last);
    let d = textureLoad(depth_tex, at, 0).x;
    let id = textureLoad(id_tex, at, 0).x;
""", """    let tol = 1e-4 + 1e-6 * max(max(abs(i.world.x), abs(i.world.y)), abs(i.world.z));
    // the pixel itself first: most hidden lines lie under the face seen there, and then no
    // neighbour has to be asked for its plane
    let at = clamp(ip, vec2<i32>(0), last);
    let seen = textureLoad(id_tex, at, 0);
    let d = textureLoad(depth_tex, at, 0).x;
    let id = seen.x;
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
""")
    s = sub(s, "    let seen = textureLoad(id_tex, at, 0);\n    let o = bitcast", "    let o = bitcast")
    s = sub(s, "    o.color = line_ink(i);\n    o.depth = line_depth(i, px);\n", "    let px_m = length(dpdx(i.world)) + length(dpdy(i.world));\n    o.depth = line_depth(i, px);\n")
    s = sub(s, "    if (o.depth <= 0.0) { discard; }\n    return o;", "    if (o.depth <= 0.0) { discard; } else { o.color = line_ink_at(i, px_m); }\n    return o;")
    s = sub(s, "fn line_ink(i: VOut) -> vec4<f32> {", "fn line_ink(i: VOut) -> vec4<f32> {\n    return line_ink_at(i, length(dpdx(i.world)) + length(dpdy(i.world)));\n}\n\nfn line_ink_at(i: VOut, px_m: f32) -> vec4<f32> {")
    a = s.index("fn line_ink_at(")
    return s[:a] + sub(s[a:], "        let px_m = length(dpdx(i.world)) + length(dpdy(i.world));\n", "")

def ppm(p):
    b = open(p, "rb").read()
    h, d = b.split(b"\n", 1)
    _, w, hh, _ = h.split()
    return int(w), int(hh), d

def png(p, w, h, d):
    raw = b"".join(b"\0" + d[y * w * 3:(y + 1) * w * 3] for y in range(h))
    ch = lambda t, x: struct.pack(">I", len(x)) + t + x + struct.pack(">I", zlib.crc32(t + x))
    open(p, "wb").write(b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw, 9)) + ch(b"IEND", b""))

def zoom(a, b, out):
    """main | repaired | difference, eight times enlarged about the moved pixels."""
    os.makedirs(out, exist_ok=True)
    for f in sorted(os.listdir(a)):
        w, h, x = ppm(a + "/" + f)
        _, _, y = ppm(b + "/" + f)
        hit = [k // 3 for k in range(0, len(x), 3) if x[k:k + 3] != y[k:k + 3]] if x != y else []
        seen = []
        for k in hit:
            cx, cy = min(max(k % w, 24), w - 24), min(max(k // w, 16), h - 16)
            if len(seen) == 6 or any(abs(cx - p) < 40 and abs(cy - q) < 26 for p, q in seen):
                continue
            seen.append((cx, cy))
            rows = bytearray()
            for v in range(cy - 16, cy + 16):
                line = bytearray()
                for s in (x, y, None):
                    for u in range(cx - 24, cx + 24):
                        i = (v * w + u) * 3
                        c = s[i:i + 3] if s else bytes(min(255, 4 * abs(p - q)) for p, q in zip(x[i:i + 3], y[i:i + 3]))
                        line += bytes(c) * 8
                    line += bytes([255, 0, 0]) * 4
                rows += bytes(line) * 8
            png("%s/%s_%d_%d.png" % (out, f[:-4], cx, cy), (48 * 8 + 4) * 3, 32 * 8, bytes(rows))

def compare(a, b, out):
    os.makedirs(out, exist_ok=True)
    for f in sorted(os.listdir(a)):
        w, h, x = ppm(a + "/" + f)
        _, _, y = ppm(b + "/" + f)
        diffs = [abs(p - q) for p, q in zip(x, y)] if x != y else [0]
        px = sum(1 for k in range(0, len(diffs), 3) if any(diffs[k:k + 3]))
        print("PICTURE %s: %d pixels differ, largest step %d" % (f[:-4], px, max(diffs)))
        png("%s/%s_before.png" % (out, f[:-4]), w, h, x)
        png("%s/%s_after.png" % (out, f[:-4]), w, h, y)

if __name__ == "__main__":
    {"patch": patch, "shaders": shaders, "compare": compare, "zoom": zoom}[sys.argv[1]](*sys.argv[2:])
