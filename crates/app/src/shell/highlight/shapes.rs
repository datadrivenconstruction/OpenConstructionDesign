// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Where the highlighted elements are: their outlines in the plan, and boxes in the 3D view for
//! those of other levels, whose bodies share one number there and cannot be painted one by one.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ddc_geom::{v2, V2};
use ddc_render::glam::Vec3;
use ddc_render::Aabb;
use egui::{Color32, Pos2, Rect, Stroke};

use super::Item;
use crate::edit3d::scene3d;
use crate::editor::{Editor, Sel};
use crate::isolate::Vis;
use crate::opening_tool::HostWall;

/// A box in the scene's frame: bit 0 of the index is along, bit 1 across, bit 2 up.
pub type Corners = [Vec3; 8];

/// More boxes than this are not drawn: they would cover the view.
const FAR_MAX: usize = 20_000;
/// Up to this many boxes show their edges, more are flat patches.
const FAR_EDGES: usize = 2_000;
/// Chords an arc wall is boxed by.
const ARC_PARTS: usize = 8;

pub fn corners_of(b: &Aabb) -> Corners {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

/// Boxes of the marked elements that stand on other levels.
pub(super) fn far(ed: &Editor, vis: &Vis, cache: &scene3d::Cache, items: &[Item]) -> Vec<Corners> {
    if ed.scene_one_level {
        return vec![];
    }
    let want: HashSet<Sel> = items
        .iter()
        // the editor's lists hold this level only: nothing to look a host up in
        .filter(|i| i.level != Some(ed.level) && vis.visible_hosted(ed, i.sel, &|_| None))
        .map(|i| i.sel)
        .take(FAR_MAX)
        .collect();
    if want.is_empty() {
        return vec![];
    }
    let mut out = far_rows(ed, &want);
    let runs: HashSet<i64> = want.iter().filter_map(|s| if let Sel::Mep(id) = s { Some(*id) } else { None }).collect();
    let mut boxes = cache.boxes_of(ed.level, &want);
    boxes.extend(ed.big.far_run_boxes(&runs));
    out.extend(boxes.iter().map(corners_of));
    out
}

/// Boxes of walls, openings, slabs and components, from their rows.
fn far_rows(ed: &Editor, want: &HashSet<Sel>) -> Vec<Corners> {
    let origin = ed.scene_origin();
    let mut out: Vec<Corners> = vec![];
    let scan = |sql: &str, add: &mut dyn FnMut(&rusqlite::Row) -> rusqlite::Result<()>| {
        let Ok(mut st) = ed.model.sql().prepare_cached(sql) else { return };
        let Ok(mut rows) = st.query([ed.level]) else { return };
        while let Ok(Some(r)) = rows.next() {
            // a broken row has no box
            let _ = add(r);
        }
    };
    // the piece [from, from + run] of a wall, between two heights
    let piece = |h: &HostWall, from: f64, run: f64, z: [f64; 2]| -> Corners {
        let f = h.flat(from, run);
        let (a, b) = (f.at(from, f.mid), f.at(from + run, f.mid));
        let d = b - a;
        let n = v2(-d.y, d.x) * (f.half / d.len().max(1e-9));
        std::array::from_fn(|i| {
            let p = if i & 1 == 0 { a } else { b };
            let p = if i & 2 == 0 { p - n } else { p + n };
            origin.to_scene([p.x, p.y, z[usize::from(i & 4 != 0)]])
        })
    };
    let host = |r: &rusqlite::Row, at: usize| -> rusqlite::Result<HostWall> {
        let (a, b) = (v2(r.get(at)?, r.get(at + 1)?), v2(r.get(at + 2)?, r.get(at + 3)?));
        let bulge: f64 = r.get(at + 4)?;
        let thick: f64 = r.get(at + 5)?;
        Ok(crate::fit_check::host(0, a, b, 0.0, thick / 2.0, r.get(at + 6)?, bulge))
    };
    if want.iter().any(|s| matches!(s, Sel::Wall(_))) {
        let sql = "SELECT w.id, w.base_offset+l.elevation, w.height, w.ax, w.ay, w.bx, w.by, w.bulge, \
                   COALESCE((SELECT SUM(thickness) FROM wall_type_layer t WHERE t.wtype=w.wtype), 0.1), w.offset0 \
                   FROM wall w JOIN level l ON l.id=w.level WHERE w.level<>?1";
        scan(sql, &mut |r| {
            if want.contains(&Sel::Wall(r.get(0)?)) {
                let (z, high): (f64, f64) = (r.get(1)?, r.get(2)?);
                let h = host(r, 3)?;
                let n = if h.bulge == 0.0 { 1 } else { ARC_PARTS };
                let run = h.run / n as f64;
                out.extend((0..n).map(|k| piece(&h, run * k as f64, run, [z, z + high])));
            }
            Ok(())
        });
    }
    if want.iter().any(|s| matches!(s, Sel::Opening(_))) {
        let sql = "SELECT o.id, w.base_offset+l.elevation+o.sill, o.height, w.ax, w.ay, w.bx, w.by, w.bulge, \
                   COALESCE((SELECT SUM(thickness) FROM wall_type_layer t WHERE t.wtype=w.wtype), 0.1), w.offset0, \
                   o.along, o.width FROM opening o JOIN wall w ON w.id=o.wall \
                   JOIN level l ON l.id=w.level WHERE w.level<>?1";
        scan(sql, &mut |r| {
            if want.contains(&Sel::Opening(r.get(0)?)) {
                let (z, high): (f64, f64) = (r.get(1)?, r.get(2)?);
                out.push(piece(&host(r, 3)?, r.get(10)?, r.get(11)?, [z, z + high]));
            }
            Ok(())
        });
    }
    let boxed = |r: &rusqlite::Row| -> rusqlite::Result<Corners> {
        let lo = origin.to_scene([r.get(1)?, r.get(2)?, r.get(3)?]);
        let hi = origin.to_scene([r.get(4)?, r.get(5)?, r.get(6)?]);
        Ok(corners_of(&Aabb { min: lo, max: hi }))
    };
    if want.iter().any(|s| matches!(s, Sel::Slab(_))) {
        let sql = "SELECT s.id, MIN(v.x), MIN(v.y), l.elevation+s.offset-COALESCE((SELECT SUM(thickness) \
                   FROM slab_type_layer t WHERE t.stype=s.stype), 0.1), MAX(v.x), MAX(v.y), l.elevation+s.offset \
                   FROM slab s JOIN level l ON l.id=s.level JOIN slab_vertex v ON v.slab=s.id \
                   WHERE s.level<>?1 GROUP BY s.id";
        scan(sql, &mut |r| {
            if want.contains(&Sel::Slab(r.get(0)?)) {
                out.push(boxed(r)?);
            }
            Ok(())
        });
    }
    if want.iter().any(|s| matches!(s, Sel::Comp(_))) {
        let sql = "SELECT c.id, q.x0, q.y0, q.z0, q.x1, q.y1, q.z1 FROM comp c JOIN comp_qty q ON q.comp=c.id \
                   WHERE c.level<>?1";
        scan(sql, &mut |r| {
            if want.contains(&Sel::Comp(r.get(0)?)) {
                out.push(boxed(r)?);
            }
            Ok(())
        });
    }
    out
}

/// The boxes as one screen mesh: edges, or patches when they are many.
pub(super) fn far_mesh(
    ctx: &egui::Context,
    cam: &crate::edit3d::math::Cam,
    boxes: &[Corners],
    clip: Rect,
    accent: Color32,
) -> egui::Mesh {
    let mut shapes = vec![];
    let edges = boxes.len() <= FAR_EDGES;
    for b in boxes {
        if edges {
            for i in 0..8usize {
                for bit in [1usize, 2, 4] {
                    if i & bit == 0 {
                        if let Some(line) = cam.seg_to_screen(b[i], b[i | bit]) {
                            shapes.push(egui::Shape::line_segment(line, Stroke::new(1.5, accent)));
                        }
                    }
                }
            }
        } else if let Some(p) = b.iter().map(|p| cam.to_screen(*p)).collect::<Option<Vec<Pos2>>>() {
            let r = Rect::from_points(&p);
            if r.intersects(clip) {
                shapes.push(egui::Shape::rect_filled(r.expand(0.5), 0.0, accent.gamma_multiply(0.5)));
            }
        }
    }
    bake(ctx, clip, shapes)
}

/// Shapes tessellated once, to be drawn again and again while nothing changes.
fn bake(ctx: &egui::Context, clip: Rect, shapes: Vec<egui::Shape>) -> egui::Mesh {
    let opts = ctx.tessellation_options(|o| *o);
    let tex = ctx.fonts(|f| f.font_image_size());
    let mut tess = egui::epaint::Tessellator::new(ctx.pixels_per_point(), opts, tex, vec![]);
    tess.set_clip_rect(clip);
    let mut mesh = egui::Mesh::default();
    for s in shapes {
        tess.tessellate_shape(s, &mut mesh);
    }
    mesh
}

/// One marked element in the plan: a closed ring or a line.
pub(super) struct Mark {
    pub pts: Vec<V2>,
    pub closed: bool,
}

/// The marked elements on the plan of the current level that the view shows. Every list of the
/// editor is walked once, however many elements are marked.
pub(super) fn plan(ed: &Editor, vis: &Vis, items: &[Item]) -> Vec<Mark> {
    let hosts: HashMap<i64, i64> = ed.openings.iter().map(|o| (o.id, o.wall)).collect();
    let on: HashSet<Sel> = items
        .iter()
        .map(|i| i.sel)
        .filter(|s| vis.visible_hosted(ed, *s, &|id| hosts.get(&id).copied()))
        .collect();
    let ring = |pts: Vec<V2>| Mark { pts, closed: true };
    let mut out: Vec<Mark> = vec![];
    // a door or window drawn by a family is marked by its place in the wall
    let filled = |id: i64| ed.opening_filled.get(&id).is_some_and(|c| on.contains(&Sel::Comp(*c)));
    let walls: HashMap<i64, usize> = ed.walls.iter().enumerate().map(|(k, w)| (w.id, k)).collect();
    for (w, rings) in ed.walls.iter().zip(&ed.plan).filter(|(w, _)| on.contains(&Sel::Wall(w.id))) {
        if rings.is_empty() {
            out.push(Mark { pts: vec![w.a, w.b], closed: false });
        }
        out.extend(rings.iter().cloned().map(ring));
    }
    for o in ed.openings.iter().filter(|o| on.contains(&Sel::Opening(o.id)) || filled(o.id)) {
        let Some(&k) = walls.get(&o.wall) else { continue };
        out.push(ring(crate::selection::opening_ring(&ed.host(&ed.walls[k]), o.along, o.width)));
    }
    for s in ed.slabs.iter().filter(|s| on.contains(&Sel::Slab(s.id))) {
        out.extend(s.rings.iter().cloned().map(ring));
    }
    for r in ed.rooms.iter().filter(|r| on.contains(&Sel::Room(r.id))) {
        out.extend(r.rings.first().cloned().map(ring));
    }
    for b in ed.bodies.iter().chain(&ed.bodies_through).filter(|b| on.contains(&Sel::Body(b.kind, b.id))) {
        out.push(ring(b.hull.clone()));
    }
    out.extend(ed.mass_plan.iter().filter(|m| on.contains(&Sel::Mass(m.0))).flat_map(|m| m.1.iter().cloned().map(ring)));
    for &(_, a, b) in ed.curtain_lines.iter().filter(|l| on.contains(&Sel::Curtain(l.0))) {
        out.push(Mark { pts: vec![a, b], closed: false });
    }
    let here = |i: &&Item| i.level.is_none_or(|l| l == ed.level) && on.contains(&i.sel);
    let mut solids = HashSet::new();
    let mut comps = HashSet::new();
    for item in items.iter().filter(here) {
        match item.sel {
            Sel::Mep(_) => out.extend(ed.big.outlines(item.sel).into_iter().map(ring)),
            Sel::Comp(id) if !ed.fills.contains_key(&id) => {
                comps.insert(id);
            }
            Sel::Ext(crate::scene_ids::EXT_SOLID, id) => {
                solids.insert(id);
            }
            Sel::Ext(code, id) => out.extend(ed.struct_fp.rings(code, id).iter().cloned().map(ring)),
            _ => {}
        }
    }
    if !solids.is_empty() {
        let lines = crate::solid_tools::plan_lines(ed, &solids);
        out.extend(lines.into_iter().map(|(pts, closed)| Mark { pts, closed }));
    }
    if !comps.is_empty() {
        out.extend(comp_rings(ed, &comps).into_iter().map(ring));
    }
    out.retain(|m| !m.pts.is_empty());
    out
}

/// Plan boxes of the components of the level; one without a stored box is a small square.
fn comp_rings(ed: &Editor, ids: &HashSet<i64>) -> Vec<Vec<V2>> {
    let sql = "SELECT c.id, c.x, c.y, q.x0, q.y0, q.x1, q.y1 FROM comp c LEFT JOIN comp_qty q ON q.comp=c.id \
               WHERE c.level=?1 ORDER BY c.id";
    let mut out = vec![];
    let Ok(mut st) = ed.model.sql().prepare_cached(sql) else { return out };
    let Ok(mut rows) = st.query([ed.level]) else { return out };
    while let Ok(Some(r)) = rows.next() {
        if !r.get(0).is_ok_and(|id: i64| ids.contains(&id)) {
            continue;
        }
        let at = |k: usize| r.get::<_, Option<f64>>(k).ok().flatten();
        let (Some(x), Some(y)) = (at(1), at(2)) else { continue };
        let [x0, y0, x1, y1] = match [at(3), at(4), at(5), at(6)] {
            [Some(a), Some(b), Some(c), Some(d)] => [a, b, c, d],
            _ => [x - 0.15, y - 0.15, x + 0.15, y + 0.15],
        };
        out.push(vec![v2(x0, y0), v2(x1, y0), v2(x1, y1), v2(x0, y1)]);
    }
    out
}

/// The pale veil and the marks over it, as one mesh.
pub(super) fn plan_mesh(
    ctx: &egui::Context,
    clip: Rect,
    rect: Rect,
    marks: &[Mark],
    to_s: &dyn Fn(V2) -> Pos2,
    accent: Color32,
    paper: Color32,
) -> Arc<egui::Mesh> {
    let mut shapes = vec![egui::Shape::rect_filled(rect, 0.0, paper.gamma_multiply(0.65))];
    let stroke = Stroke::new(3.0, accent);
    for m in marks {
        let p: Vec<Pos2> = m.pts.iter().map(|q| to_s(*q)).collect();
        let b = Rect::from_points(&p);
        if !rect.intersects(b.expand(8.0)) {
            continue;
        }
        // an element too small to see at this scale is a dot
        if b.width().max(b.height()) < 8.0 {
            shapes.push(egui::Shape::circle_filled(b.center(), 5.0, accent));
        } else if m.closed {
            shapes.push(egui::Shape::closed_line(p, stroke));
        } else {
            shapes.push(egui::Shape::line(p, stroke));
        }
    }
    Arc::new(bake(ctx, clip, shapes))
}
