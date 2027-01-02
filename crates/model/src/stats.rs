// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model totals for the inspector: per level and for the whole model.

use rusqlite::params;

use crate::{Error, Model};

/// SQL condition: the element `(kind, id)` is a member of a design option that the view does not
/// show. `?2` is the chosen option (NULL: every set shows its primary option); the other sets
/// always show their primary option. Same rule as `Model::option_hidden`.
pub(crate) fn hidden_sql(kind: &str, id: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM option_member hm JOIN design_option ho ON ho.id=hm.option_id          WHERE hm.kind={kind} AND hm.ref={id} AND hm.option_id IS NOT CASE          WHEN ho.set_id=(SELECT hd.set_id FROM design_option hd WHERE hd.id=?2) THEN ?2          ELSE (SELECT hp.id FROM design_option hp WHERE hp.set_id=ho.set_id AND hp.is_primary=1          LIMIT 1) END)"
    )
}

/// Quantities and sums. Areas in m², volumes in m³.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub walls: usize,
    pub doors: usize,
    pub windows: usize,
    /// Sum of the layer footprint areas of all walls.
    pub wall_plan_area: f64,
    /// Face area of the walls under their real tops, minus their doors and windows.
    pub wall_face_area: f64,
    pub door_area: f64,
    pub window_area: f64,
    pub wall_volume: f64,
    pub slabs: usize,
    /// Plan area (by the top layer), without double counting across layers.
    pub slab_area: f64,
    pub slab_volume: f64,
    pub rooms: usize,
    pub room_area: f64,
    pub room_volume: f64,
    pub curtains: usize,
    /// Area of the non-empty curtain-wall panels.
    pub curtain_panel_area: f64,
}

impl Totals {
    pub(crate) fn add(&mut self, o: &Totals) {
        self.walls += o.walls;
        self.doors += o.doors;
        self.windows += o.windows;
        self.wall_plan_area += o.wall_plan_area;
        self.wall_face_area += o.wall_face_area;
        self.door_area += o.door_area;
        self.window_area += o.window_area;
        self.wall_volume += o.wall_volume;
        self.slabs += o.slabs;
        self.slab_area += o.slab_area;
        self.slab_volume += o.slab_volume;
        self.rooms += o.rooms;
        self.room_area += o.room_area;
        self.room_volume += o.room_volume;
        self.curtains += o.curtains;
        self.curtain_panel_area += o.curtain_panel_area;
    }
}

/// Totals for one level.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelTotals {
    pub level: i64,
    pub name: String,
    pub elevation: f64,
    pub totals: Totals,
    /// What the level holds, by category of [`SUMMARY_CATEGORIES`]; only categories with elements.
    pub categories: Vec<CategoryTotal>,
}

/// Elements of one category and their sums. Lengths in m, areas in m², volumes in m³, mass in kg
/// (volume × the density of a known material; 0 where none is known).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CategoryTotal {
    pub key: &'static str,
    pub count: usize,
    pub length: f64,
    pub area: f64,
    pub volume: f64,
    pub mass: f64,
    /// Some of `mass` by a density guessed from the name of the material.
    pub guessed: bool,
}

/// Categories of the model summary in display order: key and the element table counted for it.
/// Parametric solids join the category of their IFC class ([`SOLID_CATEGORIES`]).
pub const SUMMARY_CATEGORIES: &[(&str, &str)] = &[
    ("wall", "wall"),
    ("curtain_wall", "curtain_wall"),
    ("door", "opening"),
    ("window", "opening"),
    ("opening", "opening"),
    ("slab", "slab"),
    ("roof", "roof"),
    ("ceiling", "ceiling"),
    ("room", "room"),
    ("column", "col"),
    ("beam", "beam"),
    ("brace", "brace"),
    ("truss", "truss"),
    ("beam_system", "beam_system"),
    ("gridshell", "gridshell"),
    ("member", "solid"),
    ("plate", "solid"),
    ("footing", "iso_footing"),
    ("strip_footing", "strip_footing"),
    ("raft", "raft"),
    ("stair", "stair"),
    ("ramp", "ramp"),
    ("railing", "railing"),
    ("component", "comp"),
    ("mep_run", "mep_run"),
    ("mass", "mass"),
    ("mesh", "mesh"),
    ("solid", "solid"),
];

/// IFC class of a parametric solid -> summary category; any other class counts as "solid".
pub const SOLID_CATEGORIES: &[(&str, &str)] = &[
    ("IfcWall", "wall"),
    ("IfcSlab", "slab"),
    ("IfcRoof", "roof"),
    ("IfcColumn", "column"),
    ("IfcBeam", "beam"),
    ("IfcMember", "member"),
    ("IfcPlate", "plate"),
    ("IfcFooting", "footing"),
    ("IfcStair", "stair"),
    ("IfcRamp", "ramp"),
    ("IfcRailing", "railing"),
];

fn solid_category(class: Option<&str>) -> &'static str {
    class.and_then(|c| SOLID_CATEGORIES.iter().find(|r| r.0 == c)).map_or("solid", |r| r.1)
}

/// Flat parts have a thickness, not a length: a sum of thicknesses says nothing.
fn is_flat(category: &str) -> bool {
    matches!(category, "slab" | "roof" | "plate" | "footing")
}

/// Length of a solid along its own axis: an extrusion's depth, 0 for other forms.
fn solid_length(def: &str) -> f64 {
    let v: serde_json::Value = serde_json::from_str(def).unwrap_or_default();
    let n = |k: &str| v.get(k).and_then(serde_json::Value::as_f64);
    match (v.get("kind").and_then(|k| k.as_str()), n("start"), n("end")) {
        (Some("extrusion"), Some(a), Some(b)) => (b - a).abs(),
        _ => 0.0,
    }
}

/// Side face of one wall along its axis as the wall stands: under a trimmed top, above a raised
/// bottom. An opening is taken out only where it lies inside the face.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WallFace {
    pub gross: f64,
    pub net: f64,
    /// Net face of the core layers: under a roof they may run higher than the finishes.
    pub core_net: f64,
    /// Every layer's thickness times its own face, openings not taken out.
    pub gross_volume: f64,
    /// Volume of the openings in a trimmed or raised wall, those cut by the shape of their family
    /// left out; `None` when the wall is a plain prism.
    pub filled: Option<f64>,
    /// Highest point of the wall above its base.
    pub top: f64,
    /// Gross face over the axis length.
    pub mean_height: f64,
}

const FACE_SQL: &str = "SELECT w.id, w.ax, w.ay, w.bx, w.by, w.bulge, w.height, \
     (SELECT COALESCE(SUM(COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height)),0) \
     FROM opening o WHERE o.wall=w.id), \
     (SELECT COALESCE(SUM(l.thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype), \
     w.wtype, w.top_profile, w.top_core, \
     EXISTS(SELECT 1 FROM wall_attach a WHERE a.wall=w.id AND a.side='base') \
     OR EXISTS(SELECT 1 FROM wall_profile p WHERE p.wall=w.id) FROM wall w";

type Line = Vec<(f64, f64)>;

/// A wall row of [`FACE_SQL`].
struct FaceRow {
    id: i64,
    len: f64,
    height: f64,
    openings: f64,
    thickness: f64,
    wtype: i64,
    top: Option<Line>,
    core: Option<Line>,
    raised: bool,
}

/// Area of the unrolled face between `base` and `top` inside `[u0, u1] x [z0, z1]`.
fn face_area(top: &[(f64, f64)], base: &[(f64, f64)], u: (f64, f64), z: (f64, f64)) -> f64 {
    let under = |t: &[(f64, f64)]| ddc_geom::top::area_under(t, u.0, u.1, z.0, z.1);
    (under(top) - under(base)).max(0.0)
}

impl Model {
    /// Side face of every wall. The one source of wall side areas and real heights for the
    /// schedules, the takeoff, the elements table, the IFC quantities and the documents.
    pub fn wall_face_areas(&self) -> Result<std::collections::HashMap<i64, WallFace>, Error> {
        let rows = self.face_rows(FACE_SQL, [])?;
        let mut shapes = crate::cuts::Shapes::default();
        rows.into_iter().map(|r| Ok((r.id, self.face_of(&r, &mut shapes)?))).collect()
    }

    /// [`Model::wall_face_areas`] of one wall; `None` when there is no such wall.
    pub fn wall_face(&self, wall: i64) -> Result<Option<WallFace>, Error> {
        let rows = self.face_rows(&format!("{FACE_SQL} WHERE w.id=?1"), [wall])?;
        rows.first().map(|r| self.face_of(r, &mut crate::cuts::Shapes::default())).transpose()
    }

    fn face_rows(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<FaceRow>, Error> {
        let mut st = self.db.prepare_cached(sql)?;
        let line = |t: Option<String>| t.as_deref().and_then(crate::walls::parse_top_profile);
        let rows = st.query_map(args, |r| {
            let g = |i| r.get::<_, f64>(i);
            let (a, b) = (ddc_geom::v2(g(1)?, g(2)?), ddc_geom::v2(g(3)?, g(4)?));
            Ok(FaceRow {
                id: r.get(0)?,
                len: ddc_geom::arc::axis_length(a, b, g(5)?),
                height: g(6)?,
                openings: g(7)?,
                thickness: g(8)?,
                wtype: r.get(9)?,
                top: line(r.get(10)?),
                core: line(r.get(11)?),
                raised: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn face_of(&self, w: &FaceRow, shapes: &mut crate::cuts::Shapes) -> Result<WallFace, Error> {
        let base = match w.raised {
            true => crate::cuts::base_profile(&self.db, shapes, w.id)?.unwrap_or_default(),
            false => vec![],
        };
        let voids = match w.raised {
            true => crate::cuts::outline_voids(&self.db, w.id)?,
            false => None,
        };
        if w.top.is_none() && base.is_empty() && voids.is_none() {
            let gross = w.len * w.height;
            let net = (gross - w.openings).max(0.0);
            return Ok(WallFace {
                gross,
                net,
                core_net: net,
                gross_volume: gross * w.thickness,
                filled: None,
                top: w.height,
                mean_height: w.height,
            });
        }
        let top = w.top.clone().unwrap_or_else(|| vec![(0.0, w.height), (w.len, w.height)]);
        let ops: Vec<([f64; 5], bool)> = {
            let mut st = self.db.prepare_cached(
                "SELECT o.along, o.width, o.sill, o.height, \
                 COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height), \
                 EXISTS(SELECT 1 FROM opening_shape s WHERE s.opening=o.id) FROM opening o WHERE o.wall=?1",
            )?;
            let rows = st.query_map([w.id], |r| {
                Ok(([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?], r.get(5)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        let low = base.iter().map(|p| p.1).fold(0.0, f64::min);
        let face = |top: &Line| {
            let high = top.iter().map(|p| p.1).fold(0.0, f64::max);
            // the niches and holes inside a rectangle of the face
            let gone = |u: (f64, f64), z: (f64, f64)| {
                voids.as_ref().map_or(0.0, |p| {
                    let (lo, hi) = ([(0.0, z.0), (1.0, z.0)], [(0.0, z.1), (1.0, z.1)]);
                    let v = p.void_height(&[&base, &lo], &[top, &hi]);
                    ddc_geom::top::area_under(&v, u.0, u.1, 0.0, f64::MAX)
                })
            };
            let gross = face_area(top, &base, (0.0, w.len), (low, high)) - gone((0.0, w.len), (low, high));
            // all openings, and those not cut by the shape of their family
            let (mut cut, mut plain) = (0.0, 0.0);
            for &([u, b, z, h, area], shaped) in ops.iter().filter(|(o, _)| o[1] * o[3] > 0.0) {
                let solid = face_area(top, &base, (u, u + b), (z, z + h)) - gone((u, u + b), (z, z + h));
                let a = area * solid / (b * h);
                cut += a;
                plain += if shaped { 0.0 } else { a };
            }
            (gross, (gross - cut).max(0.0), plain)
        };
        let (gross, net, plain) = face(&top);
        let mut filled = plain * w.thickness;
        let mut out = WallFace {
            gross,
            net,
            core_net: net,
            gross_volume: gross * w.thickness,
            filled: None,
            top: ddc_geom::top::pieces(&top, 0.0, w.len).iter().map(|p| p.1.max(p.3)).fold(0.0, f64::max),
            mean_height: if w.len > 0.0 { gross / w.len } else { w.height },
        };
        if let Some(core) = &w.core {
            let (core_gross, core_net, core_plain) = face(core);
            out.core_net = core_net;
            let flags = self.wall_core_layers(w.wtype)?;
            let mut st = self.db.prepare_cached("SELECT thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos")?;
            let layers: Vec<f64> = st.query_map([w.wtype], |r| r.get(0))?.collect::<Result<_, _>>()?;
            let thick: f64 = layers.iter().zip(flags).filter(|(_, core)| *core).map(|(t, _)| t).sum();
            out.gross_volume += (core_gross - gross) * thick;
            filled += (core_plain - plain) * thick;
        }
        out.filled = Some(filled);
        Ok(out)
    }

    /// Gross volume of every trimmed or raised wall: its layers with their corner joints, before
    /// openings, columns and joined elements are taken out. A plain prism is not in the map; where
    /// a level cannot be measured, its walls have their built face without the corner joints.
    pub fn built_wall_gross(&self) -> Result<std::collections::HashMap<i64, f64>, Error> {
        let faces = self.wall_face_areas()?;
        let mut out: std::collections::HashMap<i64, f64> =
            faces.iter().filter_map(|(id, f)| Some((*id, f.filled?))).collect();
        if out.is_empty() {
            return Ok(out);
        }
        let mut st = self.db.prepare("SELECT id, level FROM wall")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut used: std::collections::HashMap<i64, Vec<i64>> = Default::default();
        for row in rows {
            let (id, level) = row?;
            if out.contains_key(&id) {
                used.entry(level).or_default().push(id);
            }
        }
        for (level, elevation) in crate::walls::levels(&self.db)? {
            let Some(ids) = used.get(&level) else {
                continue;
            };
            // an undo may leave an opening outside its wall: that stops no export
            let Ok(walls) = crate::walls::level_walls(&self.db, level, elevation) else {
                out.extend(ids.iter().map(|id| (*id, faces[id].gross_volume)));
                continue;
            };
            let rows = walls.rows.iter().map(|r| (r.0, r.4));
            for (wall, volume) in rows.chain(walls.opened) {
                if let Some(v) = out.get_mut(&wall) {
                    *v += volume;
                }
            }
        }
        Ok(out)
    }

    /// Lowest wall base and highest point of the walls and roofs, m; `None` without walls.
    pub fn built_extent(&self) -> Result<Option<(f64, f64)>, Error> {
        let faces = self.wall_face_areas()?;
        let mut st = self.db.prepare(
            "SELECT w.id, l.elevation+w.base_offset FROM wall w JOIN level l ON l.id=w.level",
        )?;
        let bases: Vec<(i64, f64)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        if bases.is_empty() {
            return Ok(None);
        }
        let low = bases.iter().map(|b| b.1).fold(f64::INFINITY, f64::min);
        let mut high = bases
            .iter()
            .map(|(id, z)| z + faces.get(id).map_or(0.0, |f| f.top))
            .fold(f64::NEG_INFINITY, f64::max);
        let mut st = self.db.prepare("SELECT id FROM roof")?;
        let roofs: Vec<i64> = st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        // a roof that does not build has no height to give
        for mesh in roofs.into_iter().filter_map(|id| self.roof_mesh(id).ok()) {
            high = mesh.positions.iter().map(|p| p.z).fold(high, f64::max);
        }
        Ok(Some((low, high)))
    }

    /// Plan area of every slab, holes taken out, each slab once whatever its layer count.
    pub fn slab_areas(&self) -> Result<std::collections::HashMap<i64, f64>, Error> {
        let mut st = self.db.prepare("SELECT slab, MAX(area) FROM slab_qty GROUP BY slab")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Totals per level, ordered by elevation. Elements of non-primary design options are excluded.
    pub fn level_totals(&self) -> Result<Vec<LevelTotals>, Error> {
        self.level_totals_in(None)
    }

    /// Totals as seen by option `option`: shared elements, members of this option and members
    /// of the primary options of the other sets. `None` means every set shows its primary option.
    pub fn level_totals_in(&self, option: Option<i64>) -> Result<Vec<LevelTotals>, Error> {
        let db = &self.db;
        // every query below binds ?1 = level and ?2 = option, used by the hidden_sql conditions
        let one = |sql: &str, lv: i64| -> Result<(i64, f64, f64), Error> {
            Ok(db.query_row(sql, params![lv, option], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?)
        };
        let (hw, hs, hr) = (
            hidden_sql("'wall'", "w.id"),
            hidden_sql("'slab'", "s.id"),
            hidden_sql("'room'", "r.id"),
        );
        let ho = hidden_sql("'opening'", "o.id");
        let levels: Vec<(i64, String, f64)> = {
            let mut st =
                db.prepare("SELECT id, name, elevation FROM level ORDER BY elevation, id")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            v
        };
        let faces = self.wall_face_areas()?;
        let mut out = vec![];
        for (level, name, elevation) in levels {
            let mut t = Totals::default();
            let (n, a, v) = one(
                &format!(
                    "SELECT count(DISTINCT w.id), coalesce(sum(q.plan_area),0), \
                     coalesce(sum(q.volume),0) FROM wall w LEFT JOIN wall_qty q ON q.wall=w.id \
                     WHERE w.level=?1 AND NOT {hw}"
                ),
                level,
            )?;
            (t.walls, t.wall_plan_area, t.wall_volume) = (n as usize, a, v);
            {
                let mut st = db.prepare(&format!(
                    "SELECT w.id FROM wall w WHERE w.level=?1 AND NOT {hw} ORDER BY w.id"
                ))?;
                let ids = st.query_map(params![level, option], |r| r.get::<_, i64>(0))?;
                for id in ids {
                    t.wall_face_area += faces.get(&id?).map_or(0.0, |f| f.net);
                }
            }
            let (n, a, v) = one(
                &format!("SELECT count(DISTINCT s.id), coalesce(sum(CASE WHEN q.pos=0 THEN q.area END),0), \
                 coalesce(sum(q.volume),0) FROM slab s LEFT JOIN slab_qty q ON q.slab=s.id \
                 WHERE s.level=?1 AND NOT {hs}"),
                level,
            )?;
            (t.slabs, t.slab_area, t.slab_volume) = (n as usize, a, v);
            let (n, a, v) = one(
                &format!("SELECT count(DISTINCT r.id), coalesce(sum(q.area),0), coalesce(sum(q.volume),0) \
                 FROM room r LEFT JOIN room_qty q ON q.room=r.id WHERE r.level=?1 AND NOT {hr}"),
                level,
            )?;
            (t.rooms, t.room_area, t.room_volume) = (n as usize, a, v);
            // an opening is hidden with its own option or with its host wall
            let (d, w, _) = one(
                &format!("SELECT coalesce(sum(o.kind='door'),0), coalesce(sum(o.kind='window'),0), 0 \
                 FROM opening o JOIN wall w ON w.id=o.wall \
                 WHERE w.level=?1 AND NOT {hw} AND NOT {ho}"),
                level,
            )?;
            (t.doors, t.windows) = (d as usize, w as usize);
            let (_, da, wa) = one(
                &format!("SELECT 0, coalesce(sum(CASE WHEN o.kind='door' THEN COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height) END),0),                  coalesce(sum(CASE WHEN o.kind='window' THEN COALESCE((SELECT s.area FROM opening_shape s WHERE s.opening=o.id), o.width*o.height) END),0), 0                  FROM opening o JOIN wall w ON w.id=o.wall                  WHERE w.level=?1 AND NOT {hw} AND NOT {ho}"),
                level,
            )?;
            (t.door_area, t.window_area) = (da, wa);
            let cws: Vec<i64> = {
                let mut st = db.prepare(&format!(
                    "SELECT c.id FROM curtain_wall c WHERE c.level=?1 AND NOT {} ORDER BY c.id",
                    hidden_sql("'curtain_wall'", "c.id")
                ))?;
                let v = st
                    .query_map(params![level, option], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                v
            };
            t.curtains = cws.len();
            for id in cws {
                t.curtain_panel_area += self.curtain_layout(id)?.quantities().panel_area;
            }
            let categories = self.category_totals(level, option, &t)?;
            out.push(LevelTotals {
                level,
                name,
                elevation,
                totals: t,
                categories,
            });
        }
        Ok(out)
    }

    /// Categories of level `level` that have elements, in [`SUMMARY_CATEGORIES`] order. Walls,
    /// slabs, rooms, openings and curtain walls take the counts and sums of `t`.
    fn category_totals(
        &self,
        level: i64,
        option: Option<i64>,
        t: &Totals,
    ) -> Result<Vec<CategoryTotal>, Error> {
        let db = &self.db;
        let mut by: Vec<CategoryTotal> = SUMMARY_CATEGORIES
            .iter()
            .map(|(k, _)| CategoryTotal { key: k, ..Default::default() })
            .collect();
        let mut add = |key: &str, n: usize, len: f64, area: f64, vol: f64, material: &str| {
            if let Some(c) = by.iter_mut().find(|c| c.key == key) {
                c.count += n;
                c.length += len;
                c.area += area;
                c.volume += vol;
                if let Some(m) = self.mass_of(material, vol).ok().flatten() {
                    c.mass += m.kg;
                    c.guessed |= m.guessed && m.kg > 0.0;
                }
            }
        };
        let openings: i64 = db.query_row(
            &format!(
                "SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 \
                 AND NOT {} AND NOT {}",
                hidden_sql("'wall'", "w.id"),
                hidden_sql("'opening'", "o.id")
            ),
            params![level, option],
            |r| r.get(0),
        )?;
        let wall_ids: Vec<i64> = {
            let mut st = db.prepare(&format!(
                "SELECT w.id FROM wall w WHERE w.level=?1 AND NOT {}",
                hidden_sql("'wall'", "w.id")
            ))?;
            let v = st.query_map(params![level, option], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        let wall_length: f64 = wall_ids.iter().filter_map(|&id| self.wall_length(id).ok()).sum();
        add("wall", t.walls, wall_length, t.wall_face_area, t.wall_volume, "");
        add("curtain_wall", t.curtains, 0.0, t.curtain_panel_area, 0.0, "");
        add("door", t.doors, 0.0, t.door_area, 0.0, "");
        add("window", t.windows, 0.0, t.window_area, 0.0, "");
        add("opening", (openings as usize).saturating_sub(t.doors + t.windows), 0.0, 0.0, 0.0, "");
        add("slab", t.slabs, 0.0, t.slab_area, t.slab_volume, "");
        add("room", t.rooms, 0.0, t.room_area, t.room_volume, "");
        // columns and beams: quantities from the structural rebuild
        for (key, table, kind) in [("column", "col", "column"), ("beam", "beam", "beam")] {
            let mut st = db.prepare(&format!(
                "SELECT coalesce(q.length,0), coalesce(q.volume,0), coalesce(t.material,'') \
                 FROM \"{table}\" e LEFT JOIN member_type t ON t.id=e.mtype \
                 LEFT JOIN member_qty q ON q.kind='{kind}' AND q.ref=e.id WHERE e.level=?1 AND NOT {}",
                hidden_sql(&format!("'{table}'"), "e.id")
            ))?;
            let rows = st.query_map(params![level, option], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            for r in rows {
                let (l, v, m): (f64, f64, String) = r?;
                add(key, 1, l, 0.0, v, &m);
            }
        }
        // assemblies (braces, trusses, joists, footings) and the rest: elements from their
        // table, sums from their structural parts where the rebuild made any
        for &(key, table) in SUMMARY_CATEGORIES {
            if matches!(table, "wall" | "curtain_wall" | "opening" | "slab" | "room" | "col" | "beam" | "solid") {
                continue;
            }
            let hidden = |id: &str| hidden_sql(&format!("'{table}'"), id);
            let n: i64 = db
                .query_row(
                    &format!(
                        "SELECT count(*) FROM \"{table}\" WHERE level=?1 AND {} AND NOT {}",
                        crate::counted_rows(table),
                        hidden_sql(&format!("'{table}'"), &format!("\"{table}\".id"))
                    ),
                    params![level, option],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if n == 0 {
                continue;
            }
            add(key, n as usize, 0.0, 0.0, 0.0, "");
            let mut st = db.prepare(&format!(
                "SELECT q.length, q.volume, q.material FROM struct_qty q JOIN \"{table}\" e \
                 ON e.id=q.ref WHERE e.level=?1 AND q.kind=?3 AND NOT {}",
                hidden_sql(&format!("'{table}'"), "e.id")
            ))?;
            let rows = st.query_map(params![level, option, crate::struct_ext::quantity_kind(table)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            for r in rows {
                let (l, v, m): (f64, f64, String) = r?;
                add(key, 0, l, 0.0, v, &m);
            }
        }
        // layered roofs and ceilings: the area of each is that of its largest layer, the volume of all
        for table in ["roof", "ceiling"] {
            let (area, volume): (f64, f64) = db.query_row(
                &format!(
                    "SELECT coalesce(sum(a),0), coalesce(sum(v),0) FROM (SELECT max(q.area) a, sum(q.volume) v \
                     FROM {table}_qty q JOIN {table} e ON e.id=q.{table} WHERE e.level=?1 AND NOT {} GROUP BY e.id)",
                    hidden_sql(&format!("'{table}'"), "e.id")
                ),
                params![level, option],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            add(table, 0, 0.0, area, volume, "");
        }
        let stairs: f64 = db.query_row(
            &format!(
                "SELECT coalesce(sum(q.volume),0) FROM stair_qty q JOIN stair e ON e.id=q.stair \
                 WHERE e.level=?1 AND NOT {}",
                hidden_sql("'stair'", "e.id")
            ),
            params![level, option],
            |r| r.get(0),
        )?;
        add("stair", 0, 0.0, 0.0, stairs, "");
        // parametric solids (script members, plates, free forms) by their IFC class
        let mut st = db.prepare(&format!(
            "SELECT s.ifc_class, s.def, s.material, coalesce(q.volume,0) FROM solid s \
             LEFT JOIN solid_qty q ON q.solid=s.id WHERE s.void=0 AND s.level=?1 AND NOT {}",
            hidden_sql("'solid'", "s.id")
        ))?;
        let rows = st.query_map(params![level, option], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        for r in rows {
            let (class, def, m, v): (Option<String>, String, String, f64) = r?;
            let key = solid_category(class.as_deref());
            add(key, 1, if is_flat(key) { 0.0 } else { solid_length(&def) }, 0.0, v, &m);
        }
        by.retain(|c| c.count > 0);
        Ok(by)
    }

    /// Totals for the whole model: the sum over levels.
    pub fn model_totals(&self) -> Result<Totals, Error> {
        let mut t = Totals::default();
        for l in self.level_totals()? {
            t.add(&l.totals);
        }
        Ok(t)
    }
}

/// Category key and the model table behind it, as reports, the command line and headless runs
/// count them. A missing table counts as 0.
pub const COUNTED_CATEGORIES: &[(&str, &str)] = &[
    ("level", "level"),
    ("wall_type", "wall_type"),
    ("wall", "wall"),
    ("opening", "opening"),
    ("slab", "slab"),
    ("curtain_wall", "curtain_wall"),
    ("room", "room"),
    ("grid", "grid"),
    ("column", "col"),
    ("footing", "iso_footing"),
    ("strip_footing", "strip_footing"),
    ("raft", "raft"),
    ("beam", "beam"),
    ("brace", "brace"),
    ("roof", "roof"),
    ("ceiling", "ceiling"),
    ("stair", "stair"),
    ("ramp", "ramp"),
    ("railing", "railing"),
    ("mass", "mass"),
    ("mesh", "mesh"),
    ("solid", "solid"),
    ("component", "comp"),
    ("mep_run", "mep_run"),
    ("toposolid", "toposolid"),
    ("sheet", "sheet"),
];

/// Rows per category of [`COUNTED_CATEGORIES`], in that order.
pub fn category_counts(m: &Model) -> Vec<(&'static str, i64)> {
    COUNTED_CATEGORIES
        .iter()
        .map(|(k, t)| {
            let n = m
                .sql()
                .query_row(
                    &format!("SELECT count(*) FROM \"{t}\" WHERE {}", crate::counted_rows(t)),
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            (*k, n)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::LevelTotals;
    use crate::sections::tests::house;

    #[test]
    fn categories_leave_out_other_options_and_carry_roof_and_ceiling_figures() {
        use crate::{CeilingSpec, ColumnSpec, LayerSpec, Model, RoofKind, RoofSpec};
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let member_type = m.add_member_type("C", &crate::MemberShape::Rect { b: 0.3, h: 0.3 }, "Concrete").unwrap();
        let top = m.add_level("L2", 3.0).unwrap();
        let columns: Vec<i64> = [(1.0, 1.0), (3.0, 1.0)]
            .iter()
            .map(|&at| {
                let s = ColumnSpec {
                    level,
                    top_level: Some(top),
                    member_type,
                    structural: true,
                    at,
                    base_offset: 0.0,
                    top_offset: 0.0,
                    rotation: 0.0,
                    top_at: None,
                };
                m.add_column(&s).unwrap()
            })
            .collect();
        let (set, primary) = m.add_option_set("S", "A").unwrap();
        let other = m.add_option(set, "B").unwrap();
        m.add_to_option(primary, &[("col".into(), columns[0])]).unwrap();
        m.add_to_option(other, &[("col".into(), columns[1])]).unwrap();
        let slab_type = m.add_slab_type("T", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        // a flat 10 x 8 deck: a footprint roof needs a sloped edge
        let deck = |x: f64| RoofKind::Extrusion { a: (x, 0.0), b: (x + 10.0, 0.0), profile: vec![(0.0, 0.0), (10.0, 0.0)], depth: 8.0 };
        let kind = deck(0.0);
        m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        let outer = vec![(0.0, 0.0), (5.0, 0.0), (5.0, 4.0), (0.0, 4.0)];
        m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.6, outer, holes: vec![] }).unwrap();

        let stair = m.add_stair(&crate::StairSpec::straight(level, top, (0.0, 20.0), 0.0)).unwrap();
        // one footing, one solid and one roof stay, one of each sits in the other option
        let footing = |m: &mut Model, x: f64| {
            let spec = crate::FootingSpec {
                level,
                column: None,
                at: (x, 30.0),
                rotation: 0.0,
                round: false,
                steps: vec![crate::FootingStep { w: 1.5, l: 1.5, h: 0.5 }],
                top_offset: 0.0,
                material: "Concrete".into(),
            };
            m.add_footing(&spec).unwrap()
        };
        let solid = |m: &mut Model, x: f64| {
            use ddc_geom::v2;
            let square = vec![v2(x, 40.0), v2(x + 1.0, 40.0), v2(x + 1.0, 41.0), v2(x, 41.0)];
            let form = crate::SolidForm::Extrusion { profile: crate::SolidSection::polygon(square), start: 0.0, end: 1.0 };
            let spec = crate::SolidSpec {
                level,
                name: "s".into(),
                void: false,
                material: "Concrete".into(),
                frame: crate::SolidFrame::default(),
                form,
                ifc: None,
            };
            m.add_solid(&spec).unwrap()
        };
        footing(&mut m, 0.0);
        solid(&mut m, 0.0);
        let (far_footing, far_solid) = (footing(&mut m, 5.0), solid(&mut m, 5.0));
        let kind = deck(20.0);
        let far_roof = m.add_roof(&RoofSpec { level, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        let others = [("iso_footing".into(), far_footing), ("solid".into(), far_solid), ("roof".into(), far_roof)];
        m.add_to_option(other, &others).unwrap();

        let all = m.level_totals().unwrap();
        let of = |key: &str| all[0].categories.iter().find(|c| c.key == key).unwrap().clone();
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} for {b}");
        assert_eq!(of("column").count, 1);
        near(of("column").volume, 0.3 * 0.3 * 3.0);
        near(of("roof").area, 80.0);
        near(of("roof").volume, 80.0 * 0.2);
        near(of("ceiling").area, 20.0);
        near(of("ceiling").volume, 20.0 * 0.2);
        let written: f64 = m.sql().query_row("SELECT volume FROM stair_qty WHERE stair=?1", [stair], |r| r.get(0)).unwrap();
        assert!(written > 0.0);
        near(of("stair").volume, written);
        assert_eq!((of("footing").count, of("solid").count, of("roof").count), (1, 1, 1));
        near(of("footing").volume, 1.5 * 1.5 * 0.5);
        near(of("solid").volume, 1.0);
    }

    #[test]
    fn totals_sum_levels_and_match_house() {
        let (m, _) = house();
        let lv = m.level_totals().unwrap();
        assert_eq!(lv.len(), 2);
        assert_eq!((lv[0].name.as_str(), lv[1].name.as_str()), ("L1", "L2"));
        let all = m.model_totals().unwrap();
        let (a, b) = (&lv[0].totals, &lv[1].totals);
        assert_eq!(a.walls, 4);
        assert_eq!((a.doors, a.windows), (1, 1));
        // 6×4 Brick 200 walls, inward: 4 walls, footprint area = 6·4 − 5.6·3.6 = 3.84
        assert!(
            (a.wall_plan_area - 3.84).abs() < 1e-9,
            "{}",
            a.wall_plan_area
        );
        // they end at the slab, 3 + 0.25 y: south 3 m, north 4 m, the side walls 3.5 m on average; mitred
        // corners give (6 + 5.6) / 2 * 0.2 = 1.16 m2 and (4 + 3.6) / 2 * 0.2 = 0.76 m2 in plan
        let gross = 1.16 * (3.0 + 4.0) + 2.0 * 0.76 * 3.5;
        assert!((a.wall_volume - (gross - 0.9 * 2.1 * 0.2 - 1.5 * 1.5 * 0.2)).abs() < 1e-6, "{}", a.wall_volume);
        // face area: axis length times height, minus the door and the window; not the footprint
        let face = 6.0 * (3.0 + 4.0) + 2.0 * 4.0 * 3.5 - 0.9 * 2.1 - 1.5 * 1.5;
        assert!((a.wall_face_area - face).abs() < 1e-9, "{}", a.wall_face_area);
        assert!((a.door_area - 0.9 * 2.1).abs() < 1e-9 && (a.window_area - 1.5 * 1.5).abs() < 1e-9);
        let cat = |k: &str| lv[0].categories.iter().find(|c| c.key == k).map_or(-1.0, |c| c.area);
        assert!((cat("wall") - a.wall_face_area).abs() < 1e-12);
        assert!((cat("door") - a.door_area).abs() < 1e-12);
        let wall_len = lv[0].categories.iter().find(|c| c.key == "wall").map_or(0.0, |c| c.length);
        assert!((wall_len - 20.0).abs() < 1e-9, "wall axis length: {wall_len}");
        assert_eq!(a.slabs, 1);
        assert_eq!(b.slabs, 1);
        assert!((a.slab_area - 24.0).abs() < 1e-9);
        assert_eq!(a.rooms + b.rooms, all.rooms);
        assert_eq!(a.curtains + b.curtains, 1);
        assert_eq!(all.walls, a.walls + b.walls);
        assert!((all.slab_volume - (a.slab_volume + b.slab_volume)).abs() < 1e-12);
        assert!((all.wall_volume - (a.wall_volume + b.wall_volume)).abs() < 1e-12);
        assert!(all.curtain_panel_area > 0.0);
    }

    /// The summary lists what the model holds: an empty level lists nothing, a model of script
    /// members lists members with their length and mass and no walls.
    #[test]
    fn categories_list_only_what_the_level_holds() {
        use crate::{Model, SolidForm, SolidFrame, SolidIfc, SolidSection, SolidSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        assert_eq!(m.level_totals().unwrap()[0].categories, vec![]);
        let sq = vec![
            ddc_geom::v2(0.0, 0.0),
            ddc_geom::v2(0.1, 0.0),
            ddc_geom::v2(0.1, 0.1),
            ddc_geom::v2(0.0, 0.1),
        ];
        for (class, len) in [(Some("IfcMember"), 4.0), (Some("IfcMember"), 2.0), (None, 1.0)] {
            m.add_solid(&SolidSpec {
                level: lv,
                name: "bar".into(),
                void: false,
                material: "Steel S355".into(),
                ifc: class.map(|c| SolidIfc { class: c.into(), predefined: "MEMBER".into() }),
                frame: SolidFrame::default(),
                form: SolidForm::Extrusion { profile: SolidSection::polygon(sq.clone()), start: 0.0, end: len },
            })
            .unwrap();
        }
        let c = &m.level_totals().unwrap()[0].categories;
        let keys: Vec<&str> = c.iter().map(|c| c.key).collect();
        assert_eq!(keys, ["member", "solid"]);
        let mem = &c[0];
        assert_eq!(mem.count, 2);
        assert!((mem.length - 6.0).abs() < 1e-9, "{}", mem.length);
        assert!((mem.volume - 0.06).abs() < 1e-6, "{}", mem.volume);
        assert!((mem.mass - 0.06 * 7850.0).abs() < 1e-2, "{}", mem.mass);
        assert!(!mem.guessed);
        // without a density of its own the material weighs by its name, and the sum says so
        let bare = crate::MaterialSpec { density: None, ..crate::material_defaults("Steel S355") };
        m.set_material("Steel S355", &bare).unwrap();
        let c = &m.level_totals().unwrap()[0].categories;
        assert!(c[0].guessed && c[0].mass > 0.0, "{:?}", c[0]);
    }

    /// Two floors drawn as solids, 0.25 and 0.20 m thick: no "length 0.45", a beam keeps its own.
    #[test]
    fn flat_solids_have_no_length() {
        use crate::{Model, SolidForm, SolidFrame, SolidIfc, SolidSection, SolidSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let sq = vec![ddc_geom::v2(0.0, 0.0), ddc_geom::v2(4.0, 0.0), ddc_geom::v2(4.0, 3.0), ddc_geom::v2(0.0, 3.0)];
        let flat = [("IfcSlab", 0.25), ("IfcSlab", 0.2), ("IfcPlate", 0.02), ("IfcFooting", 0.5)];
        for (class, depth) in flat.into_iter().chain([("IfcBeam", 5.0)]) {
            m.add_solid(&SolidSpec {
                level: lv,
                name: "part".into(),
                void: false,
                material: "C30/37".into(),
                ifc: Some(SolidIfc { class: class.into(), predefined: "NOTDEFINED".into() }),
                frame: SolidFrame::default(),
                form: SolidForm::Extrusion { profile: SolidSection::polygon(sq.clone()), start: 0.0, end: depth },
            })
            .unwrap();
        }
        let c = &m.level_totals().unwrap()[0].categories;
        for x in c {
            let want = if x.key == "beam" { 5.0 } else { 0.0 };
            assert!((x.length - want).abs() < 1e-9, "{}: length {}", x.key, x.length);
            assert!(x.volume > 0.0, "{}: no volume", x.key);
        }
        assert_eq!(c.iter().find(|x| x.key == "slab").map(|x| x.count), Some(2));
    }

    #[test]
    fn option_filter_hides_walls_slabs_and_hosted_openings() {
        let (mut m, ids) = house();
        let (slab, slab_lv): (i64, i64) = m
            .sql()
            .query_row("SELECT id, level FROM slab ORDER BY id LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let before = m.level_totals().unwrap();
        let (set, _a) = m.add_option_set("S", "A").unwrap();
        let b = m.add_option(set, "B").unwrap();
        let items = [("wall".to_string(), ids[0]), ("slab".to_string(), slab)];
        m.add_to_option(b, &items).unwrap();
        let at = |v: &[LevelTotals], l: i64| v.iter().find(|t| t.level == l).unwrap().totals.clone();
        let primary = m.level_totals().unwrap();
        let shown = m.level_totals_in(Some(b)).unwrap();
        assert_eq!(at(&primary, slab_lv).slabs + 1, at(&before, slab_lv).slabs);
        assert_eq!(at(&shown, slab_lv).slabs, at(&before, slab_lv).slabs);
        let l1 = before[0].level;
        let (p, s) = (at(&primary, l1), at(&shown, l1));
        assert_eq!((p.walls, p.doors, p.windows), (3, 0, 1), "door goes with its hidden wall");
        assert_eq!((s.walls, s.doors, s.windows), (4, 1, 1));
        let sum: usize = before.iter().map(|t| t.totals.walls).sum();
        assert_eq!(m.model_totals().unwrap().walls + 1, sum);
    }

    fn plan(m: &crate::Model, sql: &str) -> String {
        let mut st = m.sql().prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let args = vec![1i64; st.parameter_count()];
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3)).unwrap();
        rows.map(|r| r.unwrap()).collect::<Vec<_>>().join(" | ")
    }

    /// A wall's openings are found by index, not by reading every opening of the model.
    #[test]
    fn openings_of_a_wall_are_found_by_index() {
        let (m, _) = house();
        for sql in [
            super::FACE_SQL,
            crate::walls::WALL_OPENINGS_SQL,
            "SELECT along,width FROM opening WHERE wall=1",
            "DELETE FROM opening WHERE wall=1",
        ] {
            let p = plan(&m, sql);
            assert!(p.contains("opening_wall"), "{sql}: {p}");
        }
    }

    /// A file written without the index gets it on open; undo, counts and areas stay the same.
    #[test]
    fn a_file_without_the_opening_index_gets_it_on_open() {
        let dir = std::env::temp_dir().join(format!("opening_index_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ocd").to_string_lossy().into_owned();
        let count = |m: &crate::Model| -> i64 {
            m.sql()
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='index' AND name='opening_wall'",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        };
        let want = {
            let mut m = crate::Model::open(&path).unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let layers = [crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }];
            let wt = m.add_wall_type("W", &layers).unwrap();
            let walls: Vec<i64> = (0..6)
                .map(|i| {
                    let y = 5.0 * f64::from(i);
                    m.add_wall(&crate::WallSpec {
                        level: lv,
                        wall_type: wt,
                        a: (0.0, y),
                        b: (8.0, y),
                        base_offset: 0.0,
                        height: 3.0,
                        offset0: None,
                    })
                    .unwrap()
                })
                .collect();
            // the last wall gets its door first, so id order and wall order differ
            for &w in walls.iter().rev() {
                for along in [1.0, 4.0] {
                    m.add_opening(
                        w,
                        &crate::OpeningSpec {
                            along,
                            width: 0.9,
                            sill: 0.0,
                            height: 2.1,
                            kind: "door".into(),
                        },
                    )
                    .unwrap();
                }
            }
            m.sql().execute_batch("DROP INDEX IF EXISTS opening_wall").unwrap();
            assert_eq!(count(&m), 0);
            let ids: Vec<i64> = m.plan_extents(lv).unwrap().iter().map(|e| e.id).collect();
            (m.level_totals().unwrap(), m.wall_warnings().unwrap().len(), ids, lv)
        };
        let mut m = crate::Model::open(&path).unwrap();
        assert_eq!(count(&m), 1);
        assert_eq!(m.level_totals().unwrap(), want.0);
        assert_eq!(m.wall_warnings().unwrap().len(), want.1);
        let ids: Vec<i64> = m.plan_extents(want.3).unwrap().iter().map(|e| e.id).collect();
        assert_eq!(ids, want.2, "the order of the openings is the same");
        m.undo().unwrap();
        assert_eq!(m.level_totals().unwrap()[0].totals.doors, 11);
        drop(m);
        // opening again writes no second index
        assert_eq!(count(&crate::Model::open(&path).unwrap()), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[path = "wall_face_tests.rs"]
mod wall_face_tests;
