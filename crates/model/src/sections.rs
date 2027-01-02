// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Sections and elevations: view definitions in `view_def` (journal, undo), assembly of
//! the model's prisms and output of the same `ViewPrim` primitives as the plan, in
//! (s, z) coordinates: s is along the view line from `a`, z is the absolute level, m.

use ddc_geom::section::{self, ArcVoid, Frame, Prism, Void, Zfn};
use ddc_geom::{v2, Tol, V2};
use rusqlite::{params, Connection, OptionalExtension};

use crate::curtain::PanelKind;
use crate::ops::Inv;
use crate::perf::timed;
use crate::views::{load_walls, GridAxis, LineClass, PlanView, Side, ViewPrim};
use crate::{Error, Model};

type P = (f64, f64);

/// Width of an opening-frame member in the wall plane, m.
/// Depth (along the view normal) at which a body spanning `lo..hi` is cut: 0 when the plane
/// crosses it; a hair behind the plane when the plane lies on its near face (a section on a
/// ridge, a joint or a face still cuts what is behind it); None when it is not cut.
pub(crate) fn cut_depth(lo: f64, hi: f64) -> Option<f64> {
    const HAIR: f64 = 1e-4;
    if lo.abs() <= HAIR && hi > 2.0 * HAIR {
        Some(lo.max(0.0) + HAIR)
    } else if lo < 0.0 && hi > 0.0 {
        Some(0.0)
    } else {
        None
    }
}

pub const FRAME_W: f64 = 0.05;
/// Maximum frame depth (across the wall thickness), m.
pub const FRAME_D: f64 = 0.1;
pub const LEAF_T: f64 = 0.04;
pub const GLASS_T: f64 = 0.024;
/// Curtain-wall panel thickness, the same as for the curtain-wall solid.
pub const PANEL_T: f64 = 0.025;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewKind {
    Section,
    Elevation,
}

impl ViewKind {
    fn as_str(self) -> &'static str {
        match self {
            ViewKind::Section => "section",
            ViewKind::Elevation => "elevation",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "section" => Some(ViewKind::Section),
            "elevation" => Some(ViewKind::Elevation),
            _ => None,
        }
    }
}

/// A section or elevation: line a→b, looking to the left of the direction (reverse with `flipped`),
/// `depth` is the view depth; with `far_clip` everything beyond it is clipped.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionSpec {
    pub kind: ViewKind,
    pub name: String,
    pub a: P,
    pub b: P,
    pub depth: f64,
    pub far_clip: bool,
    /// Jogs of a stepped section: from this length along a→b on, the plane stands so far to the
    /// left of the line, m. Empty for a straight one.
    pub steps: Vec<P>,
}

impl SectionSpec {
    /// The same view, looking in the opposite direction.
    pub fn flipped(&self) -> Self {
        let mut s = self.clone();
        match s.steps.is_empty() {
            true => std::mem::swap(&mut s.a, &mut s.b),
            false => crate::section_steps::flip(&mut s),
        }
        s
    }
}

/// Elevation names by compass side (looking toward the model centre).
pub const COMPASS: [&str; 4] = ["North", "South", "East", "West"];

fn check(s: &SectionSpec) -> Result<(), Error> {
    let l = ((s.b.0 - s.a.0).powi(2) + (s.b.1 - s.a.1).powi(2)).sqrt();
    let ok = [s.a.0, s.a.1, s.b.0, s.b.1, s.depth]
        .iter()
        .all(|v| v.is_finite());
    if !ok || l < 1e-6 || s.depth <= 0.0 {
        return Err(Error::Invalid(
            "view line must be longer than 1e-6 m, depth positive".into(),
        ));
    }
    crate::section_steps::check(s)
}

fn read(db: &Connection, id: i64) -> Result<Option<SectionSpec>, Error> {
    let r = db
        .query_row(
            "SELECT kind,name,ax,ay,bx,by,depth,far_clip FROM view_def WHERE id=?1 AND kind<>'view3d'",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    (r.get(2)?, r.get(3)?),
                    (r.get(4)?, r.get(5)?),
                    r.get(6)?,
                    r.get::<_, i64>(7)? != 0,
                ))
            },
        )
        .optional()?;
    let Some((k, name, a, b, depth, far_clip)) = r else {
        return Ok(None);
    };
    let kind = ViewKind::parse(&k).ok_or_else(|| Error::Invalid(format!("view kind {k}")))?;
    Ok(Some(SectionSpec {
        kind,
        name,
        a,
        b,
        depth,
        far_clip,
        steps: crate::section_steps::read(db, id),
    }))
}

fn insert(db: &Connection, s: &SectionSpec) -> Result<i64, Error> {
    db.execute(
        "INSERT INTO view_def(kind,name,ax,ay,bx,by,depth,far_clip) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            s.kind.as_str(),
            s.name,
            s.a.0,
            s.a.1,
            s.b.0,
            s.b.1,
            s.depth,
            i64::from(s.far_clip)
        ],
    )?;
    Ok(db.last_insert_rowid())
}

impl Model {
    pub fn add_view_def(&mut self, s: &SectionSpec) -> Result<i64, Error> {
        check(s)?;
        self.op("view_def_add", |db| {
            let id = insert(db, s)?;
            // a project may still hold the settings of a view deleted earlier under this id
            let left = crate::view_gfx::drop_view(db, Inv::default(), crate::phases::ViewKey::Section(id))?;
            let steps = crate::section_steps::write(db, id, &s.steps)?;
            Ok((id, id, Inv::default().delete("view_def", "id", id).then(steps).then(left)))
        })
    }

    pub fn update_view_def(&mut self, id: i64, s: &SectionSpec) -> Result<(), Error> {
        check(s)?;
        self.op("view_def_update", |db| {
            if read(db, id)?.is_none() {
                return Err(Error::Invalid(format!("no such view {id}")));
            }
            let inv = Inv::default().restore(db, "view_def", "id", id)?;
            let n = db.execute(
                "UPDATE view_def SET kind=?2,name=?3,ax=?4,ay=?5,bx=?6,by=?7,depth=?8,far_clip=?9 WHERE id=?1 AND kind<>'view3d'",
                params![
                    id,
                    s.kind.as_str(),
                    s.name,
                    s.a.0,
                    s.a.1,
                    s.b.0,
                    s.b.1,
                    s.depth,
                    i64::from(s.far_clip)
                ],
            )?;
            if n == 0 {
                return Err(Error::Invalid(format!("no such view {id}")));
            }
            let inv = inv.then(crate::section_steps::write(db, id, &s.steps)?);
            Ok(((), id, inv))
        })
    }

    pub fn delete_view_def(&mut self, id: i64) -> Result<(), Error> {
        self.op("view_def_delete", |db| {
            // a 3D view is deleted by its own call (with a description in `prop`)
            if read(db, id)?.is_none() {
                return Err(Error::Invalid(format!("no such view {id}")));
            }
            let inv = Inv::default().restore(db, "view_def", "id", id)?;
            if db.execute("DELETE FROM view_def WHERE id=?1 AND kind<>'view3d'", [id])? == 0 {
                return Err(Error::Invalid(format!("no such view {id}")));
            }
            let inv = crate::datum_view::drop_for_view(db, inv, &format!("section:{id}"))?;
            let inv = crate::annot_text::drop_view(db, inv, crate::AnnoView::Section(id))?;
            let inv = crate::annot::drop_section_tags(db, inv, id)?;
            let inv = crate::drawq::drop_crops(db, inv, crate::phases::ViewKey::Section(id))?;
            let inv = crate::view_gfx::drop_view(db, inv, crate::phases::ViewKey::Section(id))?;
            let inv = inv.then(crate::section_steps::write(db, id, &[])?);
            // the view's viewports on sheets are removed with it
            let inv = inv.then(crate::sheets::drop_viewports(db, "view_def", id)?);
            Ok(((), id, inv))
        })
    }

    pub fn view_def(&self, id: i64) -> Result<SectionSpec, Error> {
        read(&self.db, id)?.ok_or_else(|| Error::Invalid(format!("no such view {id}")))
    }

    /// All sections and elevations in ascending id order.
    pub fn view_defs(&self) -> Result<Vec<(i64, SectionSpec)>, Error> {
        let ids: Vec<i64> = {
            // saved 3D views (kind = 'view3d') live in the same table, see views3d
            let mut st = self
                .db
                .prepare("SELECT id FROM view_def WHERE kind<>'view3d' ORDER BY id")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        ids.into_iter()
            .map(|id| Ok((id, self.view_def(id)?)))
            .collect()
    }

    /// Four elevations by the model's plan extent with offset `margin`; elevations with the same
    /// names are not duplicated. One journal operation. Returns the ids of the created ones.
    pub fn add_compass_elevations(&mut self, margin: f64) -> Result<Vec<i64>, Error> {
        let have: Vec<String> = self
            .view_defs()?
            .into_iter()
            .filter(|(_, s)| s.kind == ViewKind::Elevation)
            .map(|(_, s)| s.name)
            .collect();
        let specs: Vec<SectionSpec> = self
            .compass_elevation_specs(margin)?
            .into_iter()
            .filter(|s| !have.iter().any(|h| *h == s.name))
            .collect();
        if specs.is_empty() {
            return Ok(vec![]);
        }
        self.op("view_def_add", |db| {
            let mut ids = vec![];
            let mut inv = Inv::default();
            for s in &specs {
                let id = insert(db, s)?;
                inv = crate::view_gfx::drop_view(db, inv, crate::phases::ViewKey::Section(id))?;
                inv = inv.then(Inv::default().delete("view_def", "id", id));
                ids.push(id);
            }
            let first = ids[0];
            Ok((ids, first, inv))
        })
    }

    /// Stair bodies for sections and elevations: (table, id, material, mesh), by id.
    #[allow(clippy::type_complexity)]
    fn stair_bodies(
        &self,
    ) -> Result<Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>, Error> {
        let ids: Vec<i64> = {
            let mut st = self.db.prepare("SELECT id FROM stair ORDER BY id")?;
            let v = st
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut out = vec![];
        for id in ids {
            // a stair whose levels no longer resolve is left out of the view, not an error
            for m in self.stair_meshes(id).unwrap_or_default() {
                out.push(("stair", id, "concrete".to_string(), m));
            }
        }
        Ok(out)
    }

    /// The four compass elevations around the plan extent with `margin`, named by `COMPASS`;
    /// nothing is stored. Empty for a model with nothing in plan.
    pub fn compass_elevation_specs(&self, margin: f64) -> Result<Vec<SectionSpec>, Error> {
        Ok(match self.plan_bbox()? {
            Some(bb) => compass_elevations_around(bb, margin),
            None => vec![],
        })
    }
}

/// The four compass elevations around the plan extent `bb` [x0, y0, x1, y1] with `margin`.
pub fn compass_elevations_around(bb: [f64; 4], margin: f64) -> Vec<SectionSpec> {
    let m = margin.max(0.0);
    let (x0, y0, x1, y1) = (bb[0] - m, bb[1] - m, bb[2] + m, bb[3] + m);
    let depth = (x1 - x0).max(y1 - y0) + m;
    // The view looks left of a→b: north faces south, south faces north, east faces west, west faces east.
    let lines = [
        ((x1, y1), (x0, y1)),
        ((x0, y0), (x1, y0)),
        ((x1, y0), (x1, y1)),
        ((x0, y1), (x0, y0)),
    ];
    COMPASS
        .iter()
        .zip(lines)
        .map(|(n, (a, b))| SectionSpec {
            kind: ViewKind::Elevation,
            name: n.to_string(),
            a,
            b,
            depth,
            far_clip: false,
            steps: vec![],
        })
        .collect()
}

/// Everything a section or an elevation looks at, the same for every view of one model state.
pub(crate) struct Stock {
    sc: Scene,
    stairs: Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>,
    plants: Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>,
    comps: [std::sync::OnceLock<Comps>; 3],
    stored: Vec<(i64, ddc_geom::mesh::Mesh)>,
    solids: Vec<(i64, String, std::sync::Arc<ddc_geom::mesh::Mesh>)>,
    bodies: ViewBodies,
    /// Frames, leaves and panes in leaning walls.
    infill: Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>,
    site: std::collections::HashSet<(&'static str, i64)>,
    front: std::sync::OnceLock<front::Front>,
}

/// Components at one detail level and the scene prisms drawn beside them; None: all of them.
#[derive(Default)]
struct Comps {
    bodies: crate::comp_seen::CompBodies,
    rest: Option<Drawn>,
    /// Openings a component fills.
    filled: std::collections::HashSet<i64>,
}

/// Prisms with the voids of arc walls and (element, material, table), as in [`Scene`].
struct Drawn {
    prisms: Vec<Prism>,
    arcs: Vec<Vec<ArcVoid>>,
    meta: Vec<(i64, String, &'static str)>,
}

/// Bodies drawn from their own geometry in a view: walls and slabs cut by joints (per layer) and
/// structural members, roofs, forms.
struct ViewBodies {
    parts: Vec<(&'static str, i64, Vec<(i64, ddc_geom::csg::Body)>)>,
    structural: Vec<(&'static str, i64, ddc_geom::mesh::Mesh)>,
}

impl Stock {
    /// The stock of only the elements in `only`, its components still to be gathered.
    fn only(&self, only: &std::collections::BTreeSet<crate::ElKey>) -> Stock {
        let has = |t: &str, id: i64| only.contains(&(t.to_string(), id));
        let keep: Vec<usize> = (0..self.sc.prisms.len()).filter(|&k| has(self.sc.meta[k].2, self.sc.meta[k].0)).collect();
        let sc = Scene {
            prisms: keep.iter().map(|&k| self.sc.prisms[k].clone()).collect(),
            arcs: keep.iter().filter_map(|&k| self.sc.arcs.get(k).cloned()).collect(),
            meta: keep.iter().map(|&k| self.sc.meta[k].clone()).collect(),
            levels: self.sc.levels.clone(),
            rooms: vec![],
            infill: vec![],
        };
        let bodies = |v: &Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>| v.iter().filter(|b| has(b.0, b.1)).cloned().collect();
        Stock {
            sc,
            stairs: bodies(&self.stairs),
            plants: bodies(&self.plants),
            infill: bodies(&self.infill),
            comps: Default::default(),
            stored: self.stored.iter().filter(|s| has("mesh", s.0)).cloned().collect(),
            solids: self.solids.iter().filter(|s| has("solid", s.0)).cloned().collect(),
            bodies: ViewBodies {
                parts: self.bodies.parts.iter().filter(|p| has(p.0, p.1)).cloned().collect(),
                structural: self.bodies.structural.iter().filter(|b| has(b.0, b.1)).cloned().collect(),
            },
            site: self.site.iter().filter(|s| has(s.0, s.1)).copied().collect(),
            front: Default::default(),
        }
    }
}

impl Model {
    /// The [`Stock`] of the model as it stands, gathered once per model state.
    fn view_stock(&self) -> Result<std::sync::Arc<Stock>, Error> {
        self.kept_stock(|| timed("section.bodies", || {
            let mut sc = self.scene()?;
            Ok(Stock {
                infill: std::mem::take(&mut sc.infill),
                sc,
                stairs: self.stair_bodies()?,
                plants: self.plant_bodies().unwrap_or_default(),
                comps: Default::default(),
                stored: crate::mesh_edit::stored_meshes(&self.db)?,
                solids: crate::solids::view_meshes(&self.db)?,
                bodies: self.view_bodies()?,
                site: self.site_elements()?,
                front: Default::default(),
            })
        }))
    }

    /// Components of the views at detail `lod`, gathered once per model state. Two kinds of prism
    /// give way: the plain frame of an opening a component fills, and the uncut body of a wall or
    /// a slab drawn from its cut parts, which would cover what stands in the cut.
    fn view_comps<'a>(&self, stock: &'a Stock, lod: crate::Lod) -> &'a Comps {
        stock.comps[lod as usize].get_or_init(|| timed("section.bodies.components", || self.comps_in(stock, self.comp_bodies(lod).unwrap_or_default())))
    }

    /// The stock of only the elements in `only` with their components at detail `lod`.
    fn stock_only(&self, all: &Stock, only: &std::collections::BTreeSet<crate::ElKey>, lod: crate::Lod) -> Stock {
        let mut part = all.only(only);
        let bodies = self.view_comps(all, lod).bodies.only(|id| only.contains(&("comp".to_string(), id)));
        let comps = self.comps_in(&part, bodies);
        part.comps[lod as usize] = comps.into();
        part
    }

    /// `bodies` and the prisms of `stock` that stay beside them.
    fn comps_in(&self, stock: &Stock, bodies: crate::comp_seen::CompBodies) -> Comps {
        let shown = bodies.ids();
        let filled: std::collections::HashSet<i64> = self
            .db
            .prepare_cached("SELECT opening, comp FROM opening_comp")
            .and_then(|mut st| {
                let v = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?.collect::<Result<Vec<_>, _>>();
                v
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, c)| shown.contains(c))
            .map(|(o, _)| o)
            .collect();
        let cut: std::collections::HashSet<(&str, i64)> = stock.bodies.parts.iter().filter(|p| !p.2.is_empty()).map(|p| (p.0, p.1)).collect();
        let sc = &stock.sc;
        let stays = |m: &(i64, String, &'static str)| !((m.2 == "opening" && filled.contains(&m.0)) || cut.contains(&(m.2, m.0)));
        let rest = (!sc.meta.iter().all(stays)).then(|| {
            let keep: Vec<usize> = (0..sc.meta.len()).filter(|&k| stays(&sc.meta[k])).collect();
            Drawn {
                prisms: keep.iter().map(|&k| sc.prisms[k].clone()).collect(),
                arcs: keep.iter().map(|&k| sc.arcs[k].clone()).collect(),
                meta: keep.iter().map(|&k| sc.meta[k].clone()).collect(),
            }
        });
        Comps { bodies, rest, filled }
    }

    fn view_bodies(&self) -> Result<ViewBodies, Error> {
        let mut parts = vec![];
        let mut bulk = crate::mass::Bulk::many();
        let mut own = self.cut_elements()?;
        // a prism cannot lean: such a wall is drawn from its body
        for id in crate::walls::leaning_ids(&self.db, i64::MIN, i64::MAX)? {
            if !own.iter().any(|(k, i)| k == "wall" && *i == id) {
                own.push(("wall".into(), id));
            }
        }
        for (k, id) in own {
            if k != "wall" && k != "slab" {
                continue;
            }
            let table: &'static str = if k == "wall" { "wall" } else { "slab" };
            // the uncut prisms stay when the cut cannot be built
            if let Ok(p) = self.joined_parts_with(table, id, &mut bulk) {
                parts.push((table, id, p));
            }
        }
        let structural = self
            .struct_bodies(None)?
            .into_iter()
            .map(|(kind, id, mesh, _)| (if kind == "column" { "col" } else { kind }, id, mesh))
            .collect();
        Ok(ViewBodies { parts, structural })
    }

    /// Full plan extent: the outlines of all scene solids (wall thickness, arcs, slabs, mullions).
    pub fn plan_bbox(&self) -> Result<Option<[f64; 4]>, Error> {
        self.plan_bbox_but(&std::collections::HashSet::new())
    }

    /// [`Model::plan_bbox`] of the building: without its site elements ([`Model::site_elements`]).
    pub fn building_bbox(&self) -> Result<Option<[f64; 4]>, Error> {
        self.plan_bbox_but(&self.site_elements()?)
    }

    /// The plan box of every body of the building, in axes turned by `turn`: scene solids and
    /// stored solids, without site elements. A stored solid is known by its model box only.
    pub fn building_boxes(&self, turn: f64) -> Result<Vec<[f64; 4]>, Error> {
        let site = self.site_elements()?;
        let none = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        let over = |b: [f64; 4], p: (f64, f64)| {
            let p = crate::views_axes::turned(p, -turn);
            [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
        };
        let mut out: Vec<[f64; 4]> = self.scene()?.prisms.iter().map(|p| p.rings.iter().flatten().map(|q| (q.x, q.y)).fold(none, over)).collect();
        let mut st = self.db.prepare("SELECT q.solid, q.x0, q.y0, q.x1, q.y1 FROM solid_qty q JOIN solid s ON s.id = q.solid WHERE s.void = 0 ORDER BY q.solid")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, [r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?])))?;
        for row in rows {
            let (id, b) = row?;
            if !site.contains(&("solid", id)) {
                out.push([(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].into_iter().fold(none, over));
            }
        }
        out.retain(|b| b.iter().all(|v| v.is_finite()));
        Ok(out)
    }

    pub(crate) fn plan_bbox_but(&self, site: &std::collections::HashSet<(&'static str, i64)>) -> Result<Option<[f64; 4]>, Error> {
        let sc = self.scene()?;
        let mut bb = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for p in sc.prisms.iter().flat_map(|p| p.rings.iter().flatten()) {
            bb = [
                bb[0].min(p.x),
                bb[1].min(p.y),
                bb[2].max(p.x),
                bb[3].max(p.y),
            ];
        }
        // solids (scripted members, plates, free forms) by their stored extent
        let mut st = self.db.prepare(
            "SELECT MIN(q.x0), MIN(q.y0), MAX(q.x1), MAX(q.y1) FROM solid_qty q JOIN solid s ON s.id = q.solid WHERE s.void = 0",
        )?;
        let ext: Option<[f64; 4]> = st.query_row([], |r| {
            Ok(match (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?) {
                (Some(a), Some(b), Some(c), Some(d)) => Some([a, b, c, d]),
                _ => None,
            })
        })?;
        if let Some(e) = ext.filter(|_| !site.iter().any(|k| k.0 == "solid")) {
            bb = [bb[0].min(e[0]), bb[1].min(e[1]), bb[2].max(e[2]), bb[3].max(e[3])];
        } else if ext.is_some() {
            let mut st = self.db.prepare(
                "SELECT q.solid, q.x0, q.y0, q.x1, q.y1 FROM solid_qty q JOIN solid s ON s.id = q.solid WHERE s.void = 0",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, [r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?, r.get::<_, f64>(4)?])))?;
            for row in rows {
                let (id, e): (i64, [f64; 4]) = row?;
                if !site.contains(&("solid", id)) {
                    bb = [bb[0].min(e[0]), bb[1].min(e[1]), bb[2].max(e[2]), bb[3].max(e[3])];
                }
            }
        }
        Ok(bb[0].is_finite().then_some(bb))
    }

    /// Outside faces of the walls in plan, as the overall dimensions measure them; None: no walls.
    pub fn walls_extent(&self) -> Result<Option<[f64; 4]>, Error> {
        let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for (_, _, pts, _) in self.plan_solids()?.into_iter().filter(|s| s.0 == "wall") {
            for p in pts {
                bb = [bb[0].min(p.x), bb[1].min(p.y), bb[2].max(p.x), bb[3].max(p.y)];
            }
        }
        Ok(bb[0].is_finite().then_some(bb))
    }

    /// Scene solids in plan (walls with their thickness and arcs, slabs, curtain walls, stairs):
    /// element table and id, outline points, and the highest point of the top, m.
    pub(crate) fn plan_solids(&self) -> Result<Vec<(&'static str, i64, Vec<V2>, f64)>, Error> {
        let sc = self.scene()?;
        Ok(sc
            .prisms
            .iter()
            .zip(&sc.meta)
            .map(|(p, (el, _, t))| {
                let pts: Vec<V2> = p.rings.iter().flatten().copied().collect();
                let top = pts
                    .iter()
                    .map(|&q| zfn_at(&p.top, q))
                    .fold(f64::NEG_INFINITY, f64::max);
                (*t, *el, pts, top)
            })
            .collect())
    }

    /// Solids of shapes, columns, beams, roofs and walls/slabs cut by joints, in a section:
    /// the plane cut and the edges in the view depth (prisms of the cut elements are replaced).
    fn cut_section_prims(
        &self,
        prims: &mut Vec<ViewPrim>,
        a: V2,
        u: V2,
        depth: f64,
        is_cut: bool,
        grow: &mut dyn FnMut(V2),
        pre: &ViewBodies,
        occ: &ddc_geom::section::Occluders,
    ) -> Result<(), Error> {
        let ViewBodies { parts: cut_parts, structural } = pre;
        let mut bodies: Vec<(&'static str, i64, String, ddc_geom::csg::Body)> = vec![];
        for (table, id, parts) in cut_parts {
            let table = *table;
            let fallback = prims
                .iter()
                .find_map(|p| match p {
                    ViewPrim::SectionCut {
                        table: t,
                        element,
                        material,
                        ..
                    } if *t == table && element == id => Some(material.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| "concrete".into());
            // each layer keeps its own material in the cut
            let sql = if table == "wall" {
                "SELECT l.pos,l.material FROM wall_type_layer l JOIN wall w ON w.wtype=l.wtype                  WHERE w.id=?1"
            } else {
                "SELECT l.pos,l.material FROM slab_type_layer l JOIN slab s ON s.stype=l.stype                  WHERE s.id=?1"
            };
            let mats: Vec<(i64, String)> = self
                .db
                .prepare(sql)?
                .query_map([*id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            prims.retain(|p| match p {
                ViewPrim::SectionCut {
                    table: t, element, ..
                }
                | ViewPrim::Edge {
                    table: t, element, ..
                } => !(*t == table && element == id),
                _ => true,
            });
            for (pos, b) in parts {
                let mat = mats
                    .iter()
                    .find(|m| m.0 == *pos)
                    .map_or_else(|| fallback.clone(), |m| m.1.clone());
                bodies.push((table, *id, mat, b.clone()));
            }
        }
        for (table, id, mesh) in structural {
            let mat = if *table == "mass" { "mass" } else { "concrete" };
            bodies.push((
                *table,
                *id,
                mat.into(),
                ddc_geom::csg::Body::from_mesh(mesh, 0),
            ));
        }
        let n = v2(-u.y, u.x);
        let c = n.dot(a);
        let to = |p: ddc_geom::V3| v2((v2(p.x, p.y) - a).dot(u), p.z);
        // the hidden lines of thousands of members are the long part of a view of a frame
        let seen: Vec<Vec<(V2, V2)>> = ddc_geom::layered::par_map(&bodies, |(_, _, _, b)| {
            let mut out = vec![];
            for (p, q) in b.feature_edges(1e-7, 0.966) {
                // an edge that runs through the plane or past the depth shows the part between
                let w = |p: ddc_geom::V3| n.dot(v2(p.x, p.y)) - c;
                let near = if is_cut { -1e-9 } else { f64::NEG_INFINITY };
                let Some((p, q)) = crate::mesh_edit::clip(p, q, &w, near, depth) else { continue };
                out.extend(occ.visible(to(p), to(q), w(p), w(q)));
            }
            out
        });
        for ((table, id, mat, b), seen) in bodies.into_iter().zip(seen) {
            let Some((lo, hi)) = b.bbox() else { continue };
            let ws = [lo.x, hi.x].map(|x| [lo.y, hi.y].map(|y| n.dot(v2(x, y)) - c));
            let (w0, w1) = ws
                .iter()
                .flatten()
                .fold((f64::MAX, f64::MIN), |(p, q), v| (p.min(*v), q.max(*v)));
            if w1 < 0.0 || w0 > depth {
                continue;
            }
            let at = cut_depth(w0, w1);
            let crossed = at.is_some();
            if let (true, Some(d)) = (is_cut, at) {
                for r in ddc_geom::mass::vertical_rings(&b, a + n * d, u) {
                    r.iter().for_each(|p| grow(*p));
                    prims.push(ViewPrim::SectionCut {
                        table,
                        element: id,
                        material: mat.clone(),
                        rings: r.iter().map(|p| (p.x, p.y)).collect(),
                        holes: vec![],
                    });
                }
            }
            let class = if !is_cut || crossed {
                LineClass::Projection
            } else {
                LineClass::Beyond
            };
            for (x, y) in seen {
                grow(x);
                grow(y);
                prims.push(ViewPrim::Edge {
                    table,
                    element: id,
                    class,
                    a: (x.x, x.y),
                    b: (y.x, y.y),
                });
            }
        }
        Ok(())
    }

    /// The saved section/elevation `id` built from only the elements in `only`, without the
    /// building's annotations.
    pub fn draw_view_def_only(&self, id: i64, grids: &[GridAxis], only: &std::collections::BTreeSet<crate::ElKey>) -> Result<PlanView, Error> {
        let lod = self.view_lod(crate::phases::ViewKey::Section(id))?;
        let mut v = self.section_view_only_at(&self.view_def(id)?, grids, only, lod)?;
        self.hide_in_drawing(crate::phases::ViewKey::Section(id), &mut v.prims)?;
        v.dims = self.chain_style(crate::phases::ViewKey::Section(id))?;
        Ok(v)
    }

    /// The view of a saved section/elevation.
    pub fn draw_view_def(&self, id: i64, grids: &[GridAxis]) -> Result<PlanView, Error> {
        let mut v = self.section_view_annotated(id, grids)?;
        self.add_section_tags(id, &mut v.prims)?;
        self.hide_in_drawing(crate::phases::ViewKey::Section(id), &mut v.prims)?;
        Ok(v)
    }

    /// The drawing of a saved section with its annotations, before its tags and hides.
    pub(crate) fn section_view_annotated(&self, id: i64, grids: &[GridAxis]) -> Result<PlanView, Error> {
        let lod = self.view_lod(crate::phases::ViewKey::Section(id))?;
        let mut v = self.section_view_at(&self.view_def(id)?, grids, lod)?;
        let annos = crate::annot_text::view_prims(self, crate::AnnoView::Section(id))?;
        // a height chain drawn on the view replaces the storey chain the section makes itself
        let own = |p: &ViewPrim| matches!(p, ViewPrim::Anno { item } if item.shape.dims_vertical() == Some(true));
        if annos.iter().any(own) {
            v.prims.retain(|p| !matches!(p, ViewPrim::Dim { side: Side::West, .. }));
        }
        v.prims.extend(annos);
        v.dims = self.chain_style(crate::phases::ViewKey::Section(id))?;
        Ok(v)
    }

    /// Section/elevation: cuts (hatching by material), visible edges (projection for elements
    /// crossed by the plane, otherwise those beyond it; for an elevation everything is projection),
    /// levels with elevations, axes crossing the view line, the storey-height chain, and room
    /// tags on the section line. Components at the detail level of the saved view of that name.
    pub fn section_view(&self, spec: &SectionSpec, grids: &[GridAxis]) -> Result<PlanView, Error> {
        let saved = self.saved_view(spec)?;
        let mut v = self.section_view_at(spec, grids, self.lod_of(saved)?)?;
        v.dims = saved.map_or(Ok(None), |s| self.chain_style(s))?;
        Ok(v)
    }

    /// Curtain panels hidden by hand in the saved view of `spec`: (wall, cell).
    fn hidden_panels(&self, spec: &SectionSpec) -> Result<std::collections::BTreeSet<(i64, usize)>, Error> {
        let Some(v) = self.saved_view(spec)? else { return Ok(Default::default()) };
        let rows = self.view_hidden(v)?.into_iter();
        Ok(rows.filter_map(|(t, wall)| Some((wall, t.strip_prefix("panel.")?.parse().ok()?))).collect())
    }

    /// Indices of the prisms that stay: a wall's panel prisms follow its cells in order, past the
    /// cells the scene leaves out; its mullions are named apart.
    fn without_panels(
        &self,
        meta: &[(i64, String, &'static str)],
        gone: &std::collections::BTreeSet<(i64, usize)>,
    ) -> Result<Vec<usize>, Error> {
        let mut cells = std::collections::HashMap::new();
        let mut gone = gone.clone();
        for wall in gone.clone().iter().map(|g| g.0).collect::<std::collections::BTreeSet<_>>() {
            let l = self.curtain_layout(wall)?;
            // a merged door is one body: hidden by any of its cells
            for g in &l.merged {
                if g.iter().any(|&k| gone.contains(&(wall, k))) {
                    gone.insert((wall, g[0]));
                }
            }
            let (whole, taken, _) = bodies(&l);
            let drawn: Vec<usize> = l
                .layout
                .cells
                .iter()
                .enumerate()
                .filter(|(k, c)| !taken.contains(k) && {
                    let c = whole.get(k).unwrap_or(c);
                    let along = v2(c.corners[1].x - c.corners[0].x, c.corners[1].y - c.corners[0].y);
                    l.panels.get(*k).map(|p| p.kind).unwrap_or_default() != PanelKind::Empty
                        && along.len() > 1e-9
                        && c.net_area > 1e-9
                })
                .map(|(k, _)| k)
                .collect();
            cells.insert(wall, drawn.into_iter());
        }
        let mut keep = vec![];
        for (i, m) in meta.iter().enumerate() {
            let panel = m.2 == "curtain_wall" && m.1 != "Mullion";
            let cell = if panel { cells.get_mut(&m.0).and_then(Iterator::next) } else { None };
            if cell.is_none_or(|k| !gone.contains(&(m.0, k))) {
                keep.push(i);
            }
        }
        Ok(keep)
    }

    /// The saved view of that kind and name.
    fn saved_view(&self, spec: &SectionSpec) -> Result<Option<crate::phases::ViewKey>, Error> {
        let saved: Option<i64> = self
            .db
            .prepare_cached("SELECT id FROM view_def WHERE kind=?1 AND name=?2 ORDER BY id LIMIT 1")?
            .query_row(params![spec.kind.as_str(), spec.name], |r| r.get(0))
            .optional()?;
        Ok(saved.map(crate::phases::ViewKey::Section))
    }

    fn lod_of(&self, saved: Option<crate::phases::ViewKey>) -> Result<crate::Lod, Error> {
        saved.map_or(Ok(crate::Lod::Medium), |v| self.view_lod(v))
    }

    fn section_view_at(&self, spec: &SectionSpec, grids: &[GridAxis], lod: crate::Lod) -> Result<PlanView, Error> {
        check(spec)?;
        let key = || {
            let SectionSpec { kind, name: _, a, b, depth, far_clip, steps } = spec;
            format!("{kind:?} {a:?} {b:?} {depth:?} {far_clip} {steps:?} {lod:?} {grids:?}")
        };
        let gone = self.hidden_panels(spec)?;
        let key = || format!("{} {gone:?}", key());
        self.kept_view(crate::changes::Drawn::Bodies, key, || {
            let straight = |s: &SectionSpec, g: &[GridAxis]| self.section_view_within(s, g, crate::mesh_edit::VIEW_TRIS, lod);
            match spec.steps.is_empty() {
                true => straight(spec, grids),
                false => crate::section_steps::view(spec, grids, straight),
            }
        })
    }

    /// Bodies a section or an elevation cannot show in full, because the stored meshes and the
    /// solids of the model pass the triangles of one view: meshes left out, and solids that are
    /// drawn but hide nothing behind them.
    pub fn view_overload(&self) -> Result<usize, Error> {
        self.view_overload_within(crate::mesh_edit::VIEW_TRIS)
    }

    fn view_overload_within(&self, cap: usize) -> Result<usize, Error> {
        let (used, out) = crate::mesh_edit::stored_load(&self.db)?;
        let solids = crate::solids::view_meshes(&self.db)?;
        Ok(out + solids.iter().zip(hiding_solids(&solids, cap.saturating_sub(used))).filter(|(s, h)| !h && !see_through(&s.1)).count())
    }

    /// [`Model::section_view`] with at most `cap` triangles of meshes and solids in the
    /// hidden-line pass.
    fn section_view_within(&self, spec: &SectionSpec, grids: &[GridAxis], cap: usize, lod: crate::Lod) -> Result<PlanView, Error> {
        self.section_view_of(spec, grids, cap, lod, None)
    }

    /// [`Self::section_view`] built anew from only the elements in `only`: the others neither
    /// show nor hide anything, so what the chosen ones hide of each other is right.
    pub fn section_view_only(&self, spec: &SectionSpec, grids: &[GridAxis], only: &std::collections::BTreeSet<crate::ElKey>) -> Result<PlanView, Error> {
        let saved = self.saved_view(spec)?;
        let mut v = self.section_view_only_at(spec, grids, only, self.lod_of(saved)?)?;
        v.dims = saved.map_or(Ok(None), |s| self.chain_style(s))?;
        Ok(v)
    }

    fn section_view_only_at(&self, spec: &SectionSpec, grids: &[GridAxis], only: &std::collections::BTreeSet<crate::ElKey>, lod: crate::Lod) -> Result<PlanView, Error> {
        check(spec)?;
        let straight = |s: &SectionSpec, g: &[GridAxis]| self.section_view_of(s, g, crate::mesh_edit::VIEW_TRIS, lod, Some(only));
        match spec.steps.is_empty() {
            true => straight(spec, grids),
            false => crate::section_steps::view(spec, grids, straight),
        }
    }

    fn section_view_of(&self, spec: &SectionSpec, grids: &[GridAxis], cap: usize, lod: crate::Lod, only: Option<&std::collections::BTreeSet<crate::ElKey>>) -> Result<PlanView, Error> {
        check(spec)?;
        // the model's axes replace the passed ones (auto-axes from walls)
        let own;
        let grids = if crate::datum::has_grids(&self.db)? {
            own = crate::datum::axes_at(&self.db, None)?;
            &own[..]
        } else {
            grids
        };
        let all = self.view_stock()?;
        let kept;
        let stock: &Stock = match only {
            Some(o) => {
                kept = self.stock_only(&all, o, lod);
                &kept
            }
            None => &all,
        };
        let Stock { sc, stairs, plants, comps: _, stored, solids, bodies: vb, infill, site, front: _ } = stock;
        let Comps { bodies: comps, rest, filled } = self.view_comps(stock, lod);
        let infill: Vec<_> = infill.iter().filter(|b| !filled.contains(&b.1)).collect();
        let (prisms, arcs, meta) = rest.as_ref().map_or((&sc.prisms, &sc.arcs, &sc.meta), |d| (&d.prisms, &d.arcs, &d.meta));
        // a panel hidden by hand in this view is neither drawn nor hides what stands behind it
        let gone = self.hidden_panels(spec)?;
        let without;
        let (prisms, arcs, meta) = match gone.is_empty() {
            true => (prisms, arcs, meta),
            false => {
                let keep = self.without_panels(meta, &gone)?;
                without = Drawn {
                    prisms: keep.iter().map(|&k| prisms[k].clone()).collect(),
                    arcs: keep.iter().filter_map(|&k| arcs.get(k).cloned()).collect(),
                    meta: keep.iter().map(|&k| meta[k].clone()).collect(),
                };
                (&without.prisms, &without.arcs, &without.meta)
            }
        };
        let (a, b) = (v2(spec.a.0, spec.a.1), v2(spec.b.0, spec.b.1));
        let u = (b - a) * (1.0 / (b - a).len());
        let is_cut = spec.kind == ViewKind::Section;
        // trees and hedges about a building are drawn as outlines that never cover it; one the
        // section plane cuts is drawn by its body
        let built = !(sc.prisms.is_empty() && stored.is_empty() && vb.structural.is_empty() && vb.parts.is_empty() && solids.iter().all(|s| site.contains(&("solid", s.0))));
        let passed = |m: &ddc_geom::mesh::Mesh| {
            let d = m.positions.iter().map(|p| v2(-u.y, u.x).dot(v2(p.x, p.y) - a));
            let (lo, hi) = d.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), d| (l.min(d), h.max(d)));
            is_cut && lo < 0.0 && hi > 0.0
        };
        let (garden, plants): (Vec<_>, Vec<_>) = plants.iter().partition(|p| built && site.contains(&(p.0, p.1)) && !passed(&p.3));
        let (cut_comps, seen_comps) = comps.split(a, u, if spec.far_clip { spec.depth } else { f64::INFINITY });
        // faces of every body hide the edges of the others (the prisms bring their own)
        let mut tris: Vec<[ddc_geom::V3; 3]> = vec![];
        let mut add = |m: &ddc_geom::mesh::Mesh| {
            tris.extend(m.triangles.iter().map(|t| t.map(|i| m.positions[i as usize])))
        };
        stored.iter().for_each(|(_, m)| add(m));
        stairs.iter().chain(plants.iter().copied()).chain(infill.iter().copied()).chain(&cut_comps).for_each(|b| add(&b.3));
        let used: usize = stored.iter().map(|s| s.1.triangles.len()).sum();
        let hides = hiding_solids(solids, cap.saturating_sub(used));
        let hiding: Vec<&ddc_geom::mesh::Mesh> = solids.iter().zip(hides).filter(|(_, h)| *h).map(|(s, _)| &*s.2).collect();
        hiding.iter().for_each(|m| add(m));
        vb.structural.iter().for_each(|b| add(&b.2));
        vb.parts.iter().flat_map(|p| &p.2).for_each(|(_, b)| add(&b.to_mesh()));
        let left = cap.saturating_sub(tris.len());
        comps.faces(&seen_comps, left, &mut tris);
        // the cut face of a body hides what is behind it, as the one of a prism does
        let mut cuts = crate::mesh_edit::Cuts::new();
        if is_cut {
            vb.parts.iter().flat_map(|p| &p.2).for_each(|(_, b)| tris.extend(cut_faces(b, a, u)));
            let kinds = stairs.iter().chain(plants.iter().copied()).chain(infill.iter().copied()).chain(&cut_comps).map(|b| &b.3);
            // each group by the cut that draws its fill
            let mut drawn = |m: &ddc_geom::mesh::Mesh, d: f64| {
                let Some(c) = crate::mesh_edit::cut_outlines(m, a, u, d) else { return vec![] };
                let regions = c.0.clone();
                cuts.insert(crate::mesh_edit::cut_key(m), c);
                regions
            };
            let mut solid = |m: &ddc_geom::mesh::Mesh, d: f64| ddc_geom::gsolid::section_cut(m, a + v2(-u.y, u.x) * d, u);
            stored.iter().map(|s| &s.1).chain(kinds).for_each(|m| tris.extend(mesh_cut_faces(m, a, u, &mut drawn)));
            let closed = hiding.into_iter().chain(vb.structural.iter().map(|b| &b.2));
            closed.for_each(|m| tris.extend(mesh_cut_faces(m, a, u, &mut solid)));
        }
        let fr = Frame {
            o: a,
            u,
            far: spec.far_clip.then_some(spec.depth),
            cut: is_cut,
        };
        let out = timed("section.hidden.faces", || section::section_occ(prisms, arcs, &tris, &fr));
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        let mut prims = vec![];
        let mut cut_el: Vec<(&'static str, i64)> = vec![];
        let mut bb = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        let mut grow = |p: V2| {
            bb = [
                bb[0].min(p.x),
                bb[1].min(p.y),
                bb[2].max(p.x),
                bb[3].max(p.y),
            ];
        };
        if is_cut {
            for c in &out.cuts {
                let m = &meta[c.item];
                cut_el.push((m.2, m.0));
                for (outer, holes) in nest(&c.rings) {
                    outer.iter().for_each(|&p| grow(p));
                    prims.push(ViewPrim::SectionCut {
                        table: m.2,
                        element: m.0,
                        material: m.1.clone(),
                        rings: outer.iter().map(|p| (p.x, p.y)).collect(),
                        holes: holes
                            .iter()
                            .map(|h| h.iter().map(|p| (p.x, p.y)).collect())
                            .collect(),
                    });
                }
            }
        }
        if is_cut && only.is_none() {
            for (el, material, ring) in self.topo_section_cuts(a, u, (b - a).len())? {
                ring.iter().for_each(|&p| grow(p));
                prims.push(ViewPrim::SectionCut {
                    table: "toposolid",
                    element: el,
                    material,
                    rings: ring.iter().map(|p| (p.x, p.y)).collect(),
                    holes: vec![],
                });
            }
        }
        cut_el.sort_unstable();
        cut_el.dedup();
        let occ = &out.occ;
        if !is_cut {
            prims.extend(panes(prisms, meta, &fr, occ));
            comps.panes(&seen_comps, occ, &mut prims);
        }
        timed("section.hidden.meshes", || {
            crate::mesh_edit::section_prims(stored, a, u, fr.far, is_cut, &mut prims, &mut grow, occ, &cuts);
            crate::mesh_edit::section_bodies(stairs, a, u, fr.far, is_cut, &mut prims, &mut grow, occ, &cuts);
            crate::mesh_edit::section_bodies(infill, a, u, fr.far, is_cut, &mut prims, &mut grow, occ, &cuts);
            crate::mesh_edit::section_bodies(plants, a, u, fr.far, is_cut, &mut prims, &mut grow, occ, &cuts);
            crate::mesh_edit::section_bodies(&cut_comps, a, u, fr.far, is_cut, &mut prims, &mut grow, occ, &cuts);
        });
        timed("section.hidden.components", || {
            comps.draw(&seen_comps, occ, if is_cut { LineClass::Beyond } else { LineClass::Projection }, &mut prims, &mut grow);
        });
        for (tb, el, _, m) in &garden {
            for (p, q) in plant_outline(m, &fr) {
                for (a, b) in occ.visible(p, q, 1e6, 1e6) {
                    grow(a);
                    grow(b);
                    prims.push(ViewPrim::Edge {
                        table: *tb,
                        element: *el,
                        class: LineClass::Beyond,
                        a: (a.x, a.y),
                        b: (b.x, b.y),
                    });
                }
            }
        }
        for l in &out.lines {
            let (el, tb) = (meta[l.item].0, meta[l.item].2);
            grow(l.a);
            grow(l.b);
            let class = if !is_cut || cut_el.binary_search(&(tb, el)).is_ok() {
                LineClass::Projection
            } else {
                LineClass::Beyond
            };
            prims.push(ViewPrim::Edge {
                table: tb,
                element: el,
                class,
                a: (l.a.x, l.a.y),
                b: (l.b.x, l.b.y),
            });
        }
        timed("section.hidden.members", || self.cut_section_prims(&mut prims, a, u, fr.far.unwrap_or(f64::INFINITY), is_cut, &mut grow, vb, occ))?;
        let depth = spec.far_clip.then_some(spec.depth);
        // a network with a graph error does not break the view: shown without it, but with a message
        let mep = if only.is_some() {
            vec![]
        } else {
            timed("section.hidden.services", || self.mep_section_seen(a, u, depth, is_cut, occ)).unwrap_or_else(|e| {
                eprintln!("section: MEP skipped: {e}");
                vec![]
            })
        };
        for q in mep {
            match &q {
                ViewPrim::SectionCut { rings, .. } => {
                    rings.iter().for_each(|&(x, y)| grow(v2(x, y)))
                }
                ViewPrim::Edge { a, b, .. } => {
                    grow(v2(a.0, a.1));
                    grow(v2(b.0, b.1));
                }
                _ => {}
            }
            prims.push(q);
        }
        let (sp, spts) = timed("section.hidden.solids", || crate::solids::section_prims(solids, occ, a, u, fr.far, is_cut));
        spts.into_iter().for_each(&mut grow);
        prims.extend(sp);
        let (rp, rpts) = if only.is_some() { (vec![], vec![]) } else { self.rebar_section_prims(a, u, fr.far, is_cut)? };
        rpts.into_iter().for_each(&mut grow);
        prims.extend(rp);
        if is_cut && only.is_none() {
            for p in self.unbuilt_cuts(a, u)? {
                if let ViewPrim::Edge { a, b, .. } = &p {
                    grow(v2(a.0, a.1));
                    grow(v2(b.0, b.1));
                }
                prims.push(p);
            }
        }
        if is_cut {
            for r in &sc.rooms {
                let iv = section::line_intervals(&r.rings, a, u);
                if let Some(&(s0, s1)) =
                    iv.iter().max_by(|p, q| (p.1 - p.0).total_cmp(&(q.1 - q.0)))
                {
                    prims.push(ViewPrim::RoomTag {
                        room: r.id,
                        pos: ((s0 + s1) / 2.0, r.z0 + r.height / 2.0),
                        name: r.name.clone(),
                        number: r.number.clone(),
                        area: r.area,
                        finish: None,
                        cut: Some((s1 - s0, r.height)),
                    });
                }
            }
        }
        if ddc_geom::cancel::requested() {
            return Err(Error::Cancelled);
        }
        if !bb[0].is_finite() {
            return Ok(PlanView {
                prims,
                bbox: [0.0; 4],
                dims: None,
            });
        }
        // the level lines and the storey chain span the building, not the site about it
        let bb = match site.is_empty() {
            true => bb,
            false => building_extent(&prims, site).unwrap_or(bb),
        };
        // Levels: a line across the full view width with a 1 m extension; the storey-height chain on the left.
        let ext = 1.0;
        // levels at one height (an imported ground floor on the project's own) share one mark
        let mut levels: Vec<(String, f64)> = vec![];
        for (name, z) in &sc.levels {
            match levels.last_mut().filter(|l| (l.1 - z).abs() < 1e-3) {
                Some(l) => l.0 = format!("{} / {name}", l.0),
                None => levels.push((name.clone(), *z)),
            }
        }
        for (name, z) in &levels {
            prims.push(ViewPrim::Level {
                name: name.clone(),
                elevation: *z,
                a: (bb[0] - ext, *z),
                b: (bb[2] + ext, *z),
            });
        }
        let zs: Vec<f64> = levels.iter().map(|l| l.1).collect();
        for w in zs.windows(2) {
            prims.push(ViewPrim::Dim {
                side: Side::West,
                chain: 0,
                a: (bb[0], w[0]),
                b: (bb[0], w[1]),
                value: w[1] - w[0],
            });
        }
        if zs.len() > 2 {
            prims.push(ViewPrim::Dim {
                side: Side::West,
                chain: 1,
                a: (bb[0], zs[0]),
                b: (bb[0], zs[zs.len() - 1]),
                value: zs[zs.len() - 1] - zs[0],
            });
        }
        let (z0, z1) = (
            bb[1].min(zs.first().copied().unwrap_or(bb[1])),
            bb[3].max(zs.last().copied().unwrap_or(bb[3])),
        );
        for g in grids {
            let (ga, gb) = (v2(g.a.0, g.a.1), v2(g.b.0, g.b.1));
            let gd = gb - ga;
            let gl = gd.len();
            if gl < 1e-9 {
                continue;
            }
            let Some(s) = axis_in_view(a, u, ga, gb, ext).filter(|s| *s >= bb[0] - ext && *s <= bb[2] + ext) else {
                continue;
            };
            prims.push(ViewPrim::Grid {
                label: g.label.clone(),
                a: (s, z0 - ext),
                b: (s, z1 + ext),
                bubbles: (false, true),
            });
        }
        Ok(PlanView { prims, bbox: bb, dims: None })
    }
}

/// Where axis `ga`-`gb` stands in the view along `u` from `a`. None for an axis that ends short
/// of the view plane by more than `ext`, and for one askew to the view: it has no one place there.
fn axis_in_view(a: V2, u: V2, ga: V2, gb: V2, ext: f64) -> Option<f64> {
    let gd = gb - ga;
    let gd = gd * (1.0 / gd.len());
    let cr = u.cross(gd);
    // within 3 degrees of square
    if cr.abs() < 0.9986 {
        return None;
    }
    let n = v2(-u.y, u.x);
    let reaches = (ga - a).dot(n).max((gb - a).dot(n)) >= -ext;
    // a + u*s = ga + gd*t  =>  s = (ga - a) x gd / (u x gd)
    reaches.then(|| (ga - a).cross(gd) / cr)
}

/// The upright panes of glass an elevation sees in full, as rectangles in the view.
fn panes(prisms: &[Prism], meta: &[(i64, String, &'static str)], f: &Frame, occ: &section::Occluders) -> Vec<ViewPrim> {
    /// A pane narrower than this is seen edge on.
    const LEAST: f64 = 0.1;
    let n = v2(-f.u.y, f.u.x);
    let mut out = vec![];
    for (p, (id, material, table)) in prisms.iter().zip(meta) {
        let level = |z: &Zfn| z.prof.is_empty() && z.grad.len() < 1e-9;
        if !material.eq_ignore_ascii_case("glass") || !level(&p.bottom) || !level(&p.top) {
            continue;
        }
        let Some(r) = p.rings.first().filter(|r| !r.is_empty()) else { continue };
        let at = |d: V2| r.iter().map(|q| (*q - f.o).dot(d)).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        let ((s0, s1), (d0, d1)) = (at(f.u), at(n));
        let (z0, z1) = (p.bottom.z, p.top.z);
        if s1 - s0 < LEAST || z1 - z0 < LEAST || d1 - d0 > s1 - s0 || d0 < 0.0 || f.far.is_some_and(|far| d0 > far) {
            continue;
        }
        if clear_pane(occ, [s0, z0, s1, z1], d0) {
            out.push(ViewPrim::Pane { table: *table, element: *id, ring: vec![(s0, z0), (s1, z0), (s1, z1), (s0, z1)] });
        }
    }
    out
}

/// Nothing in front crosses either diagonal of the pane (left, foot, right, head) at `depth`.
pub(crate) fn clear_pane(occ: &section::Occluders, r: [f64; 4], depth: f64) -> bool {
    let near = depth - 1e-3;
    let seen = |a: V2, b: V2| occ.visible(a, b, near, near).iter().map(|(p, q)| (*q - *p).len()).sum::<f64>() > 0.99 * (b - a).len();
    seen(v2(r[0], r[1]), v2(r[2], r[3])) && seen(v2(r[0], r[3]), v2(r[2], r[1]))
}

pub(crate) fn see_through(material: &str) -> bool {
    crate::material_look::look_of(material).is_some_and(|l| l.key.contains("glass"))
}

/// Which solids hide what stands behind them: not glass, and no more than `budget` triangles in
/// all, taken in view order as the stored meshes are.
fn hiding_solids(solids: &[(i64, String, std::sync::Arc<ddc_geom::mesh::Mesh>)], budget: usize) -> Vec<bool> {
    let mut left = budget;
    let mut take = |m: &str, t: usize| {
        let ok = !see_through(m) && t <= left;
        left -= if ok { t } else { 0 };
        ok
    };
    solids.iter().map(|(_, m, b)| take(m, b.triangles.len())).collect()
}

/// Outline of a plant in the view: its left and right edge over the height, so a crown and a trunk
/// stay apart; empty for a plant in front of the view line or beyond the view depth.
fn plant_outline(m: &ddc_geom::mesh::Mesh, f: &Frame) -> Vec<(V2, V2)> {
    const BANDS: usize = 24;
    let n = v2(-f.u.y, f.u.x);
    let at = |p: ddc_geom::V3| (v2(p.x, p.y) - f.o).dot(n);
    let sz: Vec<V2> = m.positions.iter().map(|p| v2((v2(p.x, p.y) - f.o).dot(f.u), p.z)).collect();
    let (lo, hi) = m.positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &p| (l.min(at(p)), h.max(at(p))));
    let (z0, z1) = sz.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.y), h.max(p.y)));
    if hi < 0.0 || f.far.is_some_and(|far| lo > far) || z1 - z0 <= 1e-6 {
        return vec![];
    }
    let h = (z1 - z0) / BANDS as f64;
    let mut side = [(f64::INFINITY, f64::NEG_INFINITY); BANDS + 1];
    for t in &m.triangles {
        for k in 0..3 {
            let (a, b) = (sz[t[k] as usize], sz[t[(k + 1) % 3] as usize]);
            let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
            // every level line the edge crosses takes its point there
            let (i0, i1) = (((a.y - z0) / h).ceil() as usize, ((b.y - z0) / h).floor() as usize);
            for (i, e) in side.iter_mut().enumerate().take(i1.min(BANDS) + 1).skip(i0) {
                let z = z0 + h * i as f64;
                let s = a.x + (b.x - a.x) * ((z - a.y) / (b.y - a.y).max(1e-12)).clamp(0.0, 1.0);
                *e = (e.0.min(s), e.1.max(s));
            }
        }
    }
    let row: Vec<(f64, f64, f64)> = (0..=BANDS).filter(|&i| side[i].0 <= side[i].1).map(|i| (side[i].0, side[i].1, z0 + h * i as f64)).collect();
    let (Some(first), Some(last)) = (row.first(), row.last()) else { return vec![] };
    let mut out = vec![(v2(first.0, first.2), v2(first.1, first.2)), (v2(last.0, last.2), v2(last.1, last.2))];
    for w in row.windows(2) {
        out.push((v2(w[0].0, w[0].2), v2(w[1].0, w[1].2)));
        out.push((v2(w[0].1, w[0].2), v2(w[1].1, w[1].2)));
    }
    out.retain(|(p, q)| (*q - *p).len() > 1e-9);
    out
}

/// Extent of the element lines and cuts of a view but those of `site` elements (and toposolids);
/// None when the view shows no site element, so its extent stays as it was.
fn building_extent(prims: &[ViewPrim], site: &std::collections::HashSet<(&'static str, i64)>) -> Option<[f64; 4]> {
    let is_site = |p: &ViewPrim| match p {
        ViewPrim::Edge { table, element, .. } | ViewPrim::SectionCut { table, element, .. } => {
            *table == "toposolid" || site.contains(&(*table, *element))
        }
        _ => false,
    };
    if !prims.iter().any(is_site) {
        return None;
    }
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut add = |p: (f64, f64)| bb = [bb[0].min(p.0), bb[1].min(p.1), bb[2].max(p.0), bb[3].max(p.1)];
    for p in prims {
        match p {
            ViewPrim::Edge { table, element, .. } | ViewPrim::SectionCut { table, element, .. }
                if *table == "toposolid" || site.contains(&(*table, *element)) => {}
            ViewPrim::SectionCut { rings, .. } => rings.iter().for_each(|&q| add(q)),
            ViewPrim::Cut { ring, .. } => ring.iter().for_each(|&q| add(q)),
            ViewPrim::Edge { a, b, .. }
            | ViewPrim::WindowLine { a, b, .. }
            | ViewPrim::CurtainLine { a, b, .. }
            | ViewPrim::DoorLeaf { a, b, .. } => {
                add(*a);
                add(*b);
            }
            _ => {}
        }
    }
    (bb[0].is_finite() && bb[2] > bb[0] && bb[3] > bb[1]).then_some(bb)
}

/// Triangles of the face a section along a→u makes in a body, turned to the viewer.
fn cut_faces(b: &ddc_geom::csg::Body, a: V2, u: V2) -> Vec<[ddc_geom::V3; 3]> {
    let n = v2(-u.y, u.x);
    let (lo, hi) = b
        .polys
        .iter()
        .flat_map(|p| &p.pts)
        .map(|p| n.dot(v2(p.x, p.y) - a))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), d| (l.min(d), h.max(d)));
    let Some(d) = cut_depth(lo, hi) else { return vec![] };
    let o = a + n * d;
    let mut rings = ddc_geom::mass::vertical_rings(b, o, u);
    let area = |r: &Vec<V2>| section::signed_area(r);
    if rings.iter().max_by(|x, y| area(x).abs().total_cmp(&area(y).abs())).is_some_and(|r| area(r) < 0.0) {
        rings.iter_mut().for_each(|r| r.reverse());
    }
    region_faces(&nest(&rings), o, u)
}

/// [`cut_faces`] of a mesh whose cut at a depth is `cut`; an open one has a face only where it closes.
fn mesh_cut_faces(m: &ddc_geom::mesh::Mesh, a: V2, u: V2, cut: &mut dyn FnMut(&ddc_geom::mesh::Mesh, f64) -> Vec<crate::mesh_edit::Outline>) -> Vec<[ddc_geom::V3; 3]> {
    let n = v2(-u.y, u.x);
    let (lo, hi) = m
        .positions
        .iter()
        .map(|p| n.dot(v2(p.x, p.y) - a))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), d| (l.min(d), h.max(d)));
    let Some(d) = cut_depth(lo, hi) else { return vec![] };
    region_faces(&cut(m, d), a + n * d, u)
}

/// Triangles of outlines with their holes in the vertical plane through `o` along `u`.
fn region_faces(regions: &[crate::mesh_edit::Outline], o: V2, u: V2) -> Vec<[ddc_geom::V3; 3]> {
    let mut out = vec![];
    for (outer, holes) in regions {
        let pts: Vec<V2> = outer.iter().chain(holes.iter().flatten()).copied().collect();
        let at = |i: usize| {
            let p = o + u * pts[i].x;
            ddc_geom::v3(p.x, p.y, pts[i].y)
        };
        let ts = ddc_geom::mesh_ops::triangulate_region(outer, holes).unwrap_or_default();
        out.extend(ts.into_iter().map(|t| t.map(at)));
    }
    out
}

/// Section outlines: outer ones (counter-clockwise) with their holes.
fn nest(rings: &[Vec<V2>]) -> Vec<(Vec<V2>, Vec<Vec<V2>>)> {
    let mut outs: Vec<(Vec<V2>, Vec<Vec<V2>>)> = rings
        .iter()
        .filter(|r| section::signed_area(r) > 0.0)
        .map(|r| (r.clone(), vec![]))
        .collect();
    for h in rings.iter().filter(|r| section::signed_area(r) <= 0.0) {
        let p = h[0];
        let best = outs
            .iter()
            .enumerate()
            .filter(|(_, o)| inside(p, &o.0))
            .min_by(|x, y| section::signed_area(&x.1 .0).total_cmp(&section::signed_area(&y.1 .0)))
            .map(|(i, _)| i);
        if let Some(i) = best {
            outs[i].1.push(h.clone());
        }
    }
    outs
}

fn inside(p: V2, r: &[V2]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) {
            c = !c;
        }
    }
    c
}

struct RoomRow {
    id: i64,
    name: String,
    number: String,
    z0: f64,
    height: f64,
    area: f64,
    rings: Vec<Vec<V2>>,
}

/// Model prisms and their (element, material); levels by elevation; rooms.
struct Scene {
    prisms: Vec<Prism>,
    /// Voids of arc walls, parallel to `prisms`.
    arcs: Vec<Vec<ArcVoid>>,
    meta: Vec<(i64, String, &'static str)>,
    levels: Vec<(String, f64)>,
    rooms: Vec<RoomRow>,
    /// What fills the openings of leaning walls, turned with them: (table, id, material, mesh).
    infill: Vec<(&'static str, i64, String, ddc_geom::mesh::Mesh)>,
}

fn ring(ps: &[P]) -> Vec<V2> {
    ps.iter().map(|p| v2(p.0, p.1)).collect()
}

/// A plan rectangle: from `a` along `d` over [t0, t1], along the normal `n` over [o0, o1] (counter-clockwise).
fn quad(a: V2, d: V2, n: V2, t: (f64, f64), o: (f64, f64)) -> Vec<V2> {
    let at = |t: f64, o: f64| a + d * t + n * o;
    let r = vec![at(t.0, o.0), at(t.1, o.0), at(t.1, o.1), at(t.0, o.1)];
    if section::signed_area(&r) < 0.0 {
        r.into_iter().rev().collect()
    } else {
        r
    }
}

/// Plane z(p) through three plan points with elevations; a degenerate triangle gives None.
fn tri_plane(p: [V2; 3], z: [f64; 3]) -> Option<Zfn> {
    let (u, v) = (p[1] - p[0], p[2] - p[0]);
    let det = u.cross(v);
    if det.abs() < 1e-14 {
        return None;
    }
    let (du, dv) = (z[1] - z[0], z[2] - z[0]);
    // grad·u = du, grad·v = dv
    let gx = (du * v.y - dv * u.y) / det;
    let gy = (dv * u.x - du * v.x) / det;
    Some(Zfn {
        o: p[0],
        z: z[0],
        grad: v2(gx, gy),
        dir: v2(1.0, 0.0),
        prof: vec![],
    })
}

fn boxp_rings(rings: Vec<Vec<V2>>, z0: f64, z1: f64) -> Prism {
    Prism {
        rings,
        bottom: Zfn::flat(z0),
        top: Zfn::flat(z1),
        voids: vec![],
    }
}

/// Value of `f` at plan point `p` (the profile is level beyond its ends).
fn zfn_at(f: &Zfn, p: V2) -> f64 {
    let u = (p - f.o).dot(f.dir);
    let h = match (f.prof.first(), f.prof.last()) {
        (Some(a), _) if u <= a.0 => a.1,
        (_, Some(b)) if u >= b.0 => b.1,
        _ => f
            .prof
            .windows(2)
            .find(|w| u >= w[0].0 && u <= w[1].0 && w[1].0 > w[0].0)
            .map_or(0.0, |w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0)),
    };
    f.z + f.grad.dot(p - f.o) + h
}

type Bodies = (
    std::collections::BTreeMap<usize, ddc_geom::curtain::Cell>,
    std::collections::BTreeSet<usize>,
    std::collections::BTreeMap<usize, Prism>,
);

/// [`crate::CurtainLayout::joined`], and the stepped body of each merged panel that is no
/// rectangle, by its first cell.
fn bodies(l: &crate::CurtainLayout) -> Bodies {
    let (whole, mut taken) = l.joined();
    let mut steps = std::collections::BTreeMap::new();
    for g in l.merged.iter().filter(|g| !whole.contains_key(&g[0])) {
        let cells: Vec<_> = g.iter().map(|&k| &l.layout.cells[k]).collect();
        if let Some(p) = stepped(&cells) {
            steps.insert(g[0], p);
            taken.extend(g[1..].iter().copied());
        }
    }
    (whole, taken, steps)
}

/// One prism over rectangular cells of one straight face whose columns have no gap (an L or a T):
/// its bottom and top step from column to column. None for any other shape.
fn stepped(cells: &[&ddc_geom::curtain::Cell]) -> Option<Prism> {
    const GAP: f64 = 1e-6;
    let xy = |p: ddc_geom::V3| v2(p.x, p.y);
    let first = cells.first()?;
    let p0 = xy(first.corners[0]);
    let along = xy(first.corners[1]) - p0;
    let d = (along.len() > 1e-9).then(|| along * (1.0 / along.len()))?;
    let n = v2(-d.y, d.x);
    let mut columns = std::collections::BTreeMap::<usize, (f64, f64, Vec<(f64, f64)>)>::new();
    for c in cells {
        let rect = (c.net_area - (c.net[1] - c.net[0]).len() * (c.net[3] - c.net[0]).len()).abs() <= 1e-12;
        if !rect || c.net.iter().any(|&p| n.dot(xy(p) - p0).abs() > GAP) {
            return None;
        }
        let (x0, x1) = ((xy(c.net[0]) - p0).dot(d), (xy(c.net[1]) - p0).dot(d));
        columns.entry(c.i).or_insert((x0, x1, vec![])).2.push((c.net[0].z, c.net[3].z));
    }
    let (mut bottom, mut top) = (Vec::<(f64, f64)>::new(), Vec::<(f64, f64)>::new());
    let mut last: Option<(f64, f64, f64)> = None;
    for (x0, x1, mut z) in columns.into_values() {
        z.sort_by(|a, b| a.0.total_cmp(&b.0));
        if z.windows(2).any(|w| w[1].0 > w[0].1 + GAP) {
            return None;
        }
        let (lo, hi) = (z[0].0, z.iter().fold(z[0].1, |h, s| h.max(s.1)));
        let from = match last {
            Some((end, a, b)) if x0 > end + GAP || lo >= b - GAP || hi <= a + GAP => return None,
            Some((end, ..)) => end,
            None => x0,
        };
        bottom.extend([(from, lo), (x1, lo)]);
        top.extend([(from, hi), (x1, hi)]);
        last = Some((x1, lo, hi));
    }
    let ends = (bottom.first()?.0, bottom.last()?.0);
    let z = |prof| Zfn { o: p0, z: 0.0, grad: v2(0.0, 0.0), dir: d, prof };
    let h = PANEL_T / 2.0;
    Some(Prism { rings: vec![quad(p0, d, n, ends, (-h, h))], bottom: z(bottom), top: z(top), voids: vec![] })
}

fn boxp(r: Vec<V2>, z0: f64, z1: f64) -> Prism {
    Prism {
        rings: vec![r],
        bottom: Zfn::flat(z0),
        top: Zfn::flat(z1),
        voids: vec![],
    }
}

impl Model {
    fn scene(&self) -> Result<Scene, Error> {
        let tol = Tol::default();
        let db = &self.db;
        let mut prisms = vec![];
        let mut meta: Vec<(i64, String, &'static str)> = vec![];
        let mut arc_voids: Vec<(usize, Vec<ArcVoid>)> = vec![];
        let mut push = |p: Prism, el: i64, mat: &str, prisms: &mut Vec<Prism>, t: &'static str| {
            prisms.push(p);
            meta.push((el, mat.to_string(), t));
        };
        let levels: Vec<(i64, String, f64)> = {
            let mut st =
                db.prepare("SELECT id, name, elevation FROM level ORDER BY elevation, id")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut infill = vec![];
        let mut op_st = db.prepare(
            "SELECT id,along,width,sill,height,kind FROM opening WHERE wall=?1 ORDER BY along, id",
        )?;
        for (lv, _, elev) in &levels {
            let (walls, joined, crossed) = load_walls(db, *lv, *elev, tol)?;
            for (i, w) in walls.iter().enumerate() {
                let base = elev + w.base_offset;
                let straight = w.arc.is_none();
                let (d, n) = if straight {
                    let (d, n) = w.frame();
                    (v2(d.0, d.1), v2(n.0, n.1))
                } else {
                    (v2(1.0, 0.0), v2(0.0, 1.0))
                };
                let a = v2(w.a.0, w.a.1);
                let top_of = |l: usize| match w.core.of(l, w.top.as_ref()) {
                    Some(t) => Zfn {
                        o: a,
                        z: base,
                        grad: v2(0.0, 0.0),
                        dir: d,
                        prof: t.clone(),
                    },
                    None => Zfn::flat(base + w.height),
                };
                let bottom = match &w.base {
                    Some(b) if straight => Zfn {
                        o: a,
                        z: base,
                        grad: v2(0.0, 0.0),
                        dir: d,
                        prof: b.clone(),
                    },
                    _ => Zfn::flat(base),
                };
                let ops: Vec<(i64, f64, f64, f64, f64, String)> = op_st
                    .query_map([w.id], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    })?
                    .collect::<Result<_, _>>()?;
                // an arc-wall opening has parallel sides, square to the radius at its middle
                let wedges: Vec<ArcVoid> = match &w.arc {
                    Some(ax) => ops
                        .iter()
                        .filter(|o| o.2 > 0.0 && o.2 < ax.length())
                        .map(|o| ArcVoid {
                            c: ax.center,
                            dir: ax.point_at(o.1 + o.2 / 2.0) - ax.center,
                            width: o.2,
                            z0: base + o.3,
                            z1: base + o.3 + o.4,
                        })
                        .collect(),
                    None => vec![],
                };
                let voids: Vec<Void> = ops
                    .iter()
                    .filter(|_| straight)
                    .map(|o| Void {
                        o: a,
                        dir: d,
                        u0: o.1,
                        u1: o.1 + o.2,
                        z0: base + o.3,
                        z1: base + o.3 + o.4,
                    })
                    .collect();
                for (l, profs) in joined.rings[i].iter().enumerate() {
                    let top = top_of(l);
                    for pr in profs {
                        let r = pr.tessellate(ddc_geom::arc::CHORD_SAG);
                        // the arc top along the axis length is split into sectors, each with a flat top
                        let parts = match (&w.arc, w.core.of(l, w.top.as_ref())) {
                            (Some(ax), Some(t)) => arc_sectors(ax, t, &r, base),
                            _ => vec![(r, top.clone())],
                        };
                        for (ring, top) in parts {
                            // where another wall runs through, only what is left of the layer
                            for rest in ddc_geom::crossing::rest(&ring, l, &crossed[i]) {
                                if rest.rings.is_empty() {
                                    continue;
                                }
                                let end = |p: Option<ddc_geom::crossing::Plane>, own: &Zfn| match p {
                                    Some(p) => Zfn { z: p.c, grad: v2(p.x, p.y), ..Zfn::default() },
                                    None => own.clone(),
                                };
                                push(
                                    Prism {
                                        rings: rest.rings,
                                        bottom: end(rest.lo, &bottom),
                                        top: end(rest.hi, &top),
                                        voids: voids.clone(),
                                    },
                                    w.id,
                                    &w.mats[l],
                                    &mut prisms,
                                    "wall",
                                );
                                if !wedges.is_empty() {
                                    arc_voids.push((prisms.len() - 1, wedges.clone()));
                                }
                            }
                        }
                    }
                }
                // Opening infill: the frame along the thickness axis, a door leaf or window glass.
                let c = w.offset0 + w.total / 2.0;
                let fd = FRAME_D.min(w.total) / 2.0;
                let f = FRAME_W;
                let lean = crate::walls::effective_lean(db, w.id, w.top.is_some())?;
                let axis = ddc_geom::layered::Strip { a, b: v2(w.b.0, w.b.1), layers: vec![], offset0: w.offset0, base, height: w.height };
                for (id, along, width, sill, height, kind) in ops.iter().filter(|_| straight) {
                    if width <= &(2.0 * f) || height <= &(2.0 * f) {
                        continue;
                    }
                    let (t0, t1) = (*along, along + width);
                    let (z0, z1) = (base + sill, base + sill + height);
                    let q = |t: (f64, f64), h: f64| quad(a, d, n, t, (c - h, c + h));
                    let mut part = |t: (f64, f64), h: f64, z: (f64, f64), mat: &str| {
                        if lean.is_plain() {
                            push(boxp(q(t, h), z.0, z.1), *id, mat, &mut prisms, "opening");
                            return;
                        }
                        let r = q(t, h);
                        let mut m = ddc_geom::wall_lean::loft(&r, &r, z.0, z.1);
                        for p in &mut m.positions {
                            *p = ddc_geom::wall_lean::tilt(&axis, 0.0, &lean, *p, *sill);
                        }
                        infill.push(("opening", *id, mat.to_string(), m));
                    };
                    let door = kind == "door";
                    if !door && kind != "window" {
                        continue;
                    }
                    part((t0, t0 + f), fd, (z0, z1), "Frame");
                    part((t1 - f, t1), fd, (z0, z1), "Frame");
                    part((t0 + f, t1 - f), fd, (z1 - f, z1), "Frame");
                    if door {
                        part((t0 + f, t1 - f), LEAF_T / 2.0, (z0, z1 - f), "Door");
                    } else {
                        part((t0 + f, t1 - f), fd, (z0, z0 + f), "Frame");
                        part((t0 + f, t1 - f), GLASS_T / 2.0, (z0 + f, z1 - f), "Glass");
                    }
                }
            }
        }
        // Slabs: layers from top to bottom, starting at the sloped top.
        let slabs: Vec<(i64, i64, f64)> = {
            let mut st = db.prepare(
                "SELECT s.id, s.stype, lv.elevation + s.offset FROM slab s JOIN level lv ON lv.id=s.level ORDER BY s.id",
            )?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        let mut ls = db.prepare(
            "SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos",
        )?;
        for (id, st, top) in slabs {
            let rings: Vec<Vec<V2>> = crate::slabs::rings(db, id)?
                .iter()
                .map(|r| ring(r))
                .collect();
            if rings.is_empty() {
                continue;
            }
            // plan after cutouts (shafts, openings, notches, pieces): rings in sequence, even-odd
            let rings = match crate::cuts::slab_cut(db, id)? {
                Some(c) => c.rings(),
                None => rings,
            };
            let pl = self.slab_slope(id)?;
            let layers: Vec<(String, f64)> = ls
                .query_map([st], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            // slab shape: layer prisms for each top triangle (a plane through three
            // points); with variable thickness the lower layers start from the flat bottom, the top one takes the remainder
            if let Some(sm) = crate::sketch::shape_mesh(db, id)? {
                let t: f64 = layers.iter().map(|l| l.1).sum();
                let rise = |p: V2| pl.map_or(0.0, |pl| pl.rise(p));
                for &tri in &sm.tris {
                    let mut tri = tri;
                    let q = tri.map(|k| sm.pts[k]);
                    if (q[1] - q[0]).cross(q[2] - q[0]) < 0.0 {
                        tri.swap(1, 2);
                    }
                    let p = tri.map(|k| sm.pts[k]);
                    let z = tri.map(|k| top + sm.dz[k] + rise(sm.pts[k]));
                    let Some(zt) = tri_plane(p, z) else { continue };
                    let mut zb = zt.clone();
                    zb.z -= t;
                    let varying = sm.mode == ddc_geom::shape_edit::Thickness::Varying;
                    if varying {
                        zb = tri_plane(p, tri.map(|k| top - t + rise(sm.pts[k]))).unwrap_or(zb);
                    }
                    let mut layer = |mat: &str, lo: Zfn, hi: Zfn| {
                        push(
                            Prism {
                                rings: vec![p.to_vec()],
                                bottom: lo,
                                top: hi,
                                voids: vec![],
                            },
                            id,
                            mat,
                            &mut prisms,
                            "slab",
                        )
                    };
                    if layers.is_empty() {
                        layer("Concrete", zb, zt);
                    } else if varying {
                        let mut lo = zb;
                        for (mat, lt) in layers[1..].iter().rev() {
                            let mut hi = lo.clone();
                            hi.z += lt;
                            layer(mat, lo, hi.clone());
                            lo = hi;
                        }
                        layer(&layers[0].0, lo, zt);
                    } else {
                        let mut hi = zt;
                        for (mat, lt) in &layers {
                            let mut lo = hi.clone();
                            lo.z -= lt;
                            layer(mat, lo.clone(), hi);
                            hi = lo;
                        }
                    }
                }
                continue;
            }
            let mut z = Zfn::flat(top);
            if let Some(p) = pl {
                z.o = p.p0;
                z.grad = v2(p.gx, p.gy);
            }
            for (mat, t) in layers {
                let mut bottom = z.clone();
                bottom.z -= t;
                push(
                    Prism {
                        rings: rings.clone(),
                        bottom: bottom.clone(),
                        top: z.clone(),
                        voids: vec![],
                    },
                    id,
                    &mat,
                    &mut prisms,
                    "slab",
                );
                z = bottom;
            }
        }
        // Ceilings: layers from top to bottom starting at the bottom + thicknesses; shafts are holes.
        for (id, st, bottom) in crate::shafts::ceilings(db)? {
            let mut rings: Vec<Vec<V2>> = crate::shafts::ceiling_rings(db, id)?
                .iter()
                .map(|r| ring(r))
                .collect();
            if rings.is_empty() {
                continue;
            }
            let layers: Vec<(String, f64)> = ls
                .query_map([st], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut z = bottom + layers.iter().map(|l| l.1).sum::<f64>();
            if let Some(c) = crate::cuts::ceiling_cut(db, id)? {
                rings = c.rings();
            }
            for (mat, t) in layers {
                push(
                    boxp_rings(rings.clone(), z - t, z),
                    id,
                    &mat,
                    &mut prisms,
                    "ceiling",
                );
                z -= t;
            }
        }
        // Stairs: flights with steps, and landings.
        for (id, mat, p) in crate::stairs::prisms(db)? {
            push(p, id, &mat, &mut prisms, "stair");
        }
        for (id, mat, p) in crate::ramps::prisms(db)? {
            push(p, id, &mat, &mut prisms, "ramp");
        }
        // Curtain walls: panels (except empty ones) and mullions.
        let cws: Vec<i64> = {
            let mut st = db.prepare("SELECT id FROM curtain_wall ORDER BY id")?;
            let v = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        for id in cws {
            let l = self.curtain_layout(id)?;
            // a merged panel is one body
            let (whole, taken, mut steps) = bodies(&l);
            for (k, c) in l.layout.cells.iter().enumerate() {
                if taken.contains(&k) {
                    continue;
                }
                let c = whole.get(&k).unwrap_or(c);
                let kind = l.panels.get(k).map(|p| p.kind).unwrap_or_default();
                let mat = match kind {
                    PanelKind::Empty => continue,
                    PanelKind::Solid => "Panel",
                    PanelKind::Door => "Door",
                    PanelKind::Glazed | PanelKind::Window => "Glass",
                };
                if let Some(p) = steps.remove(&k) {
                    push(p, id, mat, &mut prisms, "curtain_wall");
                    continue;
                }
                let (p0, p1) = (
                    v2(c.corners[0].x, c.corners[0].y),
                    v2(c.corners[1].x, c.corners[1].y),
                );
                let along = p1 - p0;
                if along.len() <= 1e-9 || c.net_area <= 1e-9 {
                    continue;
                }
                let d = along * (1.0 / along.len());
                let n = v2(-d.y, d.x);
                let h = PANEL_T / 2.0;
                let x = |p: ddc_geom::V3| (v2(p.x, p.y) - p0).dot(d);
                let w = (c.net[1] - c.net[0]).len();
                if (c.net_area - w * (c.net[3] - c.net[0]).len()).abs() <= 1e-12 {
                    let t = (x(c.net[0]), x(c.net[1]));
                    push(
                        boxp(quad(p0, d, n, t, (-h, h)), c.net[0].z, c.net[3].z),
                        id,
                        mat,
                        &mut prisms,
                        "curtain_wall",
                    );
                    continue;
                }
                // Trimmed by a polyline top: the top is the upper chain of the panel outline.
                // The top is the whole outline chain without the bottom corner points (including vertices at hmin:
                // otherwise a triangular panel degenerates into a rectangle).
                let hmin = c.outline.iter().map(|q| q.1).fold(f64::INFINITY, f64::min);
                let xs = c.outline.iter().map(|q| q.0);
                let (xa, xb) = (
                    xs.clone().fold(f64::INFINITY, f64::min),
                    xs.fold(f64::NEG_INFINITY, f64::max),
                );
                let mut prof: Vec<(f64, f64)> = c.outline.iter().skip(2).copied().collect();
                prof.sort_by(|p, q| p.0.total_cmp(&q.0));
                push(
                    Prism {
                        rings: vec![quad(p0, d, n, (xa, xb), (-h, h))],
                        bottom: Zfn::flat(l.z0 + hmin),
                        top: Zfn {
                            o: p0,
                            z: l.z0,
                            grad: v2(0.0, 0.0),
                            dir: d,
                            prof,
                        },
                        voids: vec![],
                    },
                    id,
                    mat,
                    &mut prisms,
                    "curtain_wall",
                );
            }
            for bar in &l.layout.bars {
                let (w, dd) = match bar.section {
                    ddc_geom::curtain::Section::None => continue,
                    ddc_geom::curtain::Section::Rect { w, d } => (w, d),
                    ddc_geom::curtain::Section::Circle { d } => (d, d),
                };
                let sh = bar.inward * (w / 2.0);
                let (pa, pb) = (bar.a + sh, bar.b + sh);
                let nrm = v2(bar.normal.x, bar.normal.y);
                if bar.vertical {
                    let t = v2(nrm.y, -nrm.x);
                    let c = v2(pa.x, pa.y);
                    let r = quad(c, t, nrm, (-w / 2.0, w / 2.0), (-dd / 2.0, dd / 2.0));
                    push(
                        boxp(r, pa.z.min(pb.z), pa.z.max(pb.z)),
                        id,
                        "Mullion",
                        &mut prisms,
                        "curtain_wall",
                    );
                    continue;
                }
                let (ca, cb) = (v2(pa.x, pa.y), v2(pb.x, pb.y));
                let len = (cb - ca).len();
                if len <= 1e-9 {
                    continue;
                }
                let e = (cb - ca) * (1.0 / len);
                let r = quad(ca, e, v2(-e.y, e.x), (0.0, len), (-dd / 2.0, dd / 2.0));
                let lift = |dz: f64| Zfn {
                    o: ca,
                    z: pa.z + dz,
                    grad: v2(0.0, 0.0),
                    dir: e,
                    prof: if (pb.z - pa.z).abs() > 1e-12 {
                        vec![(0.0, 0.0), (len, pb.z - pa.z)]
                    } else {
                        vec![]
                    },
                };
                push(
                    Prism {
                        rings: vec![r],
                        bottom: lift(-w / 2.0),
                        top: lift(w / 2.0),
                        voids: vec![],
                    },
                    id,
                    "Mullion",
                    &mut prisms,
                    "curtain_wall",
                );
            }
        }
        // foundations, bracing, trusses, beam systems (schema 26)
        for (table, id, mat, p) in self.struct_section_prisms()? {
            push(p, id, &mat, &mut prisms, table);
        }
        let mut rooms = vec![];
        {
            let mut st = db.prepare(
                "SELECT r.id, r.name, r.number, lv.elevation, r.height, q.area, q.rings FROM room r \
                 JOIN room_qty q ON q.room=r.id JOIN level lv ON lv.id=r.level ORDER BY r.id",
            )?;
            let rows: Vec<(i64, String, String, f64, f64, f64, String)> = st
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })?
                .collect::<Result<_, _>>()?;
            for (id, name, number, z0, height, area, rs) in rows {
                let rs: Vec<Vec<P>> = serde_json::from_str(&rs)?;
                rooms.push(RoomRow {
                    id,
                    name,
                    number,
                    z0,
                    height,
                    area,
                    rings: rs.iter().map(|r| ring(r)).collect(),
                });
            }
        }
        let mut arcs = vec![vec![]; prisms.len()];
        for (k, v) in arc_voids {
            arcs[k] = v;
        }
        Ok(Scene {
            prisms,
            arcs,
            meta,
            levels: levels.into_iter().map(|l| (l.1, l.2)).collect(),
            rooms,
            infill,
        })
    }
}

mod axon;
mod front;

#[cfg(test)]
pub(crate) mod tests;

/// An arc wall with a top profile (u is the length along the axis): the outline is split into sectors between radial
/// lines, with a planar top along the chord in each sector. A sector is at most 10° wide and does not cross a profile break.
fn arc_sectors(ax: &ddc_geom::arc::ArcAxis, top: &[(f64, f64)], ring: &[V2], base: f64) -> Vec<(Vec<V2>, Zfn)> {
    let len = ax.length();
    let mut us = vec![0.0, len];
    us.extend(top.iter().map(|p| p.0).filter(|u| *u > 1e-9 && *u < len - 1e-9));
    us.sort_by(f64::total_cmp);
    us.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let step = (10f64.to_radians() * ax.radius).max(1e-3);
    let mut cuts = vec![];
    for w in us.windows(2) {
        let n = ((w[1] - w[0]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            cuts.push((w[0] + (w[1] - w[0]) * k as f64 / n as f64, w[0] + (w[1] - w[0]) * (k + 1) as f64 / n as f64));
        }
    }
    let half = |pts: Vec<(f64, f64)>, s: f64, fwd: bool| -> Vec<(f64, f64)> {
        let t = ax.tangent_at(s);
        let d = if fwd { (t.x, t.y) } else { (-t.x, -t.y) };
        crate::views::clip(&pts, (ax.center.x, ax.center.y), d)
    };
    let mut out = vec![];
    for (s0, s1) in cuts {
        let mut pts: Vec<(f64, f64)> = ring.iter().map(|p| (p.x, p.y)).collect();
        if s0 > 1e-9 {
            pts = half(pts, s0, true);
        }
        if s1 < len - 1e-9 {
            pts = half(pts, s1, false);
        }
        if pts.len() < 3 {
            continue;
        }
        let (p0, p1) = (ax.point_at(s0), ax.point_at(s1));
        let c = (p1 - p0).len();
        if c < 1e-9 {
            continue;
        }
        let eps = 1e-7;
        let (h0, h1) = (ddc_geom::top::height_at(top, s0 + eps), ddc_geom::top::height_at(top, s1 - eps));
        let z = Zfn { o: p0, z: base, grad: v2(0.0, 0.0), dir: (p1 - p0) * (1.0 / c), prof: vec![(0.0, h0), (c, h1)] };
        out.push((pts.into_iter().map(|p| v2(p.0, p.1)).collect(), z));
    }
    out
}
