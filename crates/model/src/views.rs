// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Views: a level plan at a cut height. The result is primitives in model coordinates (m),
//! with no paper quantities: line weights, text heights and dimension offsets are set by the sheet (ddc-io).

use ddc_geom::arc::{ArcAxis, CHORD_SAG};
use ddc_geom::crossing::{outline_at, outline_through, Cut};
use ddc_geom::layered::{Layer, Strip};
use ddc_geom::{v2, Tol};

use crate::{Error, Model};

type P = (f64, f64);
/// id, type, [ax, ay, bx, by, base_offset, height], offset0, bulge.
type RawWall = (i64, i64, [f64; 6], Option<f64>, f64);

/// A grid axis: label and segment in plan.
#[derive(Clone, Debug, PartialEq)]
pub struct GridAxis {
    pub label: String,
    pub a: P,
    pub b: P,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanViewSpec {
    pub level: i64,
    /// Cut height above the level elevation, m.
    pub cut_height: f64,
    pub grids: Vec<GridAxis>,
}

/// The side of the outer outline along which a dimension chain runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    South,
    North,
    West,
    East,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ViewPrim {
    /// A view annotation (text, detail line and region, joint element, mark, cloud).
    Anno { item: crate::Anno },
    /// A room of an area plan filled with the colour of its DIN 277 category: [outer, holes...].
    AreaFill { room: i64, rgb: [u8; 3], rings: Vec<Vec<P>> },
    /// A pane of glass an elevation looks at, seen in full: it is toned as glass under the lines.
    Pane { table: &'static str, element: i64, ring: Vec<P> },
    /// A wall layer section (fill/hatch by material, outline is the cut line).
    Cut {
        wall: i64,
        layer: usize,
        material: String,
        ring: Vec<P>,
    },
    /// A door leaf in the open position.
    DoorLeaf { opening: i64, a: P, b: P },
    /// Swing arc: the centre is the hinge; angles in degrees, counter-clockwise from `a0` to `a1`.
    DoorSwing {
        opening: i64,
        center: P,
        radius: f64,
        a0: f64,
        a1: f64,
    },
    /// A window symbol line (wall faces and glass).
    WindowLine { opening: i64, a: P, b: P },
    /// Curtain wall: two thin lines along the faces and mullion ticks; `curtain` is the curtain wall id.
    CurtainLine { curtain: i64, a: P, b: P },
    RoomTag {
        room: i64,
        pos: P,
        name: String,
        number: String,
        /// m2.
        area: f64,
        /// Floor finish id or text of the room; None on sections and where none is known.
        finish: Option<String>,
        /// On a section, the room's cut: its width along the section and its height, m; the
        /// tag stands inside it or is left off. `None` on plans.
        cut: Option<(f64, f64)>,
    },
    Grid {
        label: String,
        a: P,
        b: P,
        /// Tick marks (at the start `a`, at the end `b`).
        bubbles: (bool, bool),
    },
    /// A dimension between points on an outline side; `chain` 0 is openings, 1 is overall.
    Dim {
        side: Side,
        chain: u8,
        a: P,
        b: P,
        value: f64,
    },
    /// A model dimension object (`Model::dims`); when such dimensions exist, implicit `Dim` chains are not built.
    Annot {
        dim: i64,
        tier: i32,
        orphan: bool,
        geom: crate::DimGeom,
        /// Its dimension style; `None`: the look of the drawing standard.
        style: Option<std::sync::Arc<crate::DimStyle>>,
    },
    /// Saved measurement (`Model::measures_in_view`): a line `a`-`b` (equal points when it has
    /// no span) and its number; `value` None says why in `reason` (never a zero).
    Measure {
        measure: i64,
        a: P,
        b: P,
        value: Option<f64>,
        unit: &'static str,
        reason: String,
        /// False when the number does not move with the elements.
        follows: bool,
    },
    /// An element tag (`Model::tags`): the head at `tag.head`, the leader to `tag.anchor`.
    Tag { tag: crate::Tag },
    /// An element section in a cut, coordinates (s, z): outer outlines counter-clockwise, holes
    /// clockwise; `element` is the id of a wall, slab, opening (frame, leaf, glass) or curtain wall.
    SectionCut {
        /// Element table: wall, opening, slab, curtain_wall (ids are unique only within a table).
        table: &'static str,
        element: i64,
        material: String,
        rings: Vec<P>,
        holes: Vec<Vec<P>>,
    },
    /// A visible projection edge in a section/elevation.
    Edge {
        table: &'static str,
        element: i64,
        class: LineClass,
        a: P,
        b: P,
    },
    /// A level line with elevation `elevation` (m), the label at end `b`.
    Level {
        name: String,
        elevation: f64,
        a: P,
        b: P,
    },
}

/// Projection line class: the element is cut by the section plane or lies behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineClass {
    Projection,
    Beyond,
    /// Above the cut plane, inside the view range: drawn dashed.
    Overhead,
    /// Stand-in of a stair or ramp that cannot be built: dashed and crossed, on a layer of its own.
    Unbuilt,
}

/// Element, outlines in plan, bottom and top of the stand-in of one that cannot be built.
pub(crate) type StandIn = (i64, Vec<Vec<ddc_geom::V2>>, [f64; 2]);

/// Sides and diagonals of the stand-in outlines of a stair or ramp that cannot be built.
pub fn stand_in_lines(rings: &[Vec<ddc_geom::V2>]) -> Vec<(ddc_geom::V2, ddc_geom::V2)> {
    let mut out = vec![];
    for r in rings {
        let n = r.len();
        out.extend((0..n).map(|k| (r[k], r[(k + 1) % n])));
        if n >= 4 {
            out.extend([(r[0], r[n / 2]), (r[n / 4], r[n / 4 + n / 2])]);
        }
    }
    out
}

pub(crate) fn unbuilt_edges(table: &'static str, element: i64, rings: &[Vec<ddc_geom::V2>]) -> Vec<ViewPrim> {
    let edge = |(a, b): (ddc_geom::V2, ddc_geom::V2)| ViewPrim::Edge {
        table,
        element,
        class: LineClass::Unbuilt,
        a: (a.x, a.y),
        b: (b.x, b.y),
    };
    stand_in_lines(rings).into_iter().map(edge).collect()
}

/// How far under its base a section draws a stand-in whose top lies lower, m.
const STAND_IN_DROP: f64 = 1.0;

impl Model {
    /// Stairs and ramps that cannot be built where the section line from `o` along `u` crosses them:
    /// a crossed frame between their two ends, in section coordinates.
    pub(crate) fn unbuilt_cuts(&self, o: ddc_geom::V2, u: ddc_geom::V2) -> Result<Vec<ViewPrim>, Error> {
        let mut out = vec![];
        for (table, all) in [("stair", crate::stairs::unbuilt(&self.db)?), ("ramp", crate::ramps::unbuilt(&self.db)?)] {
            for (id, rings, [z0, z1]) in all {
                // a top far down would stretch the view to its height
                let z1 = z1.max(z0 - STAND_IN_DROP);
                for r in &rings {
                    for (s0, s1) in ddc_geom::section::line_intervals(std::slice::from_ref(r), o, u) {
                        let frame = vec![v2(s0, z0), v2(s1, z0), v2(s1, z1), v2(s0, z1)];
                        out.extend(unbuilt_edges(table, id, &[frame]));
                    }
                }
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanView {
    pub prims: Vec<ViewPrim>,
    /// [xmin, ymin, xmax, ymax] of wall sections (without dimensions), m.
    pub bbox: [f64; 4],
    /// Style of the outer chains in `prims`; `None`: as the drawing standard says.
    pub dims: Option<std::sync::Arc<crate::DimStyle>>,
}

impl PlanView {
    pub fn count(&self, f: impl Fn(&ViewPrim) -> bool) -> usize {
        self.prims.iter().filter(|p| f(p)).count()
    }
}

#[derive(Clone)]
pub(crate) struct WallRow {
    pub(crate) id: i64,
    pub(crate) a: P,
    pub(crate) b: P,
    pub(crate) base_offset: f64,
    pub(crate) height: f64,
    pub(crate) offset0: f64,
    pub(crate) total: f64,
    pub(crate) mats: Vec<String>,
    pub(crate) thick: Vec<f64>,
    pub(crate) arc: Option<ArcAxis>,
    /// Top polyline (u, h above the bottom), None means flat.
    pub(crate) top: Option<Vec<(f64, f64)>>,
    /// Top of the core layers where it differs from `top`.
    pub(crate) core: crate::layer_core::CoreTop,
    /// Bottom polyline (u, dz above the bottom), None means flat.
    pub(crate) base: Option<Vec<(f64, f64)>>,
}

impl WallRow {
    /// The point at axis position `t` from `a`, offset `o` to the left of the axis (on an arc, along the face circle).
    pub(crate) fn at(&self, t: f64, o: f64) -> P {
        match &self.arc {
            Some(ax) => {
                let a = ax.angle_at(t);
                let r = ax.radius_at(o);
                (ax.center.x + r * a.cos(), ax.center.y + r * a.sin())
            }
            None => {
                let (d, n) = self.frame();
                (self.a.0 + d.0 * t + n.0 * o, self.a.1 + d.1 * t + n.1 * o)
            }
        }
    }
    /// The inverse of `at`: (along the axis, offset).
    fn local(&self, p: P) -> P {
        match &self.arc {
            Some(ax) => {
                let r = ((p.0 - ax.center.x).powi(2) + (p.1 - ax.center.y).powi(2)).sqrt();
                (ax.param_of(v2(p.0, p.1)), ax.sigma() * (ax.radius - r))
            }
            None => {
                let (d, n) = self.frame();
                let q = (p.0 - self.a.0, p.1 - self.a.1);
                (q.0 * d.0 + q.1 * d.1, q.0 * n.0 + q.1 * n.1)
            }
        }
    }
    /// The left axis normal at `t`.
    fn normal(&self, t: f64) -> P {
        match &self.arc {
            Some(ax) => {
                let u = ax.tangent_at(t);
                (-u.y, u.x)
            }
            None => self.frame().1,
        }
    }
    pub(crate) fn frame(&self) -> (P, P) {
        let (dx, dy) = (self.b.0 - self.a.0, self.b.1 - self.a.1);
        let len = (dx * dx + dy * dy).sqrt();
        let d = (dx / len, dy / len);
        (d, (-d.1, d.0))
    }
}

struct OpRow {
    id: i64,
    along: f64,
    width: f64,
    sill: f64,
    height: f64,
    kind: String,
    side: bool,
    hinge: bool,
}

/// The part of `r` (along an arc axis, offset) on the wall side of one side of opening `o`.
/// An edge along a face keeps its offset, so the crossing is exact.
fn clip_side(ax: &ArcAxis, r: &[P], o: &OpRow, end: bool) -> Vec<P> {
    let g = |p: P| {
        let d = p.0 - ax.opening_side(o.along, o.width, end, p.1);
        if end { d } else { -d }
    };
    let mut out = vec![];
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        let (gp, gq) = (g(p), g(q));
        if gp >= 0.0 {
            out.push(p);
        }
        if (gp >= 0.0) != (gq >= 0.0) {
            let k = gp / (gp - gq);
            out.push((p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k));
        }
    }
    out
}

/// Axis spans (u0, u1) where the top profile (u, h) is above `rel`.
fn high_spans(top: &[(f64, f64)], rel: f64) -> Vec<(f64, f64)> {
    let mut us: Vec<f64> = top.iter().map(|p| p.0).collect();
    for w in top.windows(2) {
        let (p, q) = (w[0], w[1]);
        if (p.1 - rel) * (q.1 - rel) < 0.0 && q.0 > p.0 {
            us.push(p.0 + (q.0 - p.0) * (rel - p.1) / (q.1 - p.1));
        }
    }
    us.sort_by(f64::total_cmp);
    us.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    let h = |u: f64| {
        top.windows(2)
            .find(|w| u >= w[0].0 && u <= w[1].0 && w[1].0 > w[0].0)
            .map_or(0.0, |w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0))
    };
    let mut out: Vec<(f64, f64)> = vec![];
    for w in us.windows(2) {
        if w[1] - w[0] > 1e-12 && h((w[0] + w[1]) / 2.0) > rel {
            match out.last_mut() {
                Some(l) if (l.1 - w[0]).abs() < 1e-9 => l.1 = w[1],
                _ => out.push((w[0], w[1])),
            }
        }
    }
    out
}

/// Clipping a polygon by the half-plane `dot(p - o, d) >= 0`.
pub(crate) fn clip(ring: &[P], o: P, d: P) -> Vec<P> {
    let f = |p: P| (p.0 - o.0) * d.0 + (p.1 - o.1) * d.1;
    let mut out = vec![];
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let (fp, fq) = (f(p), f(q));
        if fp >= 0.0 {
            out.push(p);
        }
        if (fp >= 0.0) != (fq >= 0.0) {
            let t = fp / (fp - fq);
            out.push((p.0 + t * (q.0 - p.0), p.1 + t * (q.1 - p.1)));
        }
    }
    out
}

fn area(r: &[P]) -> f64 {
    let mut s = 0.0;
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        s += p.0 * q.1 - q.0 * p.1;
    }
    s / 2.0
}

fn ang(v: P) -> f64 {
    let a = v.1.atan2(v.0).to_degrees();
    let a = if a < 0.0 { a + 360.0 } else { a };
    // Removes -0/360 and rounding noise so the output is byte-for-byte stable.
    (a * 1e9).round() / 1e9 % 360.0
}

/// Walls of a level, their joined outlines, and what each gives up to the walls that cross it.
pub(crate) type LoadedWalls = (Vec<WallRow>, ddc_geom::arc::Walls, Vec<Vec<Cut>>);

/// Level walls by id and their joined layer outlines (joints use all walls of the level).
pub(crate) fn load_walls(
    db: &rusqlite::Connection,
    level: i64,
    elev: f64,
    tol: Tol,
) -> Result<LoadedWalls, Error> {
    load_walls_at(db, level, elev, tol, None)
}

/// Levels closer than this are one storey, m: a split floor, a second building's own levels.
const STOREY: f64 = 1.5;

/// Lower levels with a wall that reaches above the world height `z`, with their elevations.
/// A wall with a top profile reaches as high as the highest point of the profile.
pub(crate) fn levels_below_through(db: &rusqlite::Connection, elev: f64, z: f64) -> Result<Vec<(i64, f64)>, Error> {
    let mut st = db.prepare_cached(
        "SELECT l.id, l.elevation, l.elevation + w.base_offset, w.height, w.top_profile FROM level l \
         JOIN wall w ON w.level=l.id WHERE l.elevation <= ?1 AND (l.elevation + w.base_offset + w.height > ?2 \
         OR w.top_profile IS NOT NULL) ORDER BY l.elevation, l.id",
    )?;
    let mut rows = st.query([elev - STOREY, z])?;
    let mut out: Vec<(i64, f64)> = vec![];
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        if out.last().is_some_and(|l| l.0 == id) {
            continue;
        }
        let top: Option<String> = r.get(4)?;
        let height = match top.as_deref().and_then(crate::walls::parse_top_profile) {
            Some(t) => t.iter().fold(0.0f64, |m, p| m.max(p.1)),
            None => r.get(3)?,
        };
        if r.get::<_, f64>(2)? + height > z {
            out.push((id, r.get(1)?));
        }
    }
    Ok(out)
}

/// `load_walls` with leaning walls taken at `cut` above the level (a plan's cut height): axis
/// and layers of their horizontal section there, joins solved at that height.
pub(crate) fn load_walls_at(
    db: &rusqlite::Connection,
    level: i64,
    elev: f64,
    tol: Tol,
    cut: Option<f64>,
) -> Result<LoadedWalls, Error> {
    let mut walls: Vec<WallRow> = vec![];
    {
        let mut st = db.prepare(
                "SELECT id,wtype,ax,ay,bx,by,base_offset,height,offset0,bulge,top_profile FROM wall WHERE level=?1 ORDER BY id",
            )?;
        let mut ls = db.prepare(
            "SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos",
        )?;
        let rows: Vec<(RawWall, Option<String>)> = st
            .query_map([level], |r| {
                let mut f = [0.0; 6];
                for (k, s) in f.iter_mut().enumerate() {
                    *s = r.get(k + 2)?;
                }
                Ok((
                    (r.get(0)?, r.get(1)?, f, r.get(8)?, r.get(9)?),
                    r.get::<_, Option<String>>(10)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        let mut shapes = crate::cuts::Shapes::default();
        for ((id, wt, f, off, bulge), top) in rows {
            let layers: Vec<(String, f64)> = ls
                .query_map([wt], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let total: f64 = layers.iter().map(|l| l.1).sum();
            let arc = if bulge != 0.0 {
                Some(
                    ArcAxis::new(v2(f[0], f[1]), v2(f[2], f[3]), bulge, tol)
                        .map_err(|e| Error::Geom(format!("wall {id}: arc {e}")))?,
                )
            } else {
                None
            };
            walls.push(WallRow {
                id,
                a: (f[0], f[1]),
                b: (f[2], f[3]),
                base_offset: f[4],
                height: f[5],
                offset0: off.unwrap_or(-total / 2.0),
                total,
                mats: layers.iter().map(|l| l.0.clone()).collect(),
                thick: layers.iter().map(|l| l.1).collect(),
                arc,
                core: match top {
                    Some(_) => crate::layer_core::core_top(db, id, wt)?,
                    None => Default::default(),
                },
                top: top.as_deref().and_then(crate::walls::parse_top_profile),
                base: if bulge == 0.0 {
                    crate::cuts::base_profile(db, &mut shapes, id)?
                } else {
                    None
                },
            });
        }
    }
    // Joints are computed over all walls of the level: junction drawing does not depend on the cut height.
    let mut strips: Vec<Strip> = walls
        .iter()
        .map(|w| Strip {
            a: v2(w.a.0, w.a.1),
            b: v2(w.b.0, w.b.1),
            layers: w.thick.iter().map(|&t| Layer::new(t)).collect(),
            offset0: w.offset0,
            base: elev + w.base_offset,
            height: w.height,
        })
        .collect();
    if let Some(c) = cut {
        for (w, s) in walls.iter_mut().zip(strips.iter_mut()) {
            let l = crate::walls::effective_lean(db, w.id, w.top.is_some())?;
            if l.is_plain() {
                continue;
            }
            let high = w.top.iter().flatten().fold(w.height, |h, p| h.max(p.1));
            let z = (c - w.base_offset).clamp(0.0, high);
            let bulge = w.arc.map_or(0.0, |a| a.bulge);
            let at = ddc_geom::wall_lean::strip_at(s, bulge, &l, z);
            if bulge != 0.0 {
                // the concentric arc of the section: same sweep, ends moved radially
                w.arc = Some(
                    ArcAxis::new(at.a, at.b, bulge, tol)
                        .map_err(|e| Error::Geom(format!("wall {}: arc {e}", w.id)))?,
                );
            }
            w.a = (at.a.x, at.a.y);
            w.b = (at.b.x, at.b.y);
            w.offset0 = at.offset0;
            w.thick = at.layers.iter().map(|x| x.thickness).collect();
            w.total = w.thick.iter().sum();
            *s = Strip {
                base: elev + w.base_offset,
                ..at
            };
        }
    }
    let geom = |e| Error::Geom(format!("{e}"));
    let bulges: Vec<f64> = walls
        .iter()
        .map(|w| w.arc.map_or(0.0, |a| a.bulge))
        .collect();
    let ids: Vec<i64> = walls.iter().map(|w| w.id).collect();
    let prefs = crate::wall_edit::join_prefs(db, &ids)?;
    let (joined, left_out) = crate::walls::join_tolerant(&strips, &bulges, &prefs, tol).map_err(geom)?;
    let crossed = crate::wall_cross::crossed(db, &ids, &strips, &bulges, &joined, &left_out)?.cuts;
    Ok((walls, joined, crossed))
}

impl Model {
    /// A level plan: sections of walls cut by the section plane, with gaps at openings,
    /// door/window symbols, room tags, axes, dimension chains along the outer walls.
    pub fn plan_view(&self, spec: &PlanViewSpec) -> Result<PlanView, Error> {
        self.kept_view(crate::changes::Drawn::Plan, || format!("{spec:?}"), || self.draw_plan(spec, false))
    }

    /// What the plan of `level` cut at `cut_height` shows of the walls of lower levels that reach
    /// over the plane, with their doors and windows: the same lines `plan_view` has.
    pub fn walls_through(&self, level: i64, cut_height: f64) -> Result<Vec<ViewPrim>, Error> {
        use rusqlite::OptionalExtension as _;
        let elev: Option<f64> =
            self.db.query_row("SELECT elevation FROM level WHERE id=?1", [level], |r| r.get(0)).optional()?;
        let Some(elev) = elev.filter(|_| cut_height.is_finite()) else {
            return Ok(vec![]);
        };
        if levels_below_through(&self.db, elev, elev + cut_height)?.is_empty() {
            return Ok(vec![]);
        }
        let spec = PlanViewSpec { level, cut_height, grids: vec![] };
        let v = self.kept_view(crate::changes::Drawn::Plan, || format!("through {spec:?}"), || self.draw_plan(&spec, true))?;
        Ok(v.prims)
    }

    /// The rooms of a level that a view filter or an override gives a fill colour.
    fn painted_rooms(&self, level: i64) -> Result<Vec<ViewPrim>, Error> {
        let paint = self.view_paint(crate::phases::ViewKey::Plan(level))?;
        let mut st = self.db.prepare("SELECT id FROM room WHERE level=?1 ORDER BY id")?;
        let ids: Vec<i64> = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let mut out = vec![];
        for id in ids {
            let Some((e, fill)) = paint.elem("room", id).and_then(|e| Some((e, e.over.fill?))) else { continue };
            let Some(q) = self.room_quantities(id)?.filter(|_| !e.hidden) else { continue };
            // paper has no transparency here: the colour is paled towards white instead
            let t = u32::from(e.over.transparency.unwrap_or(0).min(100));
            let rgb = [16, 8, 0].map(|k| {
                let c = (fill >> k) & 0xFF;
                (c + (255 - c) * t / 100) as u8
            });
            out.push(ViewPrim::AreaFill { room: id, rgb, rings: q.rings });
        }
        Ok(out)
    }

    /// `through`: only the walls of lower levels.
    fn draw_plan(&self, spec: &PlanViewSpec, through: bool) -> Result<PlanView, Error> {
        let tol = Tol::default();
        let db = &self.db;
        let elev: f64 = db
            .query_row(
                "SELECT elevation FROM level WHERE id=?1",
                [spec.level],
                |r| r.get(0),
            )
            .map_err(|_| Error::Invalid(format!("level {} not found", spec.level)))?;
        if !spec.cut_height.is_finite() {
            return Err(Error::Invalid("cut height must be finite".into()));
        }
        // the level's own walls, then those of lower levels: of these only what the plane cuts
        let z = elev + spec.cut_height;
        let mut sets = vec![];
        if !through {
            sets.push((load_walls_at(db, spec.level, elev, tol, Some(spec.cut_height))?, spec.cut_height));
        }
        for (l, e) in levels_below_through(db, elev, z)? {
            sets.push((load_walls_at(db, l, e, tol, Some(z - e))?, z - e));
        }
        let mut prims = vec![];
        // an area plan: the rooms filled by their DIN 277 category, under everything else
        if through {
            // the areas belong to the level itself
        } else if self.is_area_plan(spec.level)? {
            for r in self.area_rooms(Some(spec.level))? {
                if let (Some(c), false) = (r.cat, r.rings.is_empty()) {
                    prims.push(ViewPrim::AreaFill { room: r.room, rgb: c.rgb(), rings: r.rings });
                }
            }
        } else if let Some(s) = self.shown_area_scheme(spec.level)? {
            // an own area scheme: its drawn areas, which belong to no room
            for a in self.scheme_areas(&s, spec.level)? {
                prims.push(ViewPrim::AreaFill { room: 0, rgb: a.rgb, rings: a.rings });
            }
        } else {
            prims.extend(self.painted_rooms(spec.level)?);
        }
        let mut ops_all: Vec<(usize, OpRow)> = vec![];
        let mut op_st = db.prepare(
            "SELECT id,along,width,sill,height,kind,swing_side,swing_hinge FROM opening WHERE wall=?1 ORDER BY along, id",
        )?;
        let off_cut = self.openings_off_cut(spec.level, spec.cut_height)?;
        let double_from = self.detail_rules()?.door_double_from;
        let (phases, shown) = (self.phase_index()?, self.view_phase(crate::phases::ViewKey::Plan(spec.level))?);
        let hosts: std::collections::HashSet<i64> =
            self.host_cuts()?.into_iter().filter(|h| h.1 == "wall").map(|h| h.2).collect();
        let all = sets.iter().enumerate().flat_map(|(s, ((walls, joined, crossed), cut))| {
            walls.iter().enumerate().map(move |(i, w)| (i, w, joined, &crossed[i], *cut, s == 0 && !through))
        });
        for (i, w, joined, crossed, cut_height, own) in all {
            ddc_geom::cancel::check().map_err(|_| Error::Cancelled)?;
            let rel = cut_height - w.base_offset;
            // under a roof the top follows the profile: cut where the wall is above the plane, "behind" it below
            let profiled = w.top.as_ref();
            let hmax = profiled.map_or(w.height, |t| t.iter().fold(0.0f64, |m, p| m.max(p.1)));
            if !(rel >= 0.0 && rel < hmax) {
                // a low wall (parapet, upstand) is seen from above: its footprint as projection
                if rel >= hmax && own {
                    let rings = joined.rings[i].iter().enumerate();
                    let rings = rings.flat_map(|(l, ps)| ps.iter().map(move |p| (l, p.tessellate(CHORD_SAG))));
                    for r in rings.flat_map(|(l, r)| outline_through(&r, l, crossed)) {
                        for k in 0..r.len() {
                            let (a, b) = (r[k], r[(k + 1) % r.len()]);
                            prims.push(ViewPrim::Edge {
                                table: "wall",
                                element: w.id,
                                class: LineClass::Projection,
                                a: (a.x, a.y),
                                b: (b.x, b.y),
                            });
                        }
                    }
                }
                continue;
            }
            let ops: Vec<OpRow> = op_st
                .query_map([w.id], |r| {
                    Ok(OpRow {
                        id: r.get(0)?,
                        along: r.get(1)?,
                        width: r.get(2)?,
                        sill: r.get(3)?,
                        height: r.get(4)?,
                        kind: r.get(5)?,
                        side: r.get::<_, i64>(6)? != 0,
                        hinge: r.get::<_, i64>(7)? != 0,
                    })
                })?
                .collect::<Result<_, _>>()?;
            let (cut, uncut): (Vec<OpRow>, Vec<OpRow>) =
                ops.into_iter().partition(|o| rel >= o.sill && rel < o.sill + o.height);
            let uncut = uncut.iter().filter(|o| own && off_cut.contains(&o.id));
            // cut by a placed component: the section of the cut body, not the rectangles
            let holed = match hosts.contains(&w.id) {
                true => self.cut_section_layers("wall", w.id, z)?,
                false => None,
            };
            for (l, rings) in holed.iter().flatten() {
                for r in rings.iter().filter(|r| ddc_geom::poly::area(r) > 1e-9) {
                    prims.push(ViewPrim::Cut {
                        wall: w.id,
                        layer: *l as usize,
                        material: w.mats.get(*l as usize).cloned().unwrap_or_default(),
                        ring: r.iter().map(|p| (p.x, p.y)).collect(),
                    });
                }
            }
            for (l, profs) in joined.rings[i].iter().enumerate().filter(|_| holed.is_none()) {
                // the piece between three walls and more belongs to one of them
                let between = joined.fillers.iter().zip(&joined.filler_owners).filter(|(_, o)| **o == (i, l)).map(|(f, _)| f.clone());
                let whole = profs.iter().map(|pr| pr.tessellate(CHORD_SAG)).chain(between);
                for ring in whole.flat_map(|r| outline_at(&r, l, crossed, z)) {
                    let ring: Vec<P> = ring.iter().map(|p| (p.x, p.y)).collect();
                    // Solid axis intervals between openings: (-inf, s1], [e1, s2], ..., [en, +inf).
                    let mut lo: Option<f64> = None;
                    let mut cuts: Vec<(Option<f64>, Option<f64>)> = vec![];
                    for o in &cut {
                        cuts.push((lo, Some(o.along)));
                        lo = Some(o.along + o.width);
                    }
                    cuts.push((lo, None));
                    // axis spans where the top profile is below the plane are not cut (top view)
                    let mut lows: Vec<(Option<f64>, Option<f64>)> = vec![];
                    if let Some(t) = profiled {
                        let len = t.last().map_or(0.0, |p| p.0);
                        let hi = high_spans(t, rel);
                        if !(hi.len() == 1 && hi[0].0 <= 1e-9 && hi[0].1 >= len - 1e-9) {
                            let b = |u: f64| if u <= 1e-9 || u >= len - 1e-9 { None } else { Some(u) };
                            let mut next = vec![];
                            for &(s0, e0) in &cuts {
                                for &(h0, h1) in &hi {
                                    let lo2 = s0.unwrap_or(f64::NEG_INFINITY).max(if h0 <= 1e-9 { f64::NEG_INFINITY } else { h0 });
                                    let hi2 = e0.unwrap_or(f64::INFINITY).min(if h1 >= len - 1e-9 { f64::INFINITY } else { h1 });
                                    if hi2 - lo2 > 1e-9 {
                                        next.push(((lo2.is_finite()).then_some(lo2), (hi2.is_finite()).then_some(hi2)));
                                    }
                                }
                            }
                            cuts = next;
                            let mut at = 0.0;
                            for &(h0, h1) in &hi {
                                if h0 - at > 1e-9 {
                                    lows.push((b(at), Some(h0)));
                                }
                                at = h1;
                            }
                            if len - at > 1e-9 {
                                lows.push((b(at), None));
                            }
                            if hi.is_empty() {
                                lows = vec![(None, None)];
                            }
                        }
                    }
                    // a niche or hole of the outline at this height leaves a gap, like an opening
                    let open = crate::cuts::void_spans(db, w.id, rel)?;
                    for &(h0, h1) in &open {
                        let (h0, h1) = (h0.unwrap_or(f64::NEG_INFINITY), h1.unwrap_or(f64::INFINITY));
                        let part = |a: f64, b: f64| {
                            (b - a > 1e-9).then(|| (a.is_finite().then_some(a), b.is_finite().then_some(b)))
                        };
                        cuts = cuts
                            .iter()
                            .flat_map(|&(s, e)| {
                                let (s, e) = (s.unwrap_or(f64::NEG_INFINITY), e.unwrap_or(f64::INFINITY));
                                [part(s, e.min(h0)), part(s.max(h1), e)].into_iter().flatten()
                            })
                            .collect();
                    }
                    // Clipping in wall coordinates (along the axis, offset).
                    let multi = cuts.len() > 1 || !lows.is_empty() || !open.is_empty();
                    let loc: Vec<P> = if multi {
                        ring.iter().map(|&p| w.local(p)).collect()
                    } else {
                        vec![]
                    };
                    // the sides of a hole in an arc wall are parallel, not radial
                    let side = |r: &[P], u: f64, end: bool| {
                        let at = |o: &&OpRow| u == if end { o.along + o.width } else { o.along };
                        match w.arc.as_ref().zip(cut.iter().find(at)) {
                            Some((ax, o)) => clip_side(ax, r, o, end),
                            None => clip(r, (u, 0.0), if end { (1.0, 0.0) } else { (-1.0, 0.0) }),
                        }
                    };
                    for &(s, e) in &lows {
                        let mut r = loc.clone();
                        if let Some(s) = s {
                            r = clip(&r, (s, 0.0), (1.0, 0.0));
                        }
                        if let Some(e) = e {
                            r = clip(&r, (e, 0.0), (-1.0, 0.0));
                        }
                        // the edge on the cut/beyond boundary is the cut's own outline: one line, not two
                        let on = |q: &P| s.is_some_and(|s| (q.0 - s).abs() < 1e-9) || e.is_some_and(|e| (q.0 - e).abs() < 1e-9);
                        for k in 0..r.len() {
                            let (p, q) = (r[k], r[(k + 1) % r.len()]);
                            if on(&p) && on(&q) && (p.0 - q.0).abs() < 1e-9 {
                                continue;
                            }
                            prims.push(ViewPrim::Edge {
                                table: "wall",
                                element: w.id,
                                class: LineClass::Projection,
                                a: w.at(p.0, p.1),
                                b: w.at(q.0, q.1),
                            });
                        }
                    }
                    for (s, e) in cuts {
                        let r = if multi {
                            let mut r = loc.clone();
                            if let Some(s) = s {
                                r = side(&r, s, true);
                            }
                            if let Some(e) = e {
                                r = side(&r, e, false);
                            }
                            r.into_iter().map(|q| w.at(q.0, q.1)).collect()
                        } else {
                            ring.clone()
                        };
                        if r.len() >= 3 && area(&r).abs() > 1e-9 {
                            prims.push(ViewPrim::Cut {
                                wall: w.id,
                                layer: l,
                                material: w.mats[l].clone(),
                                ring: r,
                            });
                        }
                    }
                }
            }
            let (right, left) = (w.offset0, w.offset0 + w.total);
            // an opening the plane passes above or below is hidden in the wall it cuts: dashed
            for o in uncut {
                let mid = o.along + o.width / 2.0;
                if profiled.is_some_and(|t| !high_spans(t, rel).iter().any(|h| h.0 <= mid && mid <= h.1)) {
                    continue;
                }
                let flat = w.arc.as_ref().map(|ax| (ax.opening_axis(o.along, o.width).0, ax.tangent_at(mid)));
                let at = |t: f64, f: f64| match flat {
                    Some((a, d)) => (a.x + d.x * t - d.y * f, a.y + d.y * t + d.x * f),
                    None => w.at(t, f),
                };
                let (axis, s, e) = ((right + left) / 2.0, o.along, o.along + o.width);
                for (a, b) in [((s, right), (s, left)), ((e, right), (e, left)), ((s, axis), (e, axis))] {
                    prims.push(ViewPrim::Edge {
                        table: "opening",
                        element: o.id,
                        class: LineClass::Overhead,
                        a: at(a.0, a.1),
                        b: at(b.0, b.1),
                    });
                }
            }
            for o in &cut {
                // on an arc the leaf and the glass stand on the opening's own straight axis
                let flat = w.arc.as_ref().map(|ax| {
                    let (a, _) = ax.opening_axis(o.along, o.width);
                    (a, ax.tangent_at(o.along + o.width / 2.0))
                });
                let off = |t: f64, f: f64| match flat {
                    Some((a, d)) => (a.x + d.x * t - d.y * f, a.y + d.y * t + d.x * f),
                    None => w.at(t, f),
                };
                match o.kind.as_str() {
                    "door" => {
                        let (s, e) = (o.along, o.along + o.width);
                        let two = o.width >= double_from;
                        // a wide door has two leaves, hung at both sides, as its body has
                        let leaves = match (two, o.hinge) {
                            (true, _) => vec![(s, s + o.width / 2.0), (e, e - o.width / 2.0)],
                            (false, true) => vec![(e, s)],
                            (false, false) => vec![(s, e)],
                        };
                        let long = if two { o.width / 2.0 } else { o.width };
                        for (th, tf) in leaves {
                            let face = if o.side { right } else { left };
                            let n = flat.map_or_else(|| w.normal(th), |(_, d)| (-d.y, d.x));
                            let m = if o.side { (-n.0, -n.1) } else { n };
                            let hp = off(th, face);
                            let closed = off(tf, face);
                            let open = (hp.0 + m.0 * long, hp.1 + m.1 * long);
                            let u = (closed.0 - hp.0, closed.1 - hp.1);
                            let cross = u.0 * m.1 - u.1 * m.0;
                            let (a0, a1) = if cross > 0.0 {
                                (ang(u), ang(m))
                            } else {
                                (ang(m), ang(u))
                            };
                            prims.push(ViewPrim::DoorLeaf {
                                opening: o.id,
                                a: hp,
                                b: open,
                            });
                            prims.push(ViewPrim::DoorSwing {
                                opening: o.id,
                                center: hp,
                                radius: long,
                                a0,
                                a1,
                            });
                        }
                    }
                    "window" => {
                        for f in [right, (right + left) / 2.0, left] {
                            prims.push(ViewPrim::WindowLine {
                                opening: o.id,
                                a: off(o.along, f),
                                b: off(o.along + o.width, f),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if own {
                // a door that the phases of the view leave out is not measured
                ops_all.extend(cut.into_iter().filter(|o| phases.show("opening", o.id, shown) != crate::phases::PhaseShow::Hidden).map(|o| (i, o)));
            }
        }
        if through {
            self.hide_in_drawing(crate::phases::ViewKey::Plan(spec.level), &mut prims)?;
            return Ok(PlanView { prims, bbox: [0.0; 4], dims: None });
        }
        let walls = &sets[0].0 .0;
        let mut bbox = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for p in &prims {
            if let ViewPrim::Cut { ring, .. } = p {
                for q in ring {
                    bbox = [
                        bbox[0].min(q.0),
                        bbox[1].min(q.1),
                        bbox[2].max(q.0),
                        bbox[3].max(q.1),
                    ];
                }
            }
        }
        let annots = self.dims(spec.level)?;
        let implicit = bbox[0].is_finite() && annots.is_empty();
        let no_annots = annots.is_empty();
        let mut square = None;
        if !bbox[0].is_finite() {
            bbox = [0.0; 4];
        } else if implicit {
            let sq = crate::views_axes::Square::of(walls, &prims, bbox);
            let mut own = dims(&sq.walls, &ops_all, sq.bbox);
            let flat: Vec<(usize, f64, f64)> = ops_all.iter().map(|(i, o)| (*i, o.along, o.width)).collect();
            own.extend(crate::views_inner::opening_chains(&sq.walls, &flat, sq.bbox));
            own.extend(crate::views_inner::oblique_chains(&sq.walls, &flat));
            own.extend(self.inner_room_dims(spec.level, sq.turn)?);
            sq.back(&mut own);
            prims.extend(own);
            square = Some(sq);
        }
        prims.extend(annots.into_iter().map(|a| ViewPrim::Annot {
            dim: a.id,
            tier: a.spec.tier,
            orphan: a.orphan,
            geom: a.geom,
            style: a.style,
        }));
        for i in self.measures_in_view(crate::phases::ViewKey::Plan(spec.level))? {
            let (v, _, reason) = i.value.parts();
            let at = |p: &[f64; 3]| (p[0], p[1]);
            let (Some(f), Some(l)) = (i.points.first(), i.points.last()) else {
                continue;
            };
            prims.push(ViewPrim::Measure {
                measure: i.id,
                a: at(f),
                b: at(l),
                value: v.or(i.last),
                unit: i.spec.kind.unit(),
                reason,
                follows: i.spec.follows(),
            });
        }
        prims.extend(self.plan_labels(spec.level)?);
        prims.extend(self.curtain_plan(spec.level)?);
        prims.extend(self.stairs_plan(spec.level, spec.cut_height)?);
        prims.extend(self.stairs_arriving(spec.level, spec.cut_height)?);
        prims.extend(self.ramps_plan(spec.level, spec.cut_height)?);
        prims.extend(self.ramps_arriving(spec.level)?);
        prims.extend(self.railings_plan(spec.level, spec.cut_height)?);
        let mut symbols = self.components_plan(spec.level, crate::view_gfx::plan_lod(db, spec.level)?)?;
        if !off_cut.is_empty() {
            let fills = self.opening_fills()?;
            symbols.retain(|p| !matches!(p, ViewPrim::Edge { element, .. } if fills.get(element).is_some_and(|o| off_cut.contains(o))));
        }
        self.drop_filled_symbols(&symbols, &mut prims)?;
        prims.extend(symbols);
        prims.extend(self.components_cut(spec.level, crate::view_gfx::plan_lod(db, spec.level)?, spec.cut_height)?);
        prims.extend(self.mep_plan_lines(spec.level)?);
        prims.extend(crate::solids::plan_prims(db, spec.level, spec.cut_height)?);
        prims.extend(self.mesh_plan_prims(spec.level, spec.cut_height)?);
        let body = self.body_plan_prims(spec.level, spec.cut_height, &prims)?;
        prims.extend(body);
        prims.extend(crate::annot_text::view_prims(
            self,
            crate::AnnoView::Plan(spec.level),
        )?);
        // model axes (by level range, with 2D bounds and view tags) replace the passed ones
        let own = if crate::datum::has_grids(db)? {
            self.plan_grid_axes(spec.level)?
        } else {
            spec.grids
                .iter()
                .map(|g| (g.clone(), (true, true)))
                .collect()
        };
        for (g, bubbles) in own {
            prims.push(ViewPrim::Grid {
                label: g.label,
                a: g.a,
                b: g.b,
                bubbles,
            });
        }
        if let Some(sq) = &square {
            sq.grid_chains(&mut prims);
        } else if no_annots && !prims.iter().any(|p| matches!(p, ViewPrim::Cut { .. })) {
            crate::views_axes::frame_chains(&mut prims);
        }
        self.hide_in_drawing(crate::phases::ViewKey::Plan(spec.level), &mut prims)?;
        ddc_geom::cancel::check().map_err(|_| Error::Cancelled)?;
        Ok(PlanView { prims, bbox, dims: self.chain_style(crate::phases::ViewKey::Plan(spec.level))? })
    }
}

/// A closed ring without the points that lie on its straight edges (seams of a mesh face).
fn corners(r: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let n = r.len();
    let bend = |k: usize| {
        let (a, b, c) = (r[(k + n - 1) % n], r[k], r[(k + 1) % n]);
        let (u, v) = ((b.0 - a.0, b.1 - a.1), (c.0 - b.0, c.1 - b.1));
        (u.0 * v.1 - u.1 * v.0).abs() > 1e-9 * u.0.hypot(u.1).max(v.0.hypot(v.1)) || u.0 * v.0 + u.1 * v.1 < 0.0
    };
    let keep: Vec<(f64, f64)> = (0..n).filter(|&k| bend(k)).map(|k| r[k]).collect();
    if keep.len() < 3 { r } else { keep }
}

impl Model {
    /// The room labels and tags the plan of `level` prints, without the rest of the plan.
    pub fn plan_tags(&self, level: i64) -> Result<Vec<ViewPrim>, Error> {
        let mut prims = self.plan_labels(level)?;
        self.hide_in_drawing(crate::phases::ViewKey::Plan(level), &mut prims)?;
        Ok(prims)
    }

    fn plan_labels(&self, level: i64) -> Result<Vec<ViewPrim>, Error> {
        let mut prims = vec![];
        let finishes = self.plan_room_finishes(level);
        let mut tags = self.tags(level)?;
        // a tagged room names its finish on its tag, as an untagged one on its RoomTag
        for t in &mut tags {
            if let crate::TagHost::Room(id) = t.spec.host {
                t.text.finish = finishes.get(&id).cloned();
            }
        }
        // a room with a tag element is labelled by the tag (as in the editor)
        let tagged: Vec<i64> = tags
            .iter()
            .filter_map(|t| match t.spec.host {
                crate::TagHost::Room(id) => Some(id),
                _ => None,
            })
            .collect();
        {
            let mut st = self.db.prepare(
                "SELECT r.id, r.name, r.number, r.px, r.py, q.area FROM room r JOIN room_qty q ON q.room=r.id WHERE r.level=?1 ORDER BY r.id",
            )?;
            let rows = st.query_map([level], |r| {
                Ok(ViewPrim::RoomTag {
                    room: r.get(0)?,
                    name: r.get(1)?,
                    number: r.get(2)?,
                    pos: (r.get(3)?, r.get(4)?),
                    area: r.get(5)?,
                    finish: None,
                    cut: None,
                })
            })?;
            for r in rows {
                let mut r = r?;
                if let ViewPrim::RoomTag { room, finish, .. } = &mut r {
                    if tagged.contains(room) {
                        continue;
                    }
                    *finish = finishes.get(room).cloned();
                }
                prims.push(r);
            }
        }
        prims.extend(tags.into_iter().map(|tag| ViewPrim::Tag { tag }));
        Ok(prims)
    }

    /// Structure, roofs, forms and slabs of a level as drawing primitives, from [`Self::struct_plan`],
    /// which the live plan shows: section fills of what the plane cuts, edges of what lies below it,
    /// dashed edges of a roof or a form above it. Beams overhead and foundations under the floor are
    /// left to the structural drawings. A slab draws its edge where no cut wall of `drawn` covers it.
    fn body_plan_prims(&self, level: i64, cut: f64, drawn: &[ViewPrim]) -> Result<Vec<ViewPrim>, Error> {
        use crate::StructClass;
        let mut mats: std::collections::HashMap<(&str, i64), String> = Default::default();
        for table in ["col", "beam"] {
            let mut st = self.db.prepare(&format!("SELECT e.id, t.material FROM {table} e JOIN member_type t ON t.id = e.mtype"))?;
            for r in st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
                let (id, m): (i64, String) = r?;
                mats.insert((table, id), m);
            }
        }
        // a level that cuts no wall shows its roof from above, whole
        let above = !drawn.iter().any(|p| matches!(p, ViewPrim::Cut { .. }));
        let mut out = vec![];
        for s in self.struct_plan(level, cut)? {
            let table = if s.kind == "column" { "col" } else { s.kind };
            let top = above && table == "roof";
            let class = match s.class {
                StructClass::Cut if top => continue,
                StructClass::Overhead if top => LineClass::Projection,
                StructClass::Cut => {
                    out.push(ViewPrim::SectionCut {
                        table,
                        element: s.id,
                        material: mats.get(&(table, s.id)).cloned().unwrap_or_default(),
                        rings: corners(s.pts),
                        holes: vec![],
                    });
                    continue;
                }
                StructClass::Projection => LineClass::Projection,
                StructClass::Overhead if matches!(table, "roof" | "mass") => LineClass::Overhead,
                _ => continue,
            };
            for w in s.pts.windows(2) {
                out.push(ViewPrim::Edge { table, element: s.id, class, a: w[0], b: w[1] });
            }
        }
        let walls: Vec<(Vec<ddc_geom::V2>, [f64; 4])> = drawn
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Cut { ring, .. } => {
                    let r: Vec<_> = ring.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect();
                    let b = r.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]);
                    Some((r, b))
                }
                _ => None,
            })
            .collect();
        let slabs: Vec<i64> = {
            let mut st = self.db.prepare("SELECT id FROM slab WHERE level = ?1 ORDER BY id")?;
            let v = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
            v
        };
        for id in slabs {
            for ring in self.slab_rings(id)? {
                for k in 0..ring.len() {
                    let (p, q) = (ring[k], ring[(k + 1) % ring.len()]);
                    let (a, b) = (ddc_geom::v2(p.0, p.1), ddc_geom::v2(q.0, q.1));
                    let mut hid: Vec<(f64, f64)> = walls
                        .iter()
                        .filter(|(_, w)| w[0] <= a.x.max(b.x) && w[2] >= a.x.min(b.x) && w[1] <= a.y.max(b.y) && w[3] >= a.y.min(b.y))
                        .flat_map(|(r, _)| ddc_geom::poly::inside_intervals(a, b, std::slice::from_ref(r)))
                        .collect();
                    hid.sort_by(|x, y| x.0.total_cmp(&y.0));
                    hid.push((1.0, 1.0));
                    let mut t = 0.0;
                    for (x, y) in hid {
                        // a gap of a layer joint is no open edge
                        if (x - t) * (b - a).len() > 0.02 {
                            let at = |t: f64| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
                            out.push(ViewPrim::Edge { table: "slab", element: id, class: LineClass::Projection, a: at(t), b: at(x) });
                        }
                        t = y.max(t);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Doors, windows and voids of the level that a plan cut at `cut` passes above or below, in
    /// walls it does cut: the plan shows them dashed in the closed wall.
    pub fn openings_off_cut(&self, level: i64, cut: f64) -> Result<std::collections::HashSet<i64>, Error> {
        let top = self.plan_default_top(level, cut)?;
        let mut st = self.db.prepare_cached(
            "SELECT o.id FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1 \
             AND ?2 >= w.base_offset AND ?2 < w.base_offset + w.height AND w.base_offset + o.sill <= ?3 \
             AND NOT (?2 >= w.base_offset + o.sill AND ?2 < w.base_offset + o.sill + o.height)",
        )?;
        let v = st.query_map(rusqlite::params![level, cut, top], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Level stairs in plan: outlines and risers below the cut are projected, above it are overhead
    /// (dashed), plus the break line and the up arrow with its head.
    pub fn stairs_plan(&self, level: i64, cut_height: f64) -> Result<Vec<ViewPrim>, Error> {
        let ids: Vec<i64> = {
            let mut st = self
                .db
                .prepare("SELECT id FROM stair WHERE level=?1 ORDER BY id")?;
            let v = st
                .query_map([level], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            v
        };
        let passing = self.stairs_passing(level)?;
        let mut out = vec![];
        for id in ids.into_iter().chain(passing) {
            let Ok(p) = self.stair_plan(id, level, cut_height) else {
                out.extend(unbuilt_edges("stair", id, &self.stair_stub_rings(id)?));
                continue;
            };
            let mut e = |a: ddc_geom::V2, b: ddc_geom::V2, class| {
                out.push(ViewPrim::Edge {
                    table: "stair",
                    element: id,
                    class,
                    a: (a.x, a.y),
                    b: (b.x, b.y),
                })
            };
            for r in &p.outline {
                for k in 0..r.len() {
                    e(r[k], r[(k + 1) % r.len()], LineClass::Projection);
                }
            }
            for (a, b) in &p.below {
                e(*a, *b, LineClass::Projection);
            }
            for (a, b) in &p.above {
                e(*a, *b, LineClass::Overhead);
            }
            let poly = |v: &[ddc_geom::V2]| v.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>();
            let mut lines = vec![];
            if let Some(c) = p.cut {
                lines.extend(poly(&c));
            }
            lines.extend(poly(&p.arrow));
            if let Some(h) = p.head {
                lines.extend(poly(&h));
            }
            for (a, b) in lines {
                e(a, b, LineClass::Projection);
            }
        }
        Ok(out)
    }

    /// Stairs that go through the storey of the level: from a floor below it to one above it.
    pub fn stairs_passing(&self, level: i64) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare(
            "SELECT s.id FROM stair s JOIN level v ON v.id=?1 JOIN level a ON a.id=s.level JOIN level b ON b.id=s.top_level \
             WHERE a.elevation <= v.elevation - ?2 AND b.elevation >= v.elevation + ?2 ORDER BY s.id",
        )?;
        let v = st.query_map(rusqlite::params![level, STOREY], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Stairs that come up to the level from below, seen from above: every step, the whole arrow.
    /// Where the level's own stair goes on in the same shaft, that one is drawn instead.
    pub fn stairs_arriving(&self, level: i64, cut_height: f64) -> Result<Vec<ViewPrim>, Error> {
        let ids = |sql: &str| -> Result<Vec<i64>, Error> {
            let mut st = self.db.prepare(sql)?;
            let v = st.query_map([level], |r| r.get(0))?.collect::<Result<_, _>>()?;
            Ok(v)
        };
        let boxed = |rings: &[Vec<ddc_geom::V2>]| {
            rings.iter().flatten().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| {
                [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
            })
        };
        let up = ids("SELECT id FROM stair WHERE top_level=?1 AND level<>?1 ORDER BY id")?;
        if up.is_empty() {
            return Ok(vec![]);
        }
        let own: Vec<[f64; 4]> = ids("SELECT id FROM stair WHERE level=?1 ORDER BY id")?
            .into_iter()
            .filter_map(|id| self.stair_plan(id, level, cut_height).ok())
            .map(|p| boxed(&p.outline))
            .collect();
        let mut out = vec![];
        for id in up {
            let p = self.stair_plan(id, level, cut_height).ok();
            let stub = if p.is_none() { self.stair_stub_rings(id)? } else { vec![] };
            let b = boxed(p.as_ref().map_or(&stub, |p| &p.outline));
            if own.iter().any(|o| o[0] < b[2] && b[0] < o[2] && o[1] < b[3] && b[1] < o[3]) {
                continue;
            }
            let Some(p) = p else {
                out.extend(unbuilt_edges("stair", id, &stub));
                continue;
            };
            let mut lines: Vec<(ddc_geom::V2, ddc_geom::V2)> = vec![];
            for r in &p.outline {
                lines.extend((0..r.len()).map(|k| (r[k], r[(k + 1) % r.len()])));
            }
            lines.extend(p.below.iter().chain(&p.above));
            lines.extend(p.arrow.windows(2).map(|w| (w[0], w[1])));
            if let Some(h) = p.head {
                lines.extend(h.windows(2).map(|w| (w[0], w[1])));
            }
            out.extend(lines.into_iter().map(|(a, b)| ViewPrim::Edge {
                table: "stair",
                element: id,
                class: LineClass::Beyond,
                a: (a.x, a.y),
                b: (b.x, b.y),
            }));
        }
        Ok(out)
    }

    /// Level curtain walls: faces (an arc as chords per panel) and ticks of vertical mullions.
    pub fn curtain_plan(&self, level: i64) -> Result<Vec<ViewPrim>, Error> {
        let mut out = vec![];
        let ids: Vec<i64> = {
            let mut st = self
                .db
                .prepare("SELECT id FROM curtain_wall WHERE level=?1 ORDER BY id")?;
            let v = st
                .query_map([level], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            v
        };
        for id in ids {
            let l = self.curtain_layout(id)?;
            let sp = &l.spec;
            let half = sp.interior.width().max(sp.border.width()).max(0.05) / 2.0;
            let ax = ddc_geom::curtain::Axis::new(
                ddc_geom::v2(sp.a.0, sp.a.1),
                ddc_geom::v2(sp.b.0, sp.b.1),
                sp.bulge,
            )
            .map_err(|e| Error::Invalid(format!("curtain wall {id}: {e}")))?;
            let at = |s: f64, o: f64| {
                let p = ax.point_at(s) + ax.left_at(s) * o;
                (p.x, p.y)
            };
            let nodes = &l.layout.u;
            for w in nodes.windows(2) {
                for o in [-half, half] {
                    out.push(ViewPrim::CurtainLine {
                        curtain: id,
                        a: at(w[0], o),
                        b: at(w[1], o),
                    });
                }
            }
            for &s in nodes {
                out.push(ViewPrim::CurtainLine {
                    curtain: id,
                    a: at(s, -half),
                    b: at(s, half),
                });
            }
        }
        Ok(out)
    }
}

/// Chains along the extent sides: openings of walls whose outer face lies on the side, and the overall dimension.
fn dims(walls: &[WallRow], ops: &[(usize, OpRow)], bb: [f64; 4]) -> Vec<ViewPrim> {
    // Tolerance for a face coinciding with an extent side, m.
    let eps = 1e-3;
    let mut out = vec![];
    for side in [Side::South, Side::North, Side::West, Side::East] {
        let horiz = matches!(side, Side::South | Side::North);
        let c = match side {
            Side::South => bb[1],
            Side::North => bb[3],
            Side::West => bb[0],
            Side::East => bb[2],
        };
        let (lo, hi) = if horiz {
            (bb[0], bb[2])
        } else {
            (bb[1], bb[3])
        };
        let pt = |t: f64| if horiz { (t, c) } else { (c, t) };
        let mut edges: Vec<f64> = vec![];
        for (i, o) in ops {
            let w = &walls[*i];
            if w.arc.is_some() {
                continue;
            }
            let (dx, dy) = (w.b.0 - w.a.0, w.b.1 - w.a.1);
            let len = (dx * dx + dy * dy).sqrt();
            let d = (dx / len, dy / len);
            if (if horiz { d.1 } else { d.0 }).abs() > 1e-9 {
                continue;
            }
            let n = (-d.1, d.0);
            let on = [w.offset0, w.offset0 + w.total].iter().any(|&f| {
                let q = (w.a.0 + n.0 * f, w.a.1 + n.1 * f);
                ((if horiz { q.1 } else { q.0 }) - c).abs() < eps
            });
            if !on {
                continue;
            }
            for t in [o.along, o.along + o.width] {
                let q = (w.a.0 + d.0 * t, w.a.1 + d.1 * t);
                edges.push(if horiz { q.0 } else { q.1 });
            }
        }
        if !edges.is_empty() {
            let mut pts = vec![lo];
            pts.extend(edges);
            pts.push(hi);
            pts.sort_by(f64::total_cmp);
            pts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
            for k in 1..pts.len() {
                out.push(ViewPrim::Dim {
                    side,
                    chain: 0,
                    a: pt(pts[k - 1]),
                    b: pt(pts[k]),
                    value: pts[k] - pts[k - 1],
                });
            }
        }
        out.push(ViewPrim::Dim {
            side,
            chain: 1,
            a: pt(lo),
            b: pt(hi),
            value: hi - lo,
        });
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{LayerSpec, OpeningSpec, RoomSpec, Swing, WallSpec};

    /// A 6x4 m room by outer faces, 200 wall inward, a 900 door on the south, a 1500 window on the north.
    pub(crate) fn room_6x4(layers: &[(&str, f64)]) -> (Model, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let ls: Vec<LayerSpec> = layers
            .iter()
            .map(|(n, t)| LayerSpec {
                material: n.to_string(),
                thickness: *t,
            })
            .collect();
        let wt = m.add_wall_type("W", &ls).unwrap();
        let c = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let specs: Vec<WallSpec> = (0..4)
            .map(|k| WallSpec {
                a: c[k],
                b: c[(k + 1) % 4],
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: Some(0.0),
            })
            .collect();
        let ids = m.add_walls(&specs).unwrap();
        m.add_opening_with(
            ids[0],
            &OpeningSpec {
                along: 1.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
            Swing {
                side: false,
                hinge: false,
            },
        )
        .unwrap();
        m.add_opening(
            ids[2],
            &OpeningSpec {
                along: 2.0,
                width: 1.5,
                sill: 0.9,
                height: 1.5,
                kind: "window".into(),
            },
        )
        .unwrap();
        m.add_room(&RoomSpec {
            level: lv,
            name: "Office".into(),
            number: "101".into(),
            point: (3.0, 2.0),
            height: 3.0,
        })
        .unwrap();
        (m, lv)
    }

    fn near_seg(a: (P, P), b: (P, P)) -> bool {
        [
            a.0 .0 - b.0 .0,
            a.0 .1 - b.0 .1,
            a.1 .0 - b.1 .0,
            a.1 .1 - b.1 .1,
        ]
        .iter()
        .all(|d| d.abs() < 1e-9)
    }

    /// A semicircle R=5 m (axis), a 0.2 m wall to the left of the axis, a 0.9 m door at 12 m along the arc.
    #[test]
    fn plan_semicircle_wall_follows_arc() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m
            .add_wall_type(
                "W",
                &[LayerSpec {
                    material: "Brick".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let w = m
            .add_arc_wall(
                &WallSpec {
                    a: (5.0, 0.0),
                    b: (-5.0, 0.0),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: wt,
                    offset0: Some(0.0),
                },
                1.0,
            )
            .unwrap();
        assert!((m.wall_length(w).unwrap() - 5.0 * std::f64::consts::PI).abs() < 1e-9);
        m.add_opening_with(
            w,
            &OpeningSpec {
                along: 12.0,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
            Swing::default(),
        )
        .unwrap();
        let v = m.plan_view(&spec(lv, 1.2)).unwrap();
        let rings: Vec<&Vec<P>> = v
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Cut { ring, .. } => Some(ring),
                _ => None,
            })
            .collect();
        assert_eq!(rings.len(), 2);
        // All section vertices lie between the circles R=4.8 and R=5 (not on the chord).
        for r in &rings {
            for q in r.iter() {
                let rad = (q.0 * q.0 + q.1 * q.1).sqrt();
                assert!(rad > 4.8 - 1e-6 && rad < 5.0 + 1e-6, "{q:?} r={rad}");
            }
        }
        // The dome apex (0, 5) is in the section; the extent follows the arc, not the chord.
        assert!((v.bbox[3] - 5.0).abs() < 2e-3, "{:?}", v.bbox);
        let area: f64 = rings.iter().map(|r| area(r).abs()).sum();
        let full = std::f64::consts::PI / 2.0 * (25.0 - 4.8 * 4.8);
        // The gap has parallel sides 0.9 apart: between circles of 5 and 4.8 m it is the difference
        // of two half bands, half * sqrt(r^2 - half^2) + r^2 asin(half / r).
        let band = |r: f64| 0.45 * (r * r - 0.45 * 0.45).sqrt() + r * r * (0.45 / r).asin();
        let gap = band(5.0) - band(4.8);
        assert!(
            (area - (full - gap)).abs() < 2e-3,
            "{area} vs {}",
            full - gap
        );
        // The door hinge is on a face of the opening's straight axis: the chord of the gap,
        // square to the radius at s = 12.45.
        let leaf = v.prims.iter().find_map(|p| match p {
            ViewPrim::DoorLeaf { a, .. } => Some(*a),
            _ => None,
        });
        let h = leaf.unwrap();
        let (sn, cs) = (12.45f64 / 5.0).sin_cos();
        let (out, along) = (h.0 * cs + h.1 * sn, h.1 * cs - h.0 * sn);
        let chord = (25.0f64 - 0.45 * 0.45).sqrt();
        assert!(
            (out - chord).abs() < 1e-9 || (out - (chord - 0.2)).abs() < 1e-9,
            "{out}"
        );
        assert!((along.abs() - 0.45).abs() < 1e-9, "{along}");
        // No dimensions are built along arc walls; the overall extent exists.
        assert_eq!(v.count(|p| matches!(p, ViewPrim::Dim { chain: 0, .. })), 0);
    }

    fn spec(lv: i64, h: f64) -> PlanViewSpec {
        PlanViewSpec {
            level: lv,
            cut_height: h,
            grids: vec![],
        }
    }

    #[test]
    fn a_wide_door_is_drawn_with_two_leaves() {
        let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
        let w = m.sql().query_row("SELECT max(id) FROM wall", [], |r| r.get(0)).unwrap();
        let wide = OpeningSpec { along: 1.0, width: 1.8, sill: 0.0, height: 2.1, kind: "door".into() };
        let o = m.add_opening(w, &wide).unwrap();
        let v = m.plan_view(&spec(lv, 1.2)).unwrap();
        let of = |p: &&ViewPrim| matches!(p, ViewPrim::DoorSwing { opening, .. } | ViewPrim::DoorLeaf { opening, .. } if *opening == o);
        assert_eq!(v.prims.iter().filter(of).count(), 4, "two leaves, two arcs");
        for p in v.prims.iter().filter(of) {
            if let ViewPrim::DoorSwing { radius, .. } = p {
                assert!((radius - 0.9).abs() < 1e-9, "{radius}");
            }
        }
    }

    #[test]
    fn an_opening_the_cut_misses_is_dashed_in_its_wall() {
        let (m, lv) = room_6x4(&[("Brick", 0.2)]);
        let seen = |cut: f64| -> Vec<(i64, LineClass)> {
            let v = m.plan_view(&spec(lv, cut)).unwrap();
            let e = v.prims.iter().filter_map(|p| match p {
                ViewPrim::Edge { table: "opening", element, class, .. } => Some((*element, *class)),
                _ => None,
            });
            e.collect()
        };
        let (door, window): (i64, i64) = m.sql().query_row("SELECT min(id), max(id) FROM opening", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(seen(1.2), vec![], "both are cut");
        assert_eq!(seen(0.5), vec![(window, LineClass::Overhead); 3], "the window is above");
        let high = seen(2.6);
        assert_eq!(high.len(), 6, "both are below: {high:?}");
        assert!(high.iter().any(|e| e.0 == door));
    }

    #[test]
    fn plan_6x4_counts_and_dims() {
        let (m, lv) = room_6x4(&[("Brick", 0.2)]);
        let v = m.plan_view(&spec(lv, 1.2)).unwrap();
        let n = |k: &str| {
            v.count(|p| {
                k == match p {
                    ViewPrim::Cut { .. } => "cut",
                    ViewPrim::DoorLeaf { .. } => "leaf",
                    ViewPrim::DoorSwing { .. } => "swing",
                    ViewPrim::WindowLine { .. } => "win",
                    ViewPrim::CurtainLine { .. } => "curtain",
                    ViewPrim::RoomTag { .. } => "tag",
                    ViewPrim::Grid { .. } => "grid",
                    ViewPrim::Dim { .. } => "dim",
                    _ => "section",
                }
            })
        };
        assert_eq!(
            [
                n("cut"),
                n("leaf"),
                n("swing"),
                n("win"),
                n("tag"),
                n("grid"),
                n("dim")
            ],
            [6, 1, 1, 3, 1, 0, 12]
        );
        assert_eq!(v.bbox, [0.0, 0.0, 6.0, 4.0]);
        let chain = |s: Side, c: u8| -> Vec<f64> {
            v.prims
                .iter()
                .filter_map(|p| match p {
                    ViewPrim::Dim {
                        side, chain, value, ..
                    } if *side == s && *chain == c => Some((value * 1e6).round() / 1e6),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(chain(Side::South, 0), [1.0, 0.9, 4.1]);
        assert_eq!(chain(Side::North, 0), [2.5, 1.5, 2.0]);
        assert_eq!(chain(Side::South, 1), [6.0]);
        assert_eq!(chain(Side::North, 1), [6.0]);
        assert_eq!(chain(Side::West, 1), [4.0]);
        assert_eq!(chain(Side::East, 1), [4.0]);
        assert!(chain(Side::West, 0).is_empty());
        // The hinge is at the opening start (x=1000) on the inner face (y=200), the leaf swings inward.
        let leaf = v.prims.iter().find_map(|p| match p {
            ViewPrim::DoorLeaf { a, b, .. } => Some((*a, *b)),
            _ => None,
        });
        assert!(
            near_seg(leaf.unwrap(), ((1.0, 0.2), (1.0, 1.1))),
            "{leaf:?}"
        );
        let swing = v.prims.iter().find_map(|p| match p {
            ViewPrim::DoorSwing { radius, a0, a1, .. } => Some((*radius, *a0, *a1)),
            _ => None,
        });
        assert_eq!(swing, Some((0.9, 0.0, 90.0)));
        let tag = v.prims.iter().find_map(|p| match p {
            ViewPrim::RoomTag {
                name, number, area, ..
            } => Some((name.clone(), number.clone(), *area)),
            _ => None,
        });
        let (nm, nb, ar) = tag.unwrap();
        assert_eq!((nm.as_str(), nb.as_str()), ("Office", "101"));
        assert!((ar - 20.16).abs() < 1e-9, "{ar}");
    }

    #[test]
    fn plan_swing_hinge_mirrors_symbol() {
        let (mut m, lv) = room_6x4(&[("Brick", 0.2)]);
        let door: i64 = m
            .sql()
            .query_row("SELECT id FROM opening WHERE kind='door'", [], |r| r.get(0))
            .unwrap();
        m.set_opening_swing(
            door,
            Swing {
                side: true,
                hinge: true,
            },
        )
        .unwrap();
        let v = m.plan_view(&spec(lv, 1.2)).unwrap();
        let leaf = v.prims.iter().find_map(|p| match p {
            ViewPrim::DoorLeaf { a, b, .. } => Some((*a, *b)),
            _ => None,
        });
        assert!(
            near_seg(leaf.unwrap(), ((1.9, 0.0), (1.9, -0.9))),
            "{leaf:?}"
        );
    }

    /// A stair wall drawn on the ground floor through two storeys is cut on the upper plan; the
    /// walls of the ground floor alone are not, nor is a wall of a floor split by half a metre.
    #[test]
    fn a_wall_through_two_storeys_is_cut_on_the_upper_plan() {
        let mut m = Model::open(":memory:").unwrap();
        let (l0, l1, split) = (m.add_level("L0", 0.0).unwrap(), m.add_level("L1", 3.0).unwrap(), m.add_level("S", 2.5).unwrap());
        let wt = m.add_wall_type("W", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let mut wall = |level: i64, y: f64, height: f64| {
            let w = crate::WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height, wall_type: wt, offset0: None };
            m.add_walls_bound(&[w], &[0.0]).unwrap()[0]
        };
        let (tall, low, upper, half) = (wall(l0, 0.0, 6.0), wall(l0, 2.0, 3.0), wall(l1, 4.0, 3.0), wall(split, 8.0, 3.0));
        let spec = |level: i64| super::PlanViewSpec { level, cut_height: 1.2, grids: vec![] };
        let cut = |m: &Model, level: i64| {
            let v = m.plan_view(&spec(level)).unwrap();
            let ids: std::collections::BTreeSet<i64> = v.prims.iter().filter_map(|p| if let super::ViewPrim::Cut { wall, .. } = p { Some(*wall) } else { None }).collect();
            let seen = v.prims.iter().any(|p| matches!(p, super::ViewPrim::Edge { table: "wall", .. }));
            (ids, seen)
        };
        assert_eq!(cut(&m, l0), ([tall, low].into(), false));
        assert_eq!(cut(&m, l1), ([tall, upper].into(), false), "nothing of the low wall nor of the split floor {half}");
    }

    /// A stair over two storeys is cut on the floor between, not only on its two ends.
    #[test]
    fn a_stair_is_drawn_on_the_floor_it_passes() {
        let mut m = Model::open(":memory:").unwrap();
        let [l0, split, l1, l2] = [("L0", 0.0), ("S", 0.5), ("L1", 3.0), ("L2", 6.0)].map(|l| m.add_level(l.0, l.1).unwrap());
        let id = m.add_stair(&crate::StairSpec::straight(l0, l2, (0.0, 0.0), 0.0)).unwrap();
        let steps = |level: i64, c: super::LineClass| {
            let v = m.plan_view(&super::PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
            v.count(|p| matches!(p, super::ViewPrim::Edge { table: "stair", element, class, .. } if *element == id && *class == c))
        };
        let p = m.stair_plan(id, l1, 1.2).unwrap();
        assert!(!p.below.is_empty() && !p.above.is_empty());
        assert!(steps(l1, super::LineClass::Overhead) >= p.above.len(), "steps over the cut of the middle floor");
        assert!(steps(l1, super::LineClass::Projection) > p.below.len());
        assert_eq!(steps(split, super::LineClass::Projection), 0, "a split floor half a metre up is no storey");
        assert_eq!(steps(l2, super::LineClass::Projection), 0, "there it arrives");
        assert!(steps(l2, super::LineClass::Beyond) > 0);
    }

    #[test]
    fn plan_layers_and_cut_height() {
        let (m, lv) = room_6x4(&[("Brick", 0.12), ("Insulation", 0.08)]);
        let v = m.plan_view(&spec(lv, 1.2)).unwrap();
        let mats: Vec<&str> = v
            .prims
            .iter()
            .filter_map(|p| match p {
                ViewPrim::Cut { material, .. } => Some(material.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(mats.len(), 12);
        assert_eq!(mats.iter().filter(|m| **m == "Insulation").count(), 6);
        // Below the sill the window is not cut: the north wall is solid, no window.
        let v = m.plan_view(&spec(lv, 0.5)).unwrap();
        assert_eq!(v.count(|p| matches!(p, ViewPrim::WindowLine { .. })), 0);
        assert_eq!(v.count(|p| matches!(p, ViewPrim::Cut { .. })), 10);
        // Above the walls the plan is empty.
        let v = m.plan_view(&spec(lv, 3.5)).unwrap();
        assert_eq!(
            v.count(|p| matches!(p, ViewPrim::Cut { .. } | ViewPrim::Dim { .. })),
            0
        );
    }

    #[test]
    fn plan_grids_and_determinism() {
        let (m, lv) = room_6x4(&[("Brick", 0.2)]);
        let mut s = spec(lv, 1.2);
        s.grids = vec![
            GridAxis {
                label: "1".into(),
                a: (0.0, -1.5),
                b: (0.0, 5.5),
            },
            GridAxis {
                label: "A".into(),
                a: (-1.5, 0.0),
                b: (7.5, 0.0),
            },
        ];
        let v = m.plan_view(&s).unwrap();
        assert_eq!(v.count(|p| matches!(p, ViewPrim::Grid { .. })), 2);
        assert_eq!(v, m.plan_view(&s).unwrap());
        assert!(m.plan_view(&spec(999, 1.0)).is_err());
    }

    #[test]
    fn walls_through_are_the_lower_walls_of_the_printed_plan() {
        let mut m = Model::open(":memory:").unwrap();
        let ground = m.add_level("L1", 0.0).unwrap();
        let first = m.add_level("L2", 3.0).unwrap();
        let t = m.add_wall_type("W", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
        let wall = |level, y, height| crate::WallSpec { a: (0.0, y), b: (6.0, y), level, base_offset: 0.0, height, wall_type: t, offset0: None };
        let w = m.add_walls(&[wall(ground, 0.0, 6.0), wall(ground, 3.0, 3.0), wall(first, 6.0, 3.0)]).unwrap();
        let hole = crate::OpeningSpec { along: 2.0, width: 1.0, sill: 3.0, height: 2.1, kind: "door".into() };
        m.add_opening(w[0], &hole).unwrap();
        let v = m.walls_through(first, 1.2).unwrap();
        let cut = |v: &[ViewPrim]| v.iter().filter(|p| matches!(p, ViewPrim::Cut { wall, .. } if *wall == w[0])).count();
        assert_eq!(cut(&v), 2, "the wall on both sides of its door");
        assert!(v.iter().any(|p| matches!(p, ViewPrim::DoorLeaf { .. })));
        assert!(v.iter().all(|p| !matches!(p, ViewPrim::Cut { wall, .. } if *wall != w[0])), "only the wall that reaches over the cut");
        let print = m.plan_view(&spec(first, 1.2)).unwrap();
        assert!(v.iter().all(|p| print.prims.contains(p)), "the lines of the print");
        assert!(m.walls_through(ground, 1.2).unwrap().is_empty());
    }

    #[test]
    fn a_lower_level_is_read_only_when_a_profile_really_reaches_the_cut() {
        let mut m = Model::open(":memory:").unwrap();
        let ground = m.add_level("L1", 0.0).unwrap();
        m.add_level("L2", 3.0).unwrap();
        let t = m.add_wall_type("W", &[crate::LayerSpec { material: "Brick".into(), thickness: 0.3 }]).unwrap();
        let w = crate::WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: ground, base_offset: 0.0, height: 6.0, wall_type: t, offset0: None };
        let w = m.add_walls(&[w]).unwrap()[0];
        // a gable far below the cut of the upper plan, though the stored height passes it
        m.set_wall_top_profile(w, Some(&[(0.0, 1.0), (3.0, 2.0), (6.0, 1.0)])).unwrap();
        assert!(super::levels_below_through(&m.db, 3.0, 4.2).unwrap().is_empty());
        m.set_wall_top_profile(w, Some(&[(0.0, 1.0), (3.0, 5.0), (6.0, 1.0)])).unwrap();
        assert_eq!(super::levels_below_through(&m.db, 3.0, 4.2).unwrap(), [(ground, 0.0)]);
    }
}
