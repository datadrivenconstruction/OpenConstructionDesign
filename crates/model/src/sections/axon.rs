// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A saved 3D view as a sheet drawing: the parallel projection along its camera direction with
//! hidden lines removed, from the same bodies the sections draw.

use ddc_geom::csg::Body;
use ddc_geom::section::axon::{axon_lines, prism_body, ViewDir};
use ddc_geom::{v2, Tol};

use std::collections::BTreeSet;

use super::Stock;
use crate::views::{LineClass, PlanView, ViewPrim};
use crate::{ElKey, Error, Model, View3dSpec};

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
        let id = &spec.name;
        let v = ViewDir::orbit(spec.camera.yaw, spec.camera.pitch)
            .ok_or_else(|| Error::Invalid(format!("3D view {id}: camera angles are not numbers")))?;
        let stock = self.view_stock()?;
        let off = |table: &str, el: i64| {
            spec.hidden.iter().any(|(t, i)| t == table && *i == el)
                || spec.categories.iter().any(|c| !c.visible && c.category == table)
        };
        let clip = spec.section_box.map(|(a, b)| {
            let ring = vec![v2(a[0], a[1]), v2(b[0], a[1]), v2(b[0], b[1]), v2(a[0], b[1])];
            ddc_geom::mass::extrude(&ring, a[2], b[2] - a[2])
        });
        let mut items: Vec<(&'static str, i64, Body)> = vec![];
        for (table, el, b) in bodies(&stock) {
            if off(table, el) || only.is_some_and(|o| !o.contains(&(table.to_string(), el))) {
                continue;
            }
            let b = match &clip {
                Some(c) => b.intersect(c, Tol::default()),
                None => b,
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
        Ok(PlanView { prims, bbox: if bb[0].is_finite() { bb } else { [0.0; 4] } })
    }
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
    for (table, el, _, m) in s.stairs.iter().chain(&s.plants) {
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

    fn on_wall(v: &crate::views::PlanView, wall: i64) -> usize {
        v.count(|p| matches!(p, ViewPrim::Edge { table: "wall", element, .. } if *element == wall))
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
