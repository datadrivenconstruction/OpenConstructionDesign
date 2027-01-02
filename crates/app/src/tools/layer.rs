// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Plan layer for model-tool elements: grids, reference planes, columns, beams,
//! roofs, stairs, networks, shafts, ceilings, components. Cached by (revision, level); phase
//! of the level's plan view: future and earlier-demolished elements are left out, the rest is styled.

use ddc_geom::{v2, V2};
use ddc_model::{MepDetail, MepPrim, Model, PhaseShow, ViewKey};

/// Outline class for the drawing style.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cls {
    /// Imported mesh section: fill (consecutive triangles), outline, hole, edges.
    MeshFill,
    MeshCut,
    MeshHole,
    MeshEdge,
    /// Outline of an imported mesh above the plan cut (dashed).
    MeshOverhead,
    Column,
    Beam,
    Roof,
    Stair,
    /// Steps above the cut plane (dashed).
    StairHigh,
    /// Stand-in of a stair or ramp that cannot be built (dashed, crossed).
    Unbuilt,
    Mep([u8; 3]),
    /// Network axis (dashed).
    MepAxis([u8; 3]),
    /// Line of the duct itself under the insulation.
    MepIns([u8; 3]),
    Shaft,
    Ceiling,
    Rail,
    /// Shape: section at plan height and edges below/above.
    Mass,
    /// Hidden foundation lines (dashed).
    Footing,
    /// Room separator (dashed).
    RoomSep,
    /// Zone rooms (accent fill).
    Zone,
    /// Component symbol (furniture, plumbing fixture) in plan.
    Comp,
}

#[derive(Default)]
pub struct Layer {
    key: Option<(u64, i64, crate::rebar_scene::Shown)>,
    /// (name, start, end) — plan-view extents (2D, if set), otherwise model extents.
    pub grids: Vec<(String, V2, V2)>,
    /// Grid line bubbles (start, end), parallel to `grids`.
    pub grid_bubbles: Vec<(bool, bool)>,
    pub refs: Vec<(V2, V2)>,
    /// (class, points, closed, phase graphics).
    pub polys: Vec<(Cls, Vec<V2>, bool, PhaseShow)>,
    /// Level stair outlines: (id, outer outline).
    pub stairs: Vec<(i64, Vec<V2>)>,
    /// Component insertion points and phase graphics.
    pub comps: Vec<(V2, PhaseShow)>,
    /// Component cuts at the plan height: material, outer ring then holes, phase graphics.
    pub cuts: Vec<(String, Vec<Vec<V2>>, PhaseShow)>,
    /// Level room separators (snapping).
    pub seps: Vec<(V2, V2)>,
    /// Openings the plan's cut passes above or below: dashed in their walls.
    pub off_cut: std::collections::HashSet<i64>,
    /// Walls of lower levels the plan's cut goes through.
    pub through: Through,
    /// Plan labels: ramp slope, zone name.
    pub labels: Vec<(V2, String)>,
}

/// Cut walls of lower levels with their doors and windows: drawn pale; a click names the level (`pick_rules`).
#[derive(Default)]
pub struct Through {
    pub rings: Vec<Vec<V2>>,
    pub lines: Vec<Vec<V2>>,
    /// The name of each lower level, on its longest cut.
    pub names: Vec<(V2, String)>,
}

impl Through {
    fn load(m: &Model, level: i64, cut: f64) -> Through {
        use ddc_model::ViewPrim as Vp;
        let mut out = Through::default();
        // (level name, length of its longest cut so far, middle of it)
        let mut longest: Vec<(String, f64, V2)> = vec![];
        let mut of_wall: std::collections::HashMap<i64, String> = Default::default();
        for pr in m.walls_through(level, cut).unwrap_or_default() {
            match pr {
                Vp::Cut { wall, ring, .. } => {
                    let ring: Vec<V2> = ring.into_iter().map(p).collect();
                    let far = |k: fn(f64, f64) -> f64, from: f64| {
                        ring.iter().fold((from, from), |a, q| (k(a.0, q.x), k(a.1, q.y)))
                    };
                    let (lo, hi) = (p(far(f64::min, f64::INFINITY)), p(far(f64::max, f64::NEG_INFINITY)));
                    let name = of_wall.entry(wall).or_insert_with(|| {
                        let sql = "SELECT l.name FROM wall w JOIN level l ON l.id=w.level WHERE w.id=?1";
                        m.sql().query_row(sql, [wall], |r| r.get(0)).unwrap_or_default()
                    });
                    let (len, mid) = ((hi - lo).len(), (lo + hi) * 0.5);
                    match longest.iter_mut().find(|l| l.0 == *name) {
                        Some(l) if len > l.1 => (l.1, l.2) = (len, mid),
                        Some(_) => {}
                        None => longest.push((name.clone(), len, mid)),
                    }
                    out.rings.push(ring);
                }
                Vp::DoorLeaf { a, b, .. } | Vp::WindowLine { a, b, .. } | Vp::Edge { a, b, .. } => {
                    out.lines.push(vec![p(a), p(b)]);
                }
                Vp::DoorSwing { center, radius, a0, a1, .. } => {
                    let sweep = (a1 - a0).rem_euclid(360.0);
                    let at = |k: i32| {
                        let t = (a0 + sweep * f64::from(k) / 12.0).to_radians();
                        p(center) + v2(t.cos(), t.sin()) * radius
                    };
                    out.lines.push((0..=12).map(at).collect());
                }
                _ => {}
            }
        }
        out.names = longest.into_iter().map(|l| (l.2, format!("({})", l.0))).collect();
        out
    }
}

/// How far before the first riser the "up" word of a stair stands, m.
const UP_OFF: f64 = 0.25;

fn p(t: (f64, f64)) -> V2 {
    v2(t.0, t.1)
}

fn ids(m: &Model, sql: &str, level: i64) -> Vec<i64> {
    let Ok(mut st) = m.sql().prepare(sql) else {
        return vec![];
    };
    st.query_map([level], |r| r.get(0))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

impl Layer {
    /// Re-read if the model or level changed.
    pub fn sync(&mut self, m: &Model, level: i64, rev: u64, hosted: crate::rebar_scene::Shown) {
        if self.key == Some((rev, level, hosted)) {
            return;
        }
        *self = Layer::load(m, level, hosted);
        self.key = Some((rev, level, hosted));
    }

    fn load(m: &Model, level: i64, hosted: crate::rebar_scene::Shown) -> Layer {
        let gfx = m.view_paint(ViewKey::Plan(level)).ok();
        let no_grid = gfx
            .as_ref()
            .is_some_and(|g| g.hidden_cats.iter().any(|c| c == "grid"));
        let axes: Vec<(String, V2, V2, (bool, bool))> = m
            .plan_grid_axes(level)
            .unwrap_or_default()
            .into_iter()
            .filter(|_| !no_grid)
            .map(|(g, bub)| (g.label, p(g.a), p(g.b), bub))
            .collect();
        let ix = m.phase_index().ok();
        let vp = m.view_phase(ViewKey::Plan(level)).ok();
        // outside the view phase — None: not drawn and not picked by tools
        let show = |kind: &str, id: i64| -> Option<PhaseShow> {
            if gfx.as_ref().is_some_and(|g| g.hidden(kind, id)) {
                return None;
            }
            match (&ix, vp) {
                (Some(ix), Some(vp)) => {
                    Some(ix.show(kind, id, vp)).filter(|s| *s != PhaseShow::Hidden)
                }
                _ => Some(PhaseShow::Normal),
            }
        };
        let mut l = Layer {
            grid_bubbles: axes.iter().map(|g| g.3).collect(),
            grids: axes.into_iter().map(|g| (g.0, g.1, g.2)).collect(),
            refs: m
                .ref_planes()
                .unwrap_or_default()
                .into_iter()
                .map(|r| (p(r.1), p(r.2)))
                .collect(),
            ..Default::default()
        };
        let cut = m.plan_view_range(level).cut;
        l.off_cut = m.openings_off_cut(level, cut).unwrap_or_default();
        l.through = Through::load(m, level, cut);
        for s in m.struct_plan(level, cut).unwrap_or_default() {
            // phase key — the t-band table; structure g6 and roof edges g7 carry no
            // phase (shown as is): bracing/trusses as beams, roof edges as roof
            let (c, kind) = match s.kind {
                _ if s.class == ddc_model::StructClass::Hidden => (Cls::Footing, s.kind),
                "column" => (Cls::Column, "col"),
                "beam" => (Cls::Beam, "beam"),
                "mass" => (Cls::Mass, "mass"),
                "roof" => (Cls::Roof, "roof"),
                k if ddc_model::STRUCT_KINDS.contains(&k) => (Cls::Beam, k),
                k => (Cls::Roof, k),
            };
            let Some(sh) = show(kind, s.id) else { continue };
            l.polys
                .push((c, s.pts.iter().map(|q| p(*q)).collect(), s.closed, sh));
        }
        for id in ids(m, "SELECT id FROM roof WHERE level=?1", level) {
            let Some(sh) = show("roof", id) else { continue };
            // roof openings and dormers
            for o in m
                .host_openings(ddc_model::OpeningHost::Roof(id))
                .unwrap_or_default()
            {
                l.polys
                    .push((Cls::Roof, o.ring.iter().map(|q| p(*q)).collect(), true, sh));
            }
            if let Ok(ddc_model::RoofSpec {
                kind: ddc_model::RoofKind::Footprint { ring, .. },
                ..
            }) = m.roof(id)
            {
                l.polys
                    .push((Cls::Roof, ring.iter().map(|q| p(*q)).collect(), true, sh));
            }
        }
        let st = "SELECT id FROM stair WHERE level=?1 OR top_level=?1";
        for id in ids(m, st, level).into_iter().chain(m.stairs_passing(level).unwrap_or_default()) {
            let Some(sh) = show("stair", id) else {
                continue;
            };
            let Ok(sp) = m.stair_plan(id, level, cut) else {
                let rings = m.stair_stub_rings(id).unwrap_or_default();
                if let Some(c) = rings.first().and_then(|r| r.first()) {
                    l.labels.push((*c, format!("\u{26a0} {}", crate::tr("stair.broken", &[]))));
                }
                l.polys.extend(ddc_model::stand_in_lines(&rings).into_iter().map(|(a, b)| (Cls::Unbuilt, vec![a, b], false, sh)));
                continue;
            };
            for o in sp.outline {
                l.stairs.push((id, o.clone()));
                l.polys.push((Cls::Stair, o, true, sh));
            }
            for (a, b) in sp.below {
                l.polys.push((Cls::Stair, vec![a, b], false, sh));
            }
            for (a, b) in sp.above {
                l.polys.push((Cls::StairHigh, vec![a, b], false, sh));
            }
            // a stair cut by the plan goes up from this level; one that arrives is seen whole
            if let (Some(_), [a, b, ..]) = (sp.cut, &sp.arrow[..]) {
                let d = *b - *a;
                l.labels.push((*a - d * (UP_OFF / d.len().max(1e-9)), crate::tr("stair.plan_up", &[])));
            }
            for line in [sp.cut.map(Vec::from), sp.head.map(Vec::from), Some(sp.arrow)].into_iter().flatten() {
                if line.len() > 1 {
                    l.polys.push((Cls::Stair, line, false, sh));
                }
            }
        }
        for r in m.mep_plan(level, MepDetail::Double).unwrap_or_default() {
            let Some(sh) = show("mep_run", r.run) else {
                continue;
            };
            let (cls, pts, closed) = match r.prim {
                MepPrim::Centerline(v) => (Cls::MepAxis(r.color), v, false),
                MepPrim::Edge(v) => (Cls::Mep(r.color), v, false),
                MepPrim::Rise { outline, .. } | MepPrim::Drop { outline, .. } => {
                    (Cls::Mep(r.color), outline, true)
                }
            };
            l.polys.push((cls, pts, closed, sh));
        }
        for r in m
            .mep_plan_insulation(level, MepDetail::Double)
            .unwrap_or_default()
        {
            let Some(sh) = show("mep_run", r.run) else {
                continue;
            };
            if let MepPrim::Edge(v) = r.prim {
                l.polys.push((Cls::MepIns(r.color), v, false, sh));
            }
        }
        // a shaft is visible on every level it passes through
        let sq = format!("SELECT s.id FROM shaft s JOIN level b ON b.id=s.level JOIN level t ON t.id=s.top_level \
                  JOIN level l ON l.id=?1 WHERE b.elevation + s.base_offset < l.elevation + {cut} \
                  AND t.elevation + s.top_offset > l.elevation");
        for id in ids(m, &sq, level) {
            let Some(sh) = show("shaft", id) else {
                continue;
            };
            if let Ok(r) = m.shaft_ring(id) {
                l.polys
                    .push((Cls::Shaft, r.iter().map(|q| p(*q)).collect(), true, sh));
            }
        }
        for id in ids(m, "SELECT id FROM ceiling WHERE level=?1", level) {
            let Some(sh) = show("ceiling", id) else {
                continue;
            };
            for r in m.ceiling_view_rings(id).unwrap_or_default() {
                l.polys
                    .push((Cls::Ceiling, r.iter().map(|q| p(*q)).collect(), true, sh));
            }
        }
        for id in ids(m, "SELECT id FROM railing WHERE level=?1", level) {
            let Some(sh) = show("railing", id) else {
                continue;
            };
            if let Ok(r) = m.railing_layout(id) {
                let pts = r.rail.iter().map(|q| v2(q.x, q.y)).collect();
                l.polys.push((Cls::Rail, pts, false, sh));
            }
        }
        for (k, pts, closed) in crate::mesh_tools::plan_polys(m, level, cut) {
            use crate::mesh_tools::PlanCls as P;
            let c = match k {
                P::Fill => Cls::MeshFill,
                P::Cut => Cls::MeshCut,
                P::Hole => Cls::MeshHole,
                P::Edge | P::Beyond => Cls::MeshEdge,
                P::Overhead => Cls::MeshOverhead,
            };
            l.polys.push((c, pts, closed, PhaseShow::Normal));
        }
        // the family's plan symbol; the insertion marker only for one that draws nothing
        let lines = m.components_plan(level, m.view_lod(ddc_model::ViewKey::Plan(level)).unwrap_or(ddc_model::Lod::Medium)).unwrap_or_default();
        let mut drawn = std::collections::HashSet::new();
        let fills = m.opening_fills().unwrap_or_default();
        for p in lines {
            if let ddc_model::ViewPrim::Edge { element, a, b, .. } = p {
                // the family in an opening the cut misses is dashed with the opening
                if fills.get(&element).is_some_and(|o| l.off_cut.contains(o)) {
                    drawn.insert(element);
                    continue;
                }
                let Some(sh) = show("comp", element) else { continue };
                drawn.insert(element);
                l.polys.push((Cls::Comp, vec![v2(a.0, a.1), v2(b.0, b.1)], false, sh));
            }
        }
        // the same cuts the sheets draw, part by part with each part's material
        let lod = m.view_lod(ViewKey::Plan(level)).unwrap_or(ddc_model::Lod::Medium);
        for p in m.components_cut(level, lod, cut).unwrap_or_default() {
            if let ddc_model::ViewPrim::SectionCut { element, material, rings, holes, .. } = p {
                let Some(sh) = show("comp", element) else { continue };
                let ring = |r: &[(f64, f64)]| r.iter().map(|q| v2(q.0, q.1)).collect::<Vec<V2>>();
                let mut all = vec![ring(&rings)];
                all.extend(holes.iter().map(|h| ring(h)));
                l.cuts.push((material, all, sh));
            }
        }
        for id in m.components(Some(level)).unwrap_or_default() {
            if drawn.contains(&id) {
                continue;
            }
            let Some(sh) = show("comp", id) else { continue };
            let Ok(c) = m.component(id) else { continue };
            if c.host == ddc_model::CompHost::None {
                l.comps.push((v2(c.at.0, c.at.1), sh));
            }
        }
        for (axis, c, pts, closed) in crate::rebar_scene::plan_polys(m, level, hosted) {
            let cls = if axis { Cls::MepAxis(c) } else { Cls::Mep(c) };
            l.polys.push((cls, pts, closed, PhaseShow::Normal));
        }
        super::core_items::load_layer(m, level, &mut l, &show);
        l
    }

    /// Stair whose outline contains the point.
    pub fn stair_at(&self, q: V2) -> Option<i64> {
        self.stairs.iter().find(|(_, o)| inside(q, o)).map(|s| s.0)
    }
}

/// Point inside a polygon (crossing parity).
pub fn inside(q: V2, ring: &[V2]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + n - 1) % n]);
        if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::{PhaseFilter, ViewPhase};

    fn cols(l: &Layer) -> Vec<PhaseShow> {
        l.polys
            .iter()
            .filter(|p| p.0 == Cls::Column)
            .map(|p| p.3)
            .collect()
    }

    #[test]
    fn stairs_and_openings_follow_the_cut_of_the_view_range() {
        let mut m = Model::open(":memory:").unwrap();
        let (lv, top) = (m.add_level("L1", 0.0).unwrap(), m.add_level("L2", 3.0).unwrap());
        m.add_stair(&ddc_model::StairSpec::straight(lv, top, (2.0, 1.5), 0.0)).unwrap();
        let ls = [ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 }];
        let wall_type = m.add_wall_type("W", &ls).unwrap();
        let w = ddc_model::WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let w = m.add_wall(&w).unwrap();
        let door = ddc_model::OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
        let o = m.add_opening(w, &door).unwrap();
        let read = |m: &Model| {
            let l = Layer::load(m, lv, Default::default());
            (l.polys.iter().filter(|p| p.0 == Cls::StairHigh).count(), l.off_cut.contains(&o))
        };
        let usual = read(&m);
        assert!(usual.0 > 0 && !usual.1);
        m.set_view_range(ViewKey::Plan(lv), ddc_model::ViewRange { cut: 2.6, ..Default::default() }).unwrap();
        let high = read(&m);
        assert!(high.0 < usual.0, "{} steps above a cut at 2.6, {} above 1.2", high.0, usual.0);
        assert!(high.1, "the door is under the cut");
    }

    /// A tread of 0.25 m in 3.1 m: 18 risers, 2R + T = 0.594 m. By the rule 17 treads run 4.854 m.
    #[test]
    fn a_stair_that_cannot_be_built_is_outlined_and_named_in_plan() {
        let mut m = Model::open(":memory:").unwrap();
        let [a, b] = [("L1", 0.0), ("L2", 3.0)].map(|l| m.add_level(l.0, l.1).unwrap());
        let s = ddc_model::StairSpec { tread: Some(0.25), ..ddc_model::StairSpec::straight(a, b, (0.0, 0.0), 0.0) };
        m.add_stair(&s).unwrap();
        m.update_level(b, "L2", 3.1).unwrap();
        for level in [a, b] {
            let l = Layer::load(&m, level, Default::default());
            assert_eq!(l.polys.iter().filter(|p| p.0 == Cls::Unbuilt).count(), 6, "four sides and a cross on level {level}");
            assert!(!l.polys.iter().any(|p| p.0 == Cls::Stair));
            let x = l.polys.iter().flat_map(|p| &p.1).fold(f64::MIN, |x, p| x.max(p.x));
            assert!((x - 17.0 * (0.63 - 6.2 / 18.0)).abs() < 1e-6, "{x}");
            assert_eq!(l.labels.len(), 1);
            assert!(l.labels[0].1.ends_with(&crate::tr("stair.broken", &[])), "{:?}", l.labels);
        }
    }

    /// Levels at 0, 3 and 6 m: every flight of a stair is found, also on the level it passes.
    #[test]
    fn a_stair_is_found_on_each_flight_and_on_the_level_it_passes() {
        let mut m = Model::open(":memory:").unwrap();
        let [a, b, c] = [("L1", 0.0), ("L2", 3.0), ("L3", 6.0)].map(|l| m.add_level(l.0, l.1).unwrap());
        let shape = ddc_model::StairShape::L { left: true, first: None };
        let s = ddc_model::StairSpec { shape, ..ddc_model::StairSpec::straight(a, c, (0.0, 0.0), 0.0) };
        let id = m.add_stair(&s).unwrap();
        for level in [a, b, c] {
            let l = Layer::load(&m, level, Default::default());
            let rings = m.stair_plan(id, level, 1.2).unwrap().outline;
            assert!(rings.len() > 1);
            for r in rings {
                let mid = r.iter().fold(v2(0.0, 0.0), |s, p| s + *p) * (1.0 / r.len() as f64);
                assert_eq!(l.stair_at(mid), Some(id), "level {level}");
            }
        }
    }

    #[test]
    fn a_wall_over_two_storeys_shows_on_the_upper_plan_as_of_the_lower_level() {
        let mut m = Model::open(":memory:").unwrap();
        let (low, up) = (m.add_level("L1", 0.0).unwrap(), m.add_level("L2", 3.0).unwrap());
        let ls = [ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 }];
        let wall_type = m.add_wall_type("W", &ls).unwrap();
        let w = ddc_model::WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: low, base_offset: 0.0, height: 6.0, wall_type, offset0: None };
        m.add_wall(&w).unwrap();
        let l = Layer::load(&m, up, Default::default());
        assert_eq!(l.through.rings.len(), 1);
        assert_eq!(l.through.names.iter().map(|n| n.1.as_str()).collect::<Vec<_>>(), ["(L1)"]);
        assert!((l.through.names[0].0 - v2(2.5, 0.0)).len() < 1e-6);
        assert!(Layer::load(&m, low, Default::default()).through.rings.is_empty());
    }

    #[test]
    fn a_stair_shows_on_the_floor_it_passes() {
        let mut m = Model::open(":memory:").unwrap();
        let [l0, l1, l2] = [("L0", 0.0), ("L1", 3.0), ("L2", 6.0)].map(|l| m.add_level(l.0, l.1).unwrap());
        let id = m.add_stair(&ddc_model::StairSpec::straight(l0, l2, (0.0, 0.0), 0.0)).unwrap();
        for l in [l0, l1, l2] {
            let y = Layer::load(&m, l, Default::default());
            assert_eq!(y.stairs.iter().filter(|s| s.0 == id).count(), 1, "level {l}");
            assert_eq!(crate::elem::stairs::footprints(&m, l).iter().filter(|f| f.1 == id).count(), 1, "picked on level {l}");
        }
    }

    #[test]
    fn column_follows_plan_phase_filter() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let mt = m
            .add_member_type(
                "K1",
                &ddc_model::MemberShape::Rect { b: 0.4, h: 0.4 },
                "Concrete",
            )
            .unwrap();
        let c = m
            .add_column(&ddc_model::ColumnSpec {
                level: lv,
                top_level: None,
                member_type: mt,
                structural: true,
                at: (1.0, 1.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        let ps = m.phases().unwrap();
        assert!(cols(&Layer::load(&m, lv, Default::default()))
            .iter()
            .all(|s| *s == PhaseShow::Normal));
        assert!(!cols(&Layer::load(&m, lv, Default::default())).is_empty());
        // view in the first phase: the column is created later — absent from the layer
        let v = ViewKey::Plan(lv);
        m.set_view_phase(
            v,
            ViewPhase {
                phase: ps[0].id,
                filter: PhaseFilter::Complete,
            },
        )
        .unwrap();
        assert!(cols(&Layer::load(&m, lv, Default::default())).is_empty());
        // demolished in the view phase, "Demolition" filter — dashed
        m.demolish(&[("col", c)], ps[2].id).unwrap();
        m.set_view_phase(
            v,
            ViewPhase {
                phase: ps[2].id,
                filter: PhaseFilter::Demolition,
            },
        )
        .unwrap();
        let l = Layer::load(&m, lv, Default::default());
        assert!(!cols(&l).is_empty() && cols(&l).iter().all(|s| *s == PhaseShow::Dashed));
    }
}
