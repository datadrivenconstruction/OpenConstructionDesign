// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How the dragged shape and its labels are drawn: shaded faces with the visible edges, and
//! labels set outside the body so that none covers another or an arrow.

use ddc_geom::component::Built;
use ddc_geom::{v3, V3};
use egui::{Color32, Pos2, Rect, Stroke, Vec2};

use crate::dim_drag::Project;

pub type Edges = Vec<(V3, V3)>;

/// Edges where the faces turn by more than about 25 degrees.
pub fn edges(b: &Built) -> Edges {
    let mut m = b.mesh.clone();
    let mut at = std::collections::HashMap::new();
    for t in &mut m.triangles {
        for i in t.iter_mut() {
            let p = b.mesh.positions[*i as usize];
            *i = *at.entry([p.x, p.y, p.z].map(|v| (v * 1e6).round() as i64)).or_insert(*i);
        }
    }
    ddc_geom::poly::feature_edges(&m, 0.9)
}

/// Depth of the nearest face at each point of a grid over the shape.
struct Depth {
    min: Pos2,
    /// Screen points to one cell: a wide view is sampled coarser, not cut.
    cell: f32,
    w: usize,
    h: usize,
    z: Vec<f32>,
}

impl Depth {
    fn new(area: Rect, tris: &[([Pos2; 3], [f32; 3], f64)]) -> Depth {
        let cell = (area.width().max(area.height()) / 1024.0).max(1.0);
        let (w, h) = ((area.width().max(0.0) / cell) as usize + 1, (area.height().max(0.0) / cell) as usize + 1);
        let mut d = Depth { min: area.min, cell, w, h, z: vec![f32::INFINITY; w * h] };
        for (p, z, _) in tris {
            let den = (p[1].y - p[2].y) * (p[0].x - p[2].x) + (p[2].x - p[1].x) * (p[0].y - p[2].y);
            if den.abs() < 1e-6 {
                continue;
            }
            let xs = p.map(|q| (q.x - d.min.x) / cell);
            let ys = p.map(|q| (q.y - d.min.y) / cell);
            let (x0, x1) = (xs[0].min(xs[1]).min(xs[2]).max(0.0) as usize, xs[0].max(xs[1]).max(xs[2]).max(0.0) as usize);
            let (y0, y1) = (ys[0].min(ys[1]).min(ys[2]).max(0.0) as usize, ys[0].max(ys[1]).max(ys[2]).max(0.0) as usize);
            for y in y0..=y1.min(h - 1) {
                for x in x0..=x1.min(w - 1) {
                    let q = d.min + Vec2::new(x as f32, y as f32) * cell;
                    let a = ((p[1].y - p[2].y) * (q.x - p[2].x) + (p[2].x - p[1].x) * (q.y - p[2].y)) / den;
                    let b = ((p[2].y - p[0].y) * (q.x - p[2].x) + (p[0].x - p[2].x) * (q.y - p[2].y)) / den;
                    let c = 1.0 - a - b;
                    if a >= -1e-3 && b >= -1e-3 && c >= -1e-3 {
                        let v = a * z[0] + b * z[1] + c * z[2];
                        let cell = &mut d.z[y * w + x];
                        *cell = cell.min(v);
                    }
                }
            }
        }
        d
    }

    /// Whether a point at depth `z` is not behind the faces around it.
    fn seen(&self, p: Pos2, z: f32, eps: f32) -> bool {
        let (x, y) = (((p.x - self.min.x) / self.cell).round() as isize, ((p.y - self.min.y) / self.cell).round() as isize);
        // an edge lies on the rim of its faces: any neighbour that is not nearer shows it
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (x, y) = (x + dx, y + dy);
                x < 0 || y < 0 || x >= self.w as isize || y >= self.h as isize || self.z[y as usize * self.w + x as usize] >= z - eps
            })
        })
    }
}

/// The shape as shaded faces, farthest first, with its visible edges.
pub fn paint_shape(p: &egui::Painter, b: &Built, edges: &[(V3, V3)], project: &Project<'_>, base: Color32, edge: Color32) {
    let light = v3(0.4, -0.5, 0.75);
    let mut tris: Vec<([Pos2; 3], [f32; 3], f64)> = b
        .mesh
        .triangles
        .iter()
        .filter_map(|t| {
            let c = t.map(|i| b.mesh.positions[i as usize]);
            let s = [project(c[0])?, project(c[1])?, project(c[2])?];
            let (u, w) = (v3(c[1].x - c[0].x, c[1].y - c[0].y, c[1].z - c[0].z), v3(c[2].x - c[0].x, c[2].y - c[0].y, c[2].z - c[0].z));
            let n = u.cross(w);
            let shade = if n.len() < 1e-15 { 0.7 } else { 0.55 + 0.45 * n.normalized().dot(light).abs() };
            Some(([s[0].0, s[1].0, s[2].0], [s[0].1, s[1].1, s[2].1], shade.min(1.0)))
        })
        .collect();
    let mean = |z: &[f32; 3]| (z[0] + z[1] + z[2]) / 3.0;
    tris.sort_by(|a, b| mean(&b.1).total_cmp(&mean(&a.1)));
    let mut mesh = egui::Mesh::default();
    let mut area = Rect::NOTHING;
    for (pts, _, shade) in &tris {
        let c = |x: u8| (x as f64 * shade) as u8;
        let col = Color32::from_rgb(c(base.r()), c(base.g()), c(base.b()));
        let n = mesh.vertices.len() as u32;
        for q in pts {
            mesh.colored_vertex(*q, col);
            area.extend_with(*q);
        }
        mesh.add_triangle(n, n + 1, n + 2);
    }
    p.add(egui::Shape::mesh(mesh));
    if tris.is_empty() {
        return;
    }
    let seen = area.intersect(p.clip_rect());
    if !seen.is_positive() {
        return;
    }
    let depth = Depth::new(seen, &tris);
    let size = b.bbox[1] - b.bbox[0];
    let eps = (size.len() * 0.004) as f32;
    let st = Stroke::new(1.0, edge);
    for &(a, z) in edges {
        let (Some(a), Some(z)) = (project(a), project(z)) else { continue };
        let n = ((z.0 - a.0).length() / 4.0).ceil().clamp(1.0, 256.0) as usize;
        let at = |t: f32| (a.0 + (z.0 - a.0) * t, a.1 + (z.1 - a.1) * t);
        for k in 0..n {
            let (from, mid, to) = (at(k as f32 / n as f32), at((k as f32 + 0.5) / n as f32), at((k + 1) as f32 / n as f32));
            if depth.seen(mid.0, mid.1, eps) {
                p.line_segment([from.0, to.0], st);
            }
        }
    }
}

/// The edges of a shape as a thin outline: where it was before the drag.
pub fn paint_outline(p: &egui::Painter, edges: &[(V3, V3)], project: &Project<'_>, color: Color32) {
    let st = Stroke::new(1.0, color);
    for &(a, z) in edges {
        if let (Some(a), Some(z)) = (project(a), project(z)) {
            p.line_segment([a.0, z.0], st);
        }
    }
}

/// Screen box of a shape.
pub fn screen_box(b: &Built, project: &Project<'_>) -> Rect {
    let mut r = Rect::NOTHING;
    for q in b.mesh.positions.iter().filter_map(|p| project(*p)) {
        r.extend_with(q.0);
    }
    r
}

fn crosses(r: Rect, line: [Pos2; 2]) -> bool {
    let n = ((line[1] - line[0]).length() / 3.0).ceil().max(1.0) as usize;
    (0..=n).any(|k| r.contains(line[0] + (line[1] - line[0]) * (k as f32 / n as f32)))
}

fn overlap(a: Rect, b: Rect) -> f32 {
    let i = a.intersect(b);
    if i.is_positive() { i.width() * i.height() } else { 0.0 }
}

/// A place for each label, in order of importance: beyond its arrow end and outside the body,
/// clear of arrows while it can be, never on an earlier label or a grip. `at`: (end, outward,
/// size). `None`: the view has no free room for it.
pub fn place(at: &[(Pos2, Vec2, Vec2)], body: Rect, arrows: &[[Pos2; 2]], grips: &[Rect], clip: Rect) -> Vec<Option<Rect>> {
    let mut out: Vec<Option<Rect>> = vec![];
    let inside = clip.shrink(4.0);
    for &(tip, dir, size) in at {
        let dir = if dir.length_sq() > 1e-6 { dir.normalized() } else { Vec2::new(1.0, -1.0).normalized() };
        let free = |r: Rect| {
            let pad = r.expand(2.0);
            inside.expand(0.5).contains_rect(r) && !out.iter().flatten().chain(grips).any(|o| pad.intersects(*o))
        };
        let cost = |r: Rect| arrows.iter().filter(|a| crosses(r.expand(3.0), **a)).count() as f32 * 1e4 + overlap(r, body);
        let mut best: Option<(f32, Rect)> = None;
        'near: for extra in [0.0, size.y + 6.0, 2.0 * (size.y + 6.0), 4.0 * (size.y + 6.0)] {
            for turn in [0.0f32, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0, 180.0] {
                let (sn, cs) = turn.to_radians().sin_cos();
                let d = Vec2::new(dir.x * cs - dir.y * sn, dir.x * sn + dir.y * cs);
                // past the body's box
                let mut t = 0.0f32;
                while body.is_positive() && body.contains(tip + d * t) && t < 2000.0 {
                    t += 4.0;
                }
                let p = tip + d * (t + 18.0 + extra);
                let mut r = Rect::from_center_size(p + Vec2::new(d.x * size.x / 2.0, d.y * size.y / 2.0), size);
                r = r.translate(Vec2::new(
                    (inside.left() - r.left()).max(0.0) + (inside.right() - r.right()).min(0.0),
                    (inside.top() - r.top()).max(0.0) + (inside.bottom() - r.bottom()).min(0.0),
                ));
                if !free(r) {
                    continue;
                }
                let c = cost(r);
                if best.is_none_or(|b| c < b.0) {
                    best = Some((c, r));
                }
                if c == 0.0 {
                    break 'near;
                }
            }
        }
        // crowded: the free spot of the whole view that is nearest to the end
        if best.is_none() {
            let step = 6.0;
            let (nx, ny) = (((inside.width() - size.x) / step).floor(), ((inside.height() - size.y) / step).floor());
            for y in 0..=ny.max(-1.0) as i32 {
                for x in 0..=nx.max(-1.0) as i32 {
                    let r = Rect::from_min_size(inside.min + Vec2::new(x as f32, y as f32) * step, size);
                    let near = (r.clamp(tip) - tip).length();
                    if best.is_some_and(|b| near >= b.0) || !free(r) {
                        continue;
                    }
                    let c = near + cost(r);
                    if best.is_none_or(|b| c < b.0) {
                        best = Some((c, r));
                    }
                }
            }
        }
        out.push(best.map(|b| b.1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    #[test]
    fn labels_stay_off_each_other_the_body_and_the_arrows() {
        let body = Rect::from_min_max(pos2(200.0, 200.0), pos2(400.0, 400.0));
        let centre = body.center();
        let tips = [pos2(300.0, 205.0), pos2(390.0, 300.0), pos2(385.0, 290.0)];
        let arrows: Vec<[Pos2; 2]> = tips.iter().map(|t| [centre, *t]).collect();
        let at: Vec<(Pos2, Vec2, Vec2)> = tips.iter().map(|t| (*t, *t - centre, vec2(110.0, 18.0))).collect();
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0));
        let got: Vec<Rect> = place(&at, body, &arrows, &[], clip).into_iter().flatten().collect();
        for (i, r) in got.iter().enumerate() {
            assert!(!r.intersects(body), "{i} {r:?}");
            assert!(clip.contains_rect(*r));
            assert!(got.iter().skip(i + 1).all(|o| !r.intersects(*o)), "{got:?}");
            assert!(!arrows.iter().any(|a| crosses(*r, *a)));
        }
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn three_labels_and_a_note_of_a_small_body_stay_apart_from_right_to_left() {
        // mirrored: ends point left from a body at the right edge of a narrow view
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(420.0, 300.0));
        let body = Rect::from_min_max(pos2(370.0, 130.0), pos2(410.0, 170.0));
        let tips = [pos2(372.0, 150.0), pos2(380.0, 158.0), pos2(390.0, 132.0)];
        let grips: Vec<Rect> = tips.iter().map(|t| Rect::from_center_size(*t, vec2(18.0, 18.0))).collect();
        let arrows: Vec<[Pos2; 2]> = tips.iter().map(|t| [body.center(), *t]).collect();
        let mut at: Vec<(Pos2, Vec2, Vec2)> = tips.iter().map(|t| (*t, *t - body.center(), vec2(150.0, 48.0))).collect();
        at.push((tips[0], vec2(-1.0, 0.0), vec2(220.0, 34.0)));
        let got: Vec<Rect> = place(&at, body, &arrows, &grips, clip).into_iter().flatten().collect();
        assert_eq!(got.len(), 4);
        for (i, r) in got.iter().enumerate() {
            assert!(clip.contains_rect(*r), "{i} {r:?}");
            assert!(!grips.iter().any(|g| r.intersects(*g)), "{i} on a grip: {r:?}");
            assert!(got.iter().skip(i + 1).all(|o| !r.intersects(*o)), "{got:?}");
        }
    }

    #[test]
    fn with_no_free_room_nothing_is_put_on_a_grip() {
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(120.0, 60.0));
        let grips = [Rect::from_center_size(clip.center(), vec2(20.0, 20.0))];
        let got = place(&[(clip.center(), vec2(1.0, 0.0), vec2(100.0, 40.0))], Rect::NOTHING, &[], &grips, clip);
        assert_eq!(got, [None]);
    }

    /// Time per frame of the dragged shape over the heaviest families (perf run).
    #[test]
    #[ignore]
    fn family_drag_frame_time() {
        let families: [(&str, &str); 4] = [
            ("bolt set", ddc_geom::component::parts::source("BoltSet").expect("a built-in part")),
            ("endplate", include_str!("../../geom/src/component/endplate_new.ddcf")),
            ("toilet", include_str!("../../geom/src/component/toilet_new.ddcf")),
            ("golden", include_str!("../../geom/src/component/ddcf_golden.ddcf")),
        ];
        let ms = |t: web_time::Instant| t.elapsed().as_secs_f64() * 1e3;
        for (name, text) in families {
            let Some(b) = ddc_geom::component::Family::parse(text).ok().and_then(|f| {
                let types = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
                ddc_geom::component::drag::shape(&f, &types, &[], ddc_geom::component::Lod::Medium).ok()
            }) else {
                println!("FAMDRAG {name} does not build");
                continue;
            };
            let at = web_time::Instant::now();
            let e = edges(&b);
            let found = ms(at);
            let (lo, size) = (b.bbox[0], (b.bbox[1] - b.bbox[0]).len().max(0.05));
            let k = 600.0 / size;
            let project = |p: V3| Some((pos2(200.0 + ((p.x - lo.x + 0.5 * (p.y - lo.y)) * k) as f32, 700.0 - ((p.z - lo.z + 0.3 * (p.y - lo.y)) * k) as f32), (p.y - p.z) as f32));
            let ctx = egui::Context::default();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1366.0, 768.0))), ..Default::default() };
            let mut frames = vec![];
            for _ in 0..10 {
                let _ = ctx.run(input.clone(), |ctx| {
                    let p = ctx.layer_painter(egui::LayerId::background());
                    let at = web_time::Instant::now();
                    paint_shape(&p, &b, &e, &project, Color32::GRAY, Color32::BLACK);
                    frames.push(ms(at));
                });
            }
            frames.sort_by(f64::total_cmp);
            println!("FAMDRAG {name} tris={} edges={} edges_ms={found:.2} frame_ms={:.2}", b.mesh.triangles.len(), e.len(), frames[frames.len() / 2]);
        }
    }

    /// One changed value in a parametric family with the kept cuts warm, from the value to the
    /// drawn picture (perf run). The picture waits for the arrows, as after a value is written.
    #[test]
    #[ignore]
    fn family_value_change_time() {
        use ddc_geom::component::{drag, parts, Family, Kind, Lod};
        let own = [
            ("golden", include_str!("../../geom/src/component/ddcf_golden.ddcf")),
            ("endplate", include_str!("../../geom/src/component/endplate_new.ddcf")),
            ("toilet", include_str!("../../geom/src/component/toilet_new.ddcf")),
            ("answer_4", include_str!("../../geom/src/component/repair_data/answer_4.ddcf")),
        ];
        let ms = |t: web_time::Instant| t.elapsed().as_secs_f64() * 1e3;
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1366.0, 768.0))), ..Default::default() };
        let draw = |b: &Built, e: &[(V3, V3)]| {
            let (lo, size) = (b.bbox[0], (b.bbox[1] - b.bbox[0]).len().max(0.05));
            let k = 600.0 / size;
            let project = |p: V3| Some((pos2(200.0 + ((p.x - lo.x + 0.5 * (p.y - lo.y)) * k) as f32, 700.0 - ((p.z - lo.z + 0.3 * (p.y - lo.y)) * k) as f32), (p.y - p.z) as f32));
            let out = ctx.run(input.clone(), |ctx| paint_shape(&ctx.layer_painter(egui::LayerId::background()), b, e, &project, Color32::GRAY, Color32::BLACK));
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        };
        for (name, text) in parts::sources().into_iter().chain(own) {
            let Ok(f) = Family::parse(text) else {
                println!("FAMCHANGE {name} unreadable");
                continue;
            };
            let types = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
            let arrows = drag::handles(&f, &types, &[]);
            let param = arrows.first().map(|h| h.param.clone()).or_else(|| f.params.iter().find(|p| p.kind == Kind::Length && p.formula.is_none()).map(|p| p.name.clone()));
            let base = f.resolve(&types, &[]).ok().and_then(|r| Some((r.num(param.as_deref()?)?, f.build_lenient_shown(&r, Lod::Medium).ok()?.0)));
            let (Some(param), Some((start, base))) = (param, base) else {
                println!("FAMCHANGE {name} has no value to change or does not build");
                continue;
            };
            draw(&base, &edges(&base));
            // build, arrows, edges, frame, total
            let mut got: [Vec<f64>; 5] = Default::default();
            let mut moved = 0;
            for k in 1..=10 {
                let step = start.abs().max(0.05) * 0.003 * k as f64;
                let mut value = drag::settle(&f, &param, start + step).0;
                if (value - (start + step)).abs() > 1e-12 {
                    value = drag::settle(&f, &param, start - step).0;
                }
                let (t, i) = drag::changed(&f, &types, &[], &param, value);
                let all = web_time::Instant::now();
                let at = web_time::Instant::now();
                std::hint::black_box(Family::parse(text).ok());
                let Some(b) = f.resolve(&t, &i).ok().and_then(|r| f.build_lenient_shown(&r, Lod::Medium).ok()).map(|x| x.0) else { continue };
                let build = ms(at);
                let at = web_time::Instant::now();
                std::hint::black_box(drag::handles(&f, &t, &i));
                let found = ms(at);
                let at = web_time::Instant::now();
                let e = edges(&b);
                let edge = ms(at);
                let at = web_time::Instant::now();
                draw(&b, &e);
                let frame = ms(at);
                for (list, x) in got.iter_mut().zip([build, found, edge, frame, ms(all)]) {
                    list.push(x);
                }
                moved += usize::from(b.mesh.positions != base.mesh.positions);
            }
            if got[4].is_empty() {
                println!("FAMCHANGE {name} builds at none of the changed values of {param}");
                continue;
            }
            got.iter_mut().for_each(|l| l.sort_by(f64::total_cmp));
            let mid = |l: &[f64]| l[l.len() / 2];
            println!(
                "FAMCHANGE {name} tris={} {param} changes={} moved={moved} total median={:.1} worst={:.1} | median build={:.1} arrows={:.1} edges={:.1} frame={:.1}",
                base.mesh.triangles.len(),
                got[4].len(),
                mid(&got[4]),
                got[4][got[4].len() - 1],
                mid(&got[0]),
                mid(&got[1]),
                mid(&got[2]),
                mid(&got[3]),
            );
        }
    }
}
