// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A saved 3D view as a sheet drawing: the parallel projection along its camera direction with
//! hidden lines removed, from the same bodies the sections draw.

use ddc_geom::csg::Body;
use ddc_geom::section::axon::{axon_lines, prism_body, ViewDir};
use ddc_geom::{v2, v3, Tol};

use std::collections::BTreeSet;

use super::{Comps, Stock};
use crate::comp_seen::{Load, BOX_TRIS};
use crate::mesh_edit::VIEW_TRIS;
use crate::views::{LineClass, PlanView, ViewPrim};
use crate::{ElKey, Error, Model, View3dCut, View3dSpec};

impl Model {
    /// Saved 3D view `id` drawn for a sheet: visible edges in drawing coordinates (m, x to the
    /// right of the camera, y up the picture). Elements hidden in the view, categories turned off
    /// by their element kind and everything outside its section box are left out.
    pub fn draw_view3d(&self, id: i64) -> Result<PlanView, Error> {
        self.draw_view3d_only(id, None)
    }

    /// [`Self::draw_view3d`] of only the elements in `only`; `None`: all of them.
    pub fn draw_view3d_only(&self, id: i64, only: Option<&BTreeSet<ElKey>>) -> Result<PlanView, Error> {
        self.draw_view3d_spec(&self.view3d(id)?, only)
    }

    /// A 3D view that need not be saved: drawn from its spec, of only the elements in `only` (the
    /// others neither show nor hide anything), or of all of them.
    pub fn draw_view3d_spec(&self, spec: &View3dSpec, only: Option<&BTreeSet<ElKey>>) -> Result<PlanView, Error> {
        Ok(self.axon(spec, only, VIEW_TRIS, true)?.view)
    }

    /// Components the drawing of saved 3D view `id` shows simplified, as the model passes the
    /// triangles of one view.
    pub fn view3d_simplified(&self, id: i64, only: Option<&BTreeSet<ElKey>>) -> Result<usize, Error> {
        Ok(self.axon(&self.view3d(id)?, only, VIEW_TRIS, false)?.simpler)
    }

    /// [`Self::draw_view3d_spec`] with at most `cap` triangles of components; without `draw` only
    /// what it would cost.
    fn axon(&self, spec: &View3dSpec, only: Option<&BTreeSet<ElKey>>, cap: usize, draw: bool) -> Result<Axon, Error> {
        let id = &spec.name;
        let v = ViewDir::orbit(spec.camera.yaw, spec.camera.pitch)
            .ok_or_else(|| Error::Invalid(format!("3D view {id}: camera angles are not numbers")))?;
        let stock = self.view_stock()?;
        let mut hidden: BTreeSet<(&str, i64)> = spec
            .hidden
            .iter()
            // a panel by itself has no body of its own here
            .filter(|(t, _)| !t.starts_with("panel."))
            .filter_map(|(t, i)| crate::view3d_hidden_row(t, *i))
            .collect();
        let mut kinds = std::collections::HashMap::new();
        let mut st = self.db.prepare("SELECT id, wall, kind FROM opening")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
        for row in rows {
            let (o, wall, kind) = row?;
            if hidden.contains(&("wall", wall)) {
                hidden.insert(("opening", o));
            }
            kinds.insert(o, kind);
        }
        let shows = |cat: &str| {
            let rule = |c: &str| spec.categories.iter().find(|r| r.category == c).map(|r| r.visible);
            // roofs, stairs and structure without a rule follow "other", as in the view itself
            rule(cat).or_else(|| matches!(cat, "roof" | "stair" | "structure").then(|| rule("other")).flatten()).unwrap_or(true)
        };
        let fills = self.opening_fills()?;
        let off = |table: &'static str, el: i64| {
            let row = if table == "footing" { "iso_footing" } else { table };
            let by_opening = table == "comp" && fills.contains_key(&el);
            hidden.contains(&(row, el)) || !(by_opening || shows(view_category(&stock, table, kinds.get(&el).map(String::as_str))))
        };
        let clip = spec.section_box.map(|(a, b)| {
            // turned about the vertical through the box centre
            let (s, c) = spec.turn.sin_cos();
            let (mx, my) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
            let at = |x: f64, y: f64| v2(mx + c * (x - mx) - s * (y - my), my + s * (x - mx) + c * (y - my));
            let ring = vec![at(a[0], a[1]), at(b[0], a[1]), at(b[0], b[1]), at(a[0], b[1])];
            let body = ddc_geom::mass::extrude(&ring, a[2], b[2] - a[2]);
            let (x, y, z) = (v3(c, s, 0.0), v3(-s, c, 0.0), v3(0.0, 0.0, 1.0));
            let corners = [v3(ring[0].x, ring[0].y, a[2]), v3(ring[2].x, ring[2].y, b[2])];
            let sides = [x, y, z].map(|n| [(n * -1.0, -n.dot(corners[0])), (n, n.dot(corners[1]))]);
            Solid { body, sides: sides.concat() }
        });
        let kept = spec.cut.and_then(kept_side);
        let mut items: Vec<(&'static str, i64, Body)> = vec![];
        let left_out = |table: &str, el: i64| only.is_some_and(|o| !o.contains(&(table.to_string(), el)));
        // a door or a window shows and hides as its opening does
        let comp_off = |id: i64| left_out("comp", id) || off("comp", id) || fills.get(&id).is_some_and(|o| off("opening", *o));
        let load_of = |c: &Comps| -> Vec<(usize, i64)> {
            let outside = |l: &Load| clip.iter().chain(&kept).any(|s| s.misses(l.at, l.reach));
            c.bodies.loads().filter(|l| !(comp_off(l.id) || outside(l))).map(|l| (l.tris, l.id)).collect()
        };
        let sum = |l: &[(usize, i64)]| l.iter().map(|x| x.0).sum::<usize>();
        let asked = self.view_lod(crate::phases::ViewKey::ThreeD)?;
        let mut comps = self.view_comps(&stock, asked);
        let mut load = load_of(comps);
        let mut simpler = 0;
        for lod in [crate::Lod::Medium, crate::Lod::Coarse].into_iter().filter(|l| (*l as usize) < asked as usize) {
            if sum(&load) <= cap {
                break;
            }
            comps = self.view_comps(&stock, lod);
            load = load_of(comps);
            simpler = load.len();
        }
        // still too many: the heaviest stand as their boxes, none is left out
        let mut tris = sum(&load);
        let mut boxed = BTreeSet::new();
        load.sort_unstable_by(|a, b| b.cmp(a));
        for (t, id) in &load {
            if tris <= cap || *t <= BOX_TRIS {
                break;
            }
            tris -= t - BOX_TRIS;
            boxed.insert(*id);
        }
        simpler = simpler.max(boxed.len());
        if !draw {
            return Ok(Axon { view: PlanView { prims: vec![], bbox: [0.0; 4], dims: None }, simpler, tris });
        }
        let boxed = |id: i64| boxed.contains(&id);
        // the family stands in its opening instead of the plain frame
        let framed: BTreeSet<i64> = fills.iter().filter(|(c, o)| comps.filled.contains(*o) && !left_out("comp", **c)).map(|(_, o)| *o).collect();
        let all = bodies(&stock);
        let mut steps = all.len() + comps.bodies.shown.len();
        let own = all.into_iter().filter(|(t, el, _)| !(off(*t, *el) || left_out(*t, *el) || (*t == "opening" && framed.contains(el))));
        let placed = comps.bodies.placed(&comp_off, &boxed).map(|(id, m)| ("comp", id, Body::from_mesh(&m, 0)));
        // pipes, ducts and trays; the lining lies inside and never shows
        // a network with a graph error does not empty the view: drawn without it, with a message
        let runs = match self.mep_bodies_drawn() {
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            r => r.unwrap_or_else(|e| {
                eprintln!("3D view: MEP skipped: {e}");
                vec![]
            }),
        };
        steps += runs.len();
        let runs = runs
            .iter()
            .filter(|b| b.part != crate::MepPart::Lining && !(off("mep_run", b.run) || left_out("mep_run", b.run)))
            .map(|b| ("mep_run", b.run, Body::from_mesh(&b.mesh, 0)));
        for (n, (table, el, b)) in own.chain(placed).chain(runs).enumerate() {
            if ddc_geom::cancel::requested() {
                return Err(Error::Cancelled);
            }
            ddc_geom::cancel::stage("sheet.view3d", n + 1, steps);
            let Some(b) = clip.iter().chain(&kept).try_fold(b, |b, c| c.keep(b)) else {
                continue;
            };
            if !b.is_empty() {
                items.push((table, el, b));
            }
        }
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        let bodies: Vec<Body> = items.iter().map(|i| i.2.clone()).collect();
        let lines = axon_lines(&bodies, &v);
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut prims = Vec::with_capacity(lines.len());
        for l in lines {
            for p in [l.a, l.b] {
                bb = [bb[0].min(p.x), bb[1].min(p.y), bb[2].max(p.x), bb[3].max(p.y)];
            }
            let (table, element, _) = &items[l.item];
            prims.push(ViewPrim::Edge {
                table: *table,
                element: *element,
                class: LineClass::Projection,
                a: (l.a.x, l.a.y),
                b: (l.b.x, l.b.y),
            });
        }
        let view = PlanView { prims, bbox: if bb[0].is_finite() { bb } else { [0.0; 4] }, dims: None };
        Ok(Axon { view, simpler, tris })
    }

    /// Elements that follow the "other" category of a 3D view, components and runs aside: a
    /// view of some of those alone hides these one by one.
    pub fn view3d_others(&self) -> Result<BTreeSet<(String, i64)>, Error> {
        let stock = self.view_stock()?;
        let all = bodies(&stock).into_iter();
        Ok(all.filter(|(t, ..)| view_category(&stock, t, None) == "other").map(|(t, el, _)| (t.to_string(), el)).collect())
    }
}

/// A drawn 3D view, the components in it drawn simplified, and the triangles of its components.
struct Axon {
    view: PlanView,
    simpler: usize,
    tris: usize,
}

/// A convex solid that bounds the picture, and its sides: outward normal n with n·p on them.
struct Solid {
    body: Body,
    sides: Vec<(ddc_geom::V3, f64)>,
}

impl Solid {
    /// Nothing within `r` of `p` lies in the solid.
    fn misses(&self, p: ddc_geom::V3, r: f64) -> bool {
        self.sides.iter().any(|(n, at)| n.dot(p) - r > at + 1e-9)
    }

    /// What of `b` lies in the solid. Only a body across a side is cut.
    fn keep(&self, b: Body) -> Option<Body> {
        let mut whole = true;
        for (n, at) in &self.sides {
            let along = b.polys.iter().flat_map(|p| &p.pts).map(|p| n.dot(*p));
            let (lo, hi) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), d| (l.min(d), h.max(d)));
            if lo >= at - 1e-9 {
                return None;
            }
            whole &= hi <= at + 1e-9;
        }
        Some(if whole { b } else { b.intersect(&self.body, Tol::default()) })
    }
}

/// The category the 3D view has for a body of `table`; `kind` is that of an opening.
fn view_category<'a>(s: &Stock, table: &str, kind: Option<&'a str>) -> &'a str {
    match table {
        "wall" => "wall",
        "slab" => "floor",
        "curtain_wall" => "curtain",
        "stair" => "stair",
        // a family that fills no opening; one that does goes by its opening
        "comp" => "other",
        "opening" => kind.filter(|k| matches!(*k, "door" | "window")).unwrap_or("other"),
        "roof" | "sweep" | "skylight" | "soffit" | "roof_taper" => "roof",
        "mass" => "other",
        "mep_run" => "mep",
        t if s.bodies.structural.iter().any(|b| b.0 == t) => "structure",
        _ => "other",
    }
}

/// What a section plane at any angle keeps, as a solid far larger than a building.
fn kept_side(cut: View3dCut) -> Option<Solid> {
    const FAR: f64 = 1.0e4;
    let n = v3(cut.normal[0], cut.normal[1], cut.normal[2]);
    let len = n.dot(n).sqrt();
    if len.is_nan() || len <= 1e-9 {
        return None;
    }
    let n = n * (1.0 / len);
    let p = v3(cut.at[0], cut.at[1], cut.at[2]) + n * -cut.offset;
    let side = if n.z.abs() < 0.9 { v3(0.0, 0.0, 1.0) } else { v3(1.0, 0.0, 0.0) };
    let u = side.cross(n);
    let u = u * (FAR / u.dot(u).sqrt());
    let w = n.cross(u);
    let ring = [p + u + w, p + u * -1.0 + w, p + u * -1.0 + w * -1.0, p + u + w * -1.0];
    Some(Solid { body: ddc_geom::mass::prism(&ring, n * (-2.0 * FAR)), sides: vec![(n, n.dot(p))] })
}

/// Every body of the model once: walls and slabs cut by their joints where that cut exists,
/// otherwise their prisms; members, stairs, plants, stored meshes and solids.
fn bodies(s: &Stock) -> Vec<(&'static str, i64, Body)> {
    let mut out: Vec<(&'static str, i64, Body)> = vec![];
    let cut: std::collections::HashSet<(&str, i64)> = s.bodies.parts.iter().map(|p| (p.0, p.1)).collect();
    for (k, pr) in s.sc.prisms.iter().enumerate() {
        let (el, _, table) = &s.sc.meta[k];
        if cut.contains(&(*table, *el)) {
            continue;
        }
        let arcs = s.sc.arcs.get(k).map_or(&[][..], |a| &a[..]);
        if let Some(b) = prism_body(pr, arcs) {
            out.push((*table, *el, b));
        }
    }
    for (table, el, parts) in &s.bodies.parts {
        for (_, b) in parts {
            out.push((*table, *el, b.clone()));
        }
    }
    for (table, el, m) in &s.bodies.structural {
        out.push((*table, *el, Body::from_mesh(m, 0)));
    }
    for (table, el, _, m) in s.stairs.iter().chain(&s.plants).chain(&s.infill) {
        out.push((*table, *el, Body::from_mesh(m, 0)));
    }
    for (el, m) in &s.stored {
        out.push(("mesh", *el, Body::from_mesh(m, 0)));
    }
    for (el, _, m) in &s.solids {
        out.push(("solid", *el, Body::from_mesh(m, 0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::views::ViewPrim;
    use crate::{SheetDef, View3dSpec, ViewRef, ViewportDef};

    #[test]
    fn a_drawing_of_a_view_shows_pipes_and_components() {
        use ddc_geom::mep::{Domain, Section, Shape};
        let (mut m, _) = crate::sections::tests::house();
        let l = m.level_list().unwrap()[0].0;
        let s = m.add_mep_system("Heating", crate::SystemKind::Heating).unwrap();
        let sec = Section::new(Domain::Pipe, Shape::Round { d: 0.1 });
        let run = m.add_mep_run(&crate::RunSpec::new(s, l, sec, vec![(2.0, -3.0, 2.5), (6.0, -3.0, 2.5)])).unwrap();
        let f = m.load_library_family("Tree").unwrap();
        let t = m.comp_type_id(f, "Oak A Autumn").unwrap().unwrap();
        m.add_components(&[crate::CompSpec::at(l, t, 20.0, -8.0)]).unwrap();
        let spec = View3dSpec { name: "Iso".into(), style: "hidden_line".into(), ..Default::default() };
        let v = m.draw_view3d_spec(&spec, None).unwrap();
        let pipe = v.count(|p| matches!(p, ViewPrim::Edge { table: "mep_run", element, .. } if *element == run));
        // its outline and ends, not a line along every facet
        assert!((2..=120).contains(&pipe), "{pipe} lines");
        assert!(v.count(|p| matches!(p, ViewPrim::Edge { table: "comp", .. })) > 0);
    }

    fn on_wall(v: &crate::views::PlanView, wall: i64) -> usize {
        v.count(|p| matches!(p, ViewPrim::Edge { table: "wall", element, .. } if *element == wall))
    }

    #[test]
    fn a_drawing_of_a_view_follows_its_plane_and_turn() {
        let (m, _) = crate::sections::tests::house();
        let draw = |spec: &View3dSpec| m.draw_view3d_spec(spec, None).unwrap().bbox;
        let plain = View3dSpec { name: "Axon".into(), style: "hidden_line".into(), ..Default::default() };
        let whole = draw(&plain);
        // nothing above 1 m
        let low = View3dSpec {
            cut: Some(crate::View3dCut { normal: [0.0, 0.0, 1.0], at: [0.0, 0.0, 1.0], offset: 0.0 }),
            ..plain.clone()
        };
        let cut = draw(&low);
        assert!(cut[3] - cut[1] < whole[3] - whole[1], "{cut:?} {whole:?}");
        let boxed = View3dSpec { section_box: Some(([-1.0, -1.0, -1.0], [3.0, 3.0, 9.0])), ..plain };
        let turned = View3dSpec { turn: 0.5, ..boxed.clone() };
        assert_ne!(draw(&boxed), draw(&turned));
    }

    /// The categories of the 3D view by their names, and elements by the keys the view keeps.
    #[test]
    fn a_drawing_of_a_view_leaves_out_what_the_view_hides() {
        let (mut m, walls) = crate::sections::tests::house();
        let member_type = m.add_catalog_member_type("R 400x400").unwrap();
        let level = m.sql().query_row("SELECT min(id) FROM level", [], |r| r.get(0)).unwrap();
        let col = crate::ColumnSpec {
            level,
            top_level: None,
            member_type,
            structural: true,
            at: (-2.0, -2.0),
            base_offset: 0.0,
            top_offset: 3.0,
            rotation: 0.0,
            top_at: None,
        };
        m.add_column(&col).unwrap();
        let one = |sql: &str| m.sql().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        let (door, curtain) = (one("SELECT id FROM opening WHERE kind='door'"), one("SELECT id FROM curtain_wall"));
        let drawn = |hidden: &[(&str, i64)], cats: &[(&str, bool)]| {
            let spec = View3dSpec {
                name: "Axon".into(),
                style: "hidden_line".into(),
                hidden: hidden.iter().map(|(t, i)| (t.to_string(), *i)).collect(),
                categories: cats.iter().map(|(c, visible)| crate::CategoryRule { category: c.to_string(), visible: *visible, transparency: 0 }).collect(),
                ..Default::default()
            };
            let v = m.draw_view3d_spec(&spec, None).unwrap();
            move |t: &str, id: Option<i64>| v.count(|p| matches!(p, ViewPrim::Edge { table, element, .. } if *table == t && id.is_none_or(|i| i == *element)))
        };
        let all = drawn(&[], &[]);
        for t in ["wall", "slab", "opening", "col"] {
            assert!(all(t, None) > 0, "{t} is drawn");
        }
        assert_eq!(drawn(&[], &[("floor", false)])("slab", None), 0);
        assert_eq!(drawn(&[], &[("structure", false)])("col", None), 0);
        // a view kept before the structure had its own name
        assert_eq!(drawn(&[], &[("other", false)])("col", None), 0);
        assert!(drawn(&[], &[("other", false), ("structure", true)])("col", None) > 0);
        let no_doors = drawn(&[], &[("door", false)]);
        assert!(all("opening", Some(door)) > 0 && no_doors("opening", Some(door)) == 0 && no_doors("wall", None) > 0);
        assert_eq!(drawn(&[("opening", door)], &[])("opening", Some(door)), 0);
        assert_eq!(drawn(&[("wall", walls[0])], &[])("opening", Some(door)), 0, "a door goes with its wall");
        let inside = |hidden: &[(&str, i64)], more: bool| {
            let cats = [("wall", false), ("floor", false), ("curtain", more)];
            drawn(hidden, &cats)("curtain_wall", None)
        };
        assert!(inside(&[], true) > 0);
        assert_eq!(inside(&[("curtain", curtain)], true), 0);
        assert_eq!(inside(&[], false), 0);
    }

    fn furnished(n: usize) -> (crate::Model, Vec<i64>) {
        let mut m = crate::Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let def = "family Post\ncategory generic\nhost none\nextrude Shaft circle(0, 0, 50mm) z(0, 2m)\ntype \"A\"\n";
        let f = m.load_family_def(def, false).unwrap().family;
        let t = m.comp_type_id(f, "A").unwrap().unwrap();
        let at = |k: usize| crate::CompSpec::at(l, t, (k % 20) as f64, (k / 20) as f64);
        let ids = (0..n).map(|k| m.add_component(&at(k)).unwrap()).collect();
        (m, ids)
    }

    #[test]
    fn a_large_furnished_model_is_drawn_simpler_and_whole() {
        let (m, ids) = furnished(300);
        let spec = View3dSpec { name: "Axon".into(), style: "hidden_line".into(), ..Default::default() };
        let seen = |a: &super::Axon| {
            let of = |id: i64| a.view.count(|p| matches!(p, ViewPrim::Edge { table: "comp", element, .. } if *element == id));
            ids.iter().filter(|id| of(**id) > 0).count()
        };
        let free = m.axon(&spec, None, usize::MAX, false).unwrap();
        assert_eq!((free.simpler, free.view.prims.len()), (0, 0));
        let cap = ids.len() * (super::BOX_TRIS + 1);
        assert!(free.tris > 2 * cap, "{} triangles", free.tris);
        let less = m.axon(&spec, None, cap, true).unwrap();
        assert!(less.tris <= cap, "{} of {cap}", less.tris);
        assert!(less.simpler > ids.len() / 2, "{}", less.simpler);
        assert_eq!(seen(&less), ids.len(), "none is left out");
        // the word to the person costs no drawing and says the same
        assert_eq!(m.axon(&spec, None, cap, false).unwrap().simpler, less.simpler);
        // what lies outside of the section box costs nothing
        let boxed = View3dSpec { section_box: Some(([-0.5, -0.5, -1.0], [0.5, 0.5, 3.0])), ..spec };
        let one = m.axon(&boxed, None, cap, false).unwrap();
        assert!(one.simpler == 0 && one.tris > 0 && one.tris < free.tris / 10, "{} {}", one.simpler, one.tris);
    }

    #[test]
    fn a_drawing_of_a_view_stops_when_asked() {
        use ddc_geom::cancel;
        let (m, _) = furnished(60);
        let spec = View3dSpec { name: "Axon".into(), style: "hidden_line".into(), ..Default::default() };
        m.axon(&spec, None, usize::MAX, false).unwrap();
        let token = cancel::Token::new();
        let steps = std::rc::Rc::new(std::cell::Cell::new(0));
        let (n, t) = (steps.clone(), token.clone());
        let told = move |_: &'static str, _: usize, of: usize| {
            assert!(of >= 60, "{of}");
            n.set(n.get() + 1);
            if n.get() == 5 {
                t.cancel();
            }
        };
        let r = cancel::scope(&token, || cancel::listen(told, || m.axon(&spec, None, usize::MAX, true)));
        assert!(matches!(r, Err(crate::Error::Cancelled)));
        assert_eq!(steps.get(), 5, "no body after the stop");
    }

    #[test]
    fn a_drawing_of_a_view_shows_pipes_and_ducts() {
        use ddc_geom::mep::{Domain, Section, Shape, SystemKind};
        let mut m = crate::Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let s = m.add_mep_system("Water", SystemKind::ColdWater).unwrap();
        let mut sec = Section::new(Domain::Pipe, Shape::Round { d: 0.1 });
        sec.insulation = 0.04;
        let run = m.add_mep_run(&crate::RunSpec::new(s, l, sec, vec![(0., 0., 3.), (5., 0., 3.)])).unwrap();
        let lines = |hidden: &[(&str, i64)], shown: bool| {
            let spec = View3dSpec {
                name: "Axon".into(),
                style: "hidden_line".into(),
                hidden: hidden.iter().map(|(t, i)| (t.to_string(), *i)).collect(),
                categories: vec![crate::CategoryRule { category: "mep".into(), visible: shown, transparency: 0 }],
                ..Default::default()
            };
            let v = m.draw_view3d_spec(&spec, None).unwrap();
            let long = |p: &ViewPrim| matches!(p, ViewPrim::Edge { table: "mep_run", element, a, b, .. } if *element == run && (a.0 - b.0).hypot(a.1 - b.1) > 1.0);
            (v.count(|p| matches!(p, ViewPrim::Edge { table: "mep_run", .. })), v.count(long))
        };
        let (all, long) = lines(&[], true);
        assert!(all > 2, "{all}");
        assert_eq!(long, 2, "the outline of the jacket, no line along it");
        assert_eq!(lines(&[("mep", run)], true).0, 0);
        assert_eq!(lines(&[], false).0, 0);
    }

    #[test]
    fn a_saved_3d_view_draws_its_visible_edges_and_sits_on_a_sheet() {
        let (mut m, walls) = crate::sections::tests::house();
        // the default camera looks from the south-west: the south wall faces it
        let spec = View3dSpec { name: "Axon".into(), style: "hidden_line".into(), ..Default::default() };
        let id = m.add_view3d(&spec).unwrap();
        let v = m.draw_view3d(id).unwrap();
        assert!(on_wall(&v, walls[0]) >= 4, "{:?}", v.prims.len());
        assert!(v.bbox[2] - v.bbox[0] > 4.0 && v.bbox[3] - v.bbox[1] > 2.0, "{:?}", v.bbox);
        let mut hid = spec.clone();
        hid.hidden = vec![("wall".into(), walls[0])];
        m.update_view3d(id, &hid).unwrap();
        assert_eq!(on_wall(&m.draw_view3d(id).unwrap(), walls[0]), 0, "a hidden element draws nothing");
        m.update_view3d(id, &spec).unwrap();

        let s = m.add_sheet(&SheetDef::new("A-7", "Axon")).unwrap();
        let def = ViewportDef { sheet: s, view: ViewRef::View3d(id), scale: 100.0, center: (200.0, 150.0), crop: None, title: "Axon".into() };
        let vp = m.add_viewport(&def).unwrap();
        assert_eq!(m.viewport(vp).unwrap(), def);
        assert_eq!(m.placements(ViewRef::View3d(id)).unwrap(), vec![(vp, s)]);
        m.assert_integrity();
        assert!(m.add_viewport(&ViewportDef { view: ViewRef::View3d(id + 1000), ..def.clone() }).is_err());
        // the viewport goes with its view, and comes back with it
        m.delete_view3d(id).unwrap();
        assert!(m.viewports(s).unwrap().is_empty());
        m.assert_integrity();
        m.undo().unwrap();
        assert_eq!(m.viewport(vp).unwrap(), def);
        m.assert_integrity();
    }
}
