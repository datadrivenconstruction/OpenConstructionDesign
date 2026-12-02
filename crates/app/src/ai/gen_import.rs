// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model -> plan semantics: the storeys, spaces with outline, kind and owner, walls with role,
//! openings, slabs, columns, stairs, grids, shafts with kind, library fixtures and the roof of
//! any model (generated, drawn by hand or by the assistant, imported), as the semantic fields of
//! a `GProject`. The plan-only fields (bands, copies, asked areas, fit) stay empty: they are
//! never guessed. What could not be read is listed: rooms of unknown kind in `unresolved`,
//! components outside the built-in library in `unmatched`.
//!
//! The project builder writes the same properties it reads here (`RoomKind`, `Unit`,
//! `WallRole`, `ShaftKind`), so a generated model reads back as it was built.

use super::fmt::Out;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_gen::project::{kinds, GProject, PRole, PRoof, PRoom, PStorey, RoomKind, FLAT_FALL_DEG};
use ddc_gen::{
    GColumn, GFixture, GGrid, GLayout, GOpening, GRoom, GShaft, GStair, GWall, ShaftKind, WallRole,
};
use ddc_model::Model;
use rusqlite::types::Value;
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Room property: the spec word of its kind (`office`, `corridor`).
pub const ROOM_KIND: &str = "RoomKind";
/// Room property: the dwelling or tenancy it belongs to; rooms without one are public.
pub const UNIT: &str = "Unit";
/// Wall property: `exterior`, `party`, `partition`, `corridor` or `retaining`.
pub const WALL_ROLE: &str = "WallRole";
/// Shaft property: `lift`, `duct`, `riser` or `electrical`.
pub const SHAFT_KIND: &str = "ShaftKind";

/// A level with no room and no wall taller than this is a roof level, m.
const ROOF_PARAPET: f64 = 2.0;
/// Storey height of a top storey with no level above and no room height, m.
const STOREY: f64 = 3.0;
/// Nominal column section when the model's member type is not read, m.
const COLUMN: f64 = 0.3;
/// Distances closer than this are the same, m.
const EPS: f64 = 1e-4;

/// The kind word of argument `k`: empty when left out, else a kind word in its spec form.
pub fn kind_arg(a: &J, k: &str) -> Result<String, String> {
    match &a[k] {
        J::Null => Ok(String::new()),
        J::String(s) if s.trim().is_empty() => Ok(String::new()),
        J::String(s) => kind_word(s).map(|k| k.key().to_string()).ok_or_else(|| {
            format!(
                "{k}: unknown room kind {s:?}; one of corridor, stair, lift, {}",
                RoomKind::ASKED.join(", ")
            )
        }),
        _ => Err(format!("{k} must be text")),
    }
}

/// A kind word, an alias of a data kind, or a core kind.
fn kind_word(s: &str) -> Option<RoomKind> {
    kinds::parse(&s.trim().to_lowercase())
        .map(|k| k.0)
        .or_else(|| RoomKind::from_key(s))
}

/// A room whose kind nothing in the model names: it reads as `Technical`.
#[derive(Clone, Debug, PartialEq)]
pub struct Unresolved {
    pub table: &'static str,
    pub id: i64,
    pub level: String,
    pub name: String,
}

/// What the model says about its building.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// Semantic fields filled, plan-only fields empty.
    pub project: GProject,
    /// Model level of each storey, then of each basement.
    pub levels: Vec<i64>,
    /// Model wall ids of each of those levels, in the order of the layout's walls.
    pub walls: Vec<Vec<i64>>,
    /// The roof level, when the model has one.
    pub roof_level: Option<i64>,
    /// Typology from the `Typology` property of the project, else `house`.
    pub typology: String,
    /// Where each room's kind came from: `property`, `name`, `fixtures`, `default`.
    pub kind_source: BTreeMap<&'static str, usize>,
    pub unresolved: Vec<Unresolved>,
    /// Components outside the built-in library: (id, family, type).
    pub unmatched: Vec<(i64, String, String)>,
}

struct Wall {
    id: i64,
    a: (f64, f64),
    b: (f64, f64),
    bulge: f64,
    height: f64,
    /// Faces off the axis along its left normal.
    lo: f64,
    hi: f64,
}

impl Wall {
    fn thickness(&self) -> f64 {
        self.hi - self.lo
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Text(t) if !t.trim().is_empty() => Some(t.trim().to_string()),
        Value::Integer(i) => Some(i.to_string()),
        _ => None,
    }
}

fn prop(m: &Model, kind: &str, id: i64, key: &str) -> Option<String> {
    m.props(kind, id)
        .ok()?
        .into_iter()
        .find(|p| p.0 == key)
        .and_then(|p| text(&p.1))
}

/// Family and type names of the built-in component library.
fn library() -> &'static [(&'static str, &'static str)] {
    static L: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    L.get_or_init(|| {
        let mut out = vec![];
        let mut fam: Option<&'static str> = None;
        for line in ddc_model::LIBRARY.lines() {
            let l = line.trim();
            if let Some(f) = l.strip_prefix("family ") {
                fam = Some(f.trim());
            } else if let (Some(f), Some(t)) = (fam, l.strip_prefix("type \"")) {
                if let Some(end) = t.find('"') {
                    out.push((f, &t[..end]));
                }
            } else if l == "---" {
                fam = None;
            }
        }
        out
    })
}

fn sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn len(a: (f64, f64)) -> f64 {
    dot(a, a).sqrt()
}

fn area(r: &[(f64, f64)]) -> f64 {
    (0..r.len())
        .map(|i| cross(r[i], r[(i + 1) % r.len()]))
        .sum::<f64>()
        / 2.0
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    len(sub(p, (a.0 + d.0 * t, a.1 + d.1 * t)))
}

fn ring_dist(p: (f64, f64), r: &[(f64, f64)]) -> f64 {
    (0..r.len())
        .map(|i| seg_dist(p, r[i], r[(i + 1) % r.len()]))
        .fold(f64::INFINITY, f64::min)
}

fn inside(p: (f64, f64), r: &[(f64, f64)]) -> bool {
    let mut c = false;
    for i in 0..r.len() {
        let (a, b) = (r[i], r[(i + 1) % r.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            c = !c;
        }
    }
    c
}

/// The straight wall whose face the room edge p->e lies on, with the edge's offset from the
/// wall axis along the wall's left normal and whether the room is on the wall's left.
fn face_wall<'a>(walls: &'a [Wall], p: (f64, f64), e: (f64, f64)) -> Option<(&'a Wall, f64, bool)> {
    let d = sub(e, p);
    let dl = len(d);
    if dl <= EPS {
        return None;
    }
    walls.iter().filter(|w| w.bulge == 0.0).find_map(|w| {
        let u = sub(w.b, w.a);
        let ul = len(u);
        if ul <= EPS || (cross(d, u) / (dl * ul)).abs() > 1e-6 {
            return None;
        }
        let (ux, uy) = (u.0 / ul, u.1 / ul);
        let n = (-uy, ux);
        let t = dot(sub(p, w.a), n);
        if (t - w.lo).abs() > EPS && (t - w.hi).abs() > EPS {
            return None;
        }
        let (s0, s1) = (dot(sub(p, w.a), (ux, uy)), dot(sub(e, w.a), (ux, uy)));
        let overlap = s0.max(s1).min(ul) - s0.min(s1).max(0.0);
        (overlap > EPS).then_some((w, t, dot(d, (ux, uy)) > 0.0))
    })
}

/// The outline moved from the wall faces out to the wall axes: every edge on a wall face shifts
/// by its offset from the axis, corners are the crossings of neighbouring edges.
fn to_axes(ring: &[(f64, f64)], walls: &[Wall]) -> Vec<(f64, f64)> {
    let n = ring.len();
    let lines: Vec<((f64, f64), (f64, f64))> = (0..n)
        .map(|i| {
            let (p, e) = (ring[i], ring[(i + 1) % n]);
            let shift = face_wall(walls, p, e).map_or((0.0, 0.0), |(w, t, _)| {
                let u = sub(w.b, w.a);
                let ul = len(u);
                (u.1 / ul * t, -u.0 / ul * t)
            });
            ((p.0 + shift.0, p.1 + shift.1), sub(e, p))
        })
        .collect();
    (0..n)
        .map(|i| {
            let (q0, d0) = lines[(i + n - 1) % n];
            let (q1, d1) = lines[i];
            let c = cross(d0, d1);
            if c.abs() < 1e-9 {
                return q1;
            }
            let t = cross(sub(q1, q0), d1) / c;
            (q0.0 + d0.0 * t, q0.1 + d0.1 * t)
        })
        .collect()
}

fn query<T>(
    m: &Model,
    sql: &str,
    args: impl rusqlite::Params,
    f: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, String> {
    let mut st = m.sql().prepare(sql).map_err(err)?;
    let rows = st.query_map(args, f).map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}

/// Kind of a room from its fixtures: the library family names say what the room is for.
fn kind_of_fixtures(fams: &[&str]) -> Option<RoomKind> {
    let has = |w: &[&str]| {
        fams.iter()
            .any(|f| w.iter().any(|x| f.to_lowercase().contains(x)))
    };
    if has(&["wc", "toilet", "urinal"]) {
        Some(RoomKind::Wc)
    } else if has(&["bath", "shower"]) {
        Some(RoomKind::Bath)
    } else if has(&["stove", "cooker", "hob", "kitchen"]) {
        Some(RoomKind::Kitchen)
    } else if has(&["bed"]) {
        Some(RoomKind::Bedroom)
    } else if has(&["desk"]) {
        Some(RoomKind::Office)
    } else {
        None
    }
}

/// Reads the plan semantics of every level of the model.
pub fn import(m: &Model) -> Result<Imported, String> {
    import_except(m, &BTreeSet::new())
}

/// [`import`] as if the components in `skip` were not there: what an earlier run of the
/// stages placed is not read back as the building's own.
pub fn import_except(m: &Model, skip: &BTreeSet<i64>) -> Result<Imported, String> {
    let levels: Vec<(i64, String, f64)> = query(
        m,
        "SELECT id, name, elevation FROM level ORDER BY elevation, id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut walls_of: BTreeMap<i64, Vec<Wall>> = BTreeMap::new();
    let rows = query(
        m,
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.bulge, w.height, w.offset0, \
         (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer l WHERE l.wtype=w.wtype) FROM wall w ORDER BY w.id",
        [],
        |r| {
            let total: f64 = r.get(9)?;
            let lo = r.get::<_, Option<f64>>(8)?.unwrap_or(-total / 2.0);
            let w = Wall {
                id: r.get(0)?,
                a: (r.get(2)?, r.get(3)?),
                b: (r.get(4)?, r.get(5)?),
                bulge: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
                height: r.get(7)?,
                lo,
                hi: lo + total,
            };
            Ok((r.get::<_, i64>(1)?, w))
        },
    )?;
    for (level, w) in rows {
        walls_of.entry(level).or_default().push(w);
    }
    // (id, level, name, number, point, height)
    type RoomRow = (i64, i64, String, String, (f64, f64), f64);
    let rooms: Vec<RoomRow> = query(
        m,
        "SELECT id, level, name, number, px, py, height FROM room ORDER BY id",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                (r.get(4)?, r.get(5)?),
                r.get(6)?,
            ))
        },
    )?;
    let comps: Vec<(i64, i64, (f64, f64, f64), f64, Option<i64>, String, String)> = query(
        m,
        "SELECT c.id, c.level, c.x, c.y, c.z, c.rotation, c.host_wall, \
         COALESCE((SELECT name FROM comp_family f WHERE f.id=t.family), ''), t.name \
         FROM comp c JOIN comp_type t ON t.id=c.ctype ORDER BY c.id",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                (r.get(2)?, r.get(3)?, r.get(4)?),
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        },
    )?;
    let comps: Vec<_> = comps.into_iter().filter(|c| !skip.contains(&c.0)).collect();
    let has_rooms: BTreeSet<i64> = rooms.iter().map(|r| r.1).collect();
    let roof_like = |id: i64| {
        !has_rooms.contains(&id)
            && walls_of
                .get(&id)
                .is_none_or(|w| w.iter().all(|w| w.height <= ROOF_PARAPET))
    };
    let top_storey = levels.iter().rposition(|l| !roof_like(l.0));
    let roof_at = top_storey.and_then(|k| {
        levels
            .iter()
            .skip(k + 1)
            .position(|l| roof_like(l.0))
            .map(|i| k + 1 + i)
    });
    let storey_ix: Vec<usize> = (0..levels.len())
        .filter(|&k| !roof_like(levels[k].0) && top_storey.is_some_and(|t| k <= t))
        .collect();

    // owners: distinct units in a number-aware order
    let mut units: Vec<String> = rooms
        .iter()
        .filter_map(|r| prop(m, "room", r.0, UNIT).or_else(|| prop(m, "room", r.0, "Apartment")))
        .collect();
    units.sort_by(|a, b| match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.cmp(b),
    });
    units.dedup();

    let mut out = Imported {
        walls: vec![],
        project: GProject {
            storeys: vec![],
            roof: PRoof {
                name: String::new(),
                elevation: 0.0,
                ring: vec![],
                slope: FLAT_FALL_DEG,
                overhang: 0.0,
                edges: vec![],
                vault: None,
                lift: 0.0,
                eave: None,
            },
            extra_roofs: vec![],
            copies: 1,
            court: None,
            podium: None,
            footprint: (0.0, 0.0),
            apartments: units.len() as u32,
            metrics: vec![],
            hvac: Default::default(),
            services: Default::default(),
            basements: vec![],
            site: Default::default(),
            shell: None,
            fire: Default::default(),
            lifts: Default::default(),
        },
        levels: vec![],
        roof_level: None,
        typology: prop(m, "project", 0, "Typology").unwrap_or_else(|| "house".to_string()),
        kind_source: BTreeMap::new(),
        unresolved: vec![],
        unmatched: vec![],
    };
    let shafts: Vec<(i64, i64, i64)> = query(
        m,
        "SELECT id, level, top_level FROM shaft ORDER BY id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let elev: BTreeMap<i64, f64> = levels.iter().map(|l| (l.0, l.2)).collect();
    let grids: Vec<GGrid> = query(
        m,
        "SELECT name, ax, ay, bx, by FROM grid ORDER BY id",
        [],
        |r| {
            Ok(GGrid {
                name: r.get(0)?,
                a: (r.get(1)?, r.get(2)?),
                b: (r.get(3)?, r.get(4)?),
            })
        },
    )?;
    let mut bbox = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut basements = vec![];
    for &k in &storey_ix {
        let (level, name, z) = (levels[k].0, levels[k].1.clone(), levels[k].2);
        let empty = vec![];
        let walls = walls_of.get(&level).unwrap_or(&empty);
        let mut l = GLayout::default();
        let mine: Vec<&RoomRow> = rooms.iter().filter(|r| r.1 == level).collect();
        let next = levels.get(k + 1).map(|n| n.2 - z);
        let height = next
            .or_else(|| mine.iter().map(|r| r.5).reduce(f64::max))
            .unwrap_or(STOREY);
        l.height = height;
        // slab: the largest outline on the level
        let slabs: Vec<i64> = query(
            m,
            "SELECT id FROM slab WHERE level=?1 ORDER BY id",
            [level],
            |r| r.get(0),
        )?;
        let mut best: Option<(f64, Vec<(f64, f64)>, Vec<Vec<(f64, f64)>>)> = None;
        for s in slabs {
            let pts: Vec<(i64, f64, f64)> = query(
                m,
                "SELECT ring, x, y FROM slab_vertex WHERE slab=?1 ORDER BY ring, idx",
                [s],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let mut rings: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
            for (ring, x, y) in pts {
                rings.entry(ring).or_default().push((x, y));
            }
            let outer = rings.remove(&0).unwrap_or_default();
            let a = area(&outer).abs();
            if outer.len() >= 3 && best.as_ref().is_none_or(|b| a > b.0 + EPS) {
                best = Some((a, outer, rings.into_values().collect()));
            }
        }
        if let Some((_, outer, holes)) = best {
            l.slab = outer;
            l.slab_holes = holes;
        }
        // shafts standing on this level, or reaching through it from below
        for (id, base, top) in &shafts {
            let (Some(z0), Some(z1)) = (elev.get(base), elev.get(top)) else {
                continue;
            };
            if *z0 > z + EPS || *z1 < z + height - EPS {
                continue;
            }
            let kind = prop(m, "shaft", *id, SHAFT_KIND).and_then(|s| ShaftKind::parse(&s));
            if kind.is_none() && *base == level {
                out.unresolved.push(Unresolved {
                    table: "shaft",
                    id: *id,
                    level: name.clone(),
                    name: String::new(),
                });
            }
            l.shafts.push(GShaft::new(
                m.shaft_ring(*id).map_err(err)?,
                kind.unwrap_or(ShaftKind::Duct),
            ));
        }
        // rooms: outline to the wall axes, kind, owner; the walls they lie on, by side
        let mut sides: BTreeMap<i64, [Vec<usize>; 2]> = BTreeMap::new();
        let mut prooms = vec![];
        for (i, r) in mine.iter().enumerate() {
            let rings = m
                .room_quantities(r.0)
                .map_err(err)?
                .map(|q| q.rings)
                .unwrap_or_default();
            for ring in &rings {
                for j in 0..ring.len() {
                    if let Some((w, _, left)) =
                        face_wall(walls, ring[j], ring[(j + 1) % ring.len()])
                    {
                        let s = &mut sides.entry(w.id).or_default()[usize::from(!left)];
                        if !s.contains(&i) {
                            s.push(i);
                        }
                    }
                }
            }
            let polygon = rings.first().map(|o| to_axes(o, walls)).unwrap_or_default();
            let fams: Vec<&str> = comps
                .iter()
                .filter(|c| c.1 == level && inside((c.2 .0, c.2 .1), &polygon))
                .map(|c| c.5.as_str())
                .collect();
            let (kind, source) = match prop(m, "room", r.0, ROOM_KIND).and_then(|s| kind_word(&s)) {
                Some(k) => (k, "property"),
                None => match kinds::of_name(&r.2) {
                    Some(k) => (k, "name"),
                    None => match kind_of_fixtures(&fams) {
                        Some(k) => (k, "fixtures"),
                        None => {
                            out.unresolved.push(Unresolved {
                                table: "room",
                                id: r.0,
                                level: name.clone(),
                                name: r.2.clone(),
                            });
                            (RoomKind::Technical, "default")
                        }
                    },
                },
            };
            *out.kind_source.entry(source).or_default() += 1;
            let unit = prop(m, "room", r.0, UNIT).or_else(|| prop(m, "room", r.0, "Apartment"));
            let apartment = unit
                .and_then(|u| units.iter().position(|x| *x == u))
                .map(|i| i as u32);
            for p in &polygon {
                bbox = (
                    bbox.0.min(p.0),
                    bbox.1.min(p.1),
                    bbox.2.max(p.0),
                    bbox.3.max(p.1),
                );
            }
            l.rooms.push(GRoom {
                name: r.2.clone(),
                apartment,
                point: r.4,
                polygon,
            });
            prooms.push(PRoom {
                kind,
                number: r.3.clone(),
                owner: apartment.map_or(PRole::Public, PRole::Apartment),
                asked: None,
                grown: false,
            });
        }
        // walls: the stored role, else from the slab edge and the rooms on either side
        for w in walls {
            let role = prop(m, "wall", w.id, WALL_ROLE)
                .and_then(|s| WallRole::parse(&s))
                .unwrap_or_else(|| {
                    let [left, right] = sides.get(&w.id).cloned().unwrap_or_default();
                    let tol = w.thickness() + 0.05;
                    let mid = ((w.a.0 + w.b.0) / 2.0, (w.a.1 + w.b.1) / 2.0);
                    let on_slab = l.slab.len() >= 3
                        && [w.a, w.b, mid]
                            .iter()
                            .all(|p| ring_dist(*p, &l.slab) <= tol);
                    let by_shaft = l.shafts.iter().any(|s| ring_dist(mid, &s.ring) <= tol);
                    let one_side = (left.is_empty() != right.is_empty()) && !by_shaft;
                    let owner = |s: &[usize]| s.iter().find_map(|&i| l.rooms[i].apartment);
                    let circ = left
                        .iter()
                        .chain(&right)
                        .any(|&i| prooms[i].kind.circulation());
                    if on_slab || one_side {
                        if z < -EPS {
                            WallRole::Retaining
                        } else {
                            WallRole::Exterior
                        }
                    } else if matches!((owner(&left), owner(&right)), (Some(a), Some(b)) if a != b)
                    {
                        WallRole::Party
                    } else if circ {
                        WallRole::Corridor
                    } else {
                        WallRole::Partition
                    }
                });
            l.walls.push(GWall {
                a: w.a,
                b: w.b,
                role,
                bulge: w.bulge,
                fire: None,
            });
        }
        let index: BTreeMap<i64, usize> =
            walls.iter().enumerate().map(|(i, w)| (w.id, i)).collect();
        let ops: Vec<(i64, f64, f64, f64, f64, String)> = query(
            m,
            "SELECT o.wall, o.along, o.width, o.sill, o.height, o.kind FROM opening o JOIN wall w ON w.id=o.wall \
             WHERE w.level=?1 ORDER BY o.id",
            [level],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )?;
        for (wall, along, width, sill, h, kind) in ops {
            let Some(&wall) = index.get(&wall) else {
                continue;
            };
            l.openings.push(GOpening {
                wall,
                along,
                door: kind == "door",
                width,
                height: h,
                sill,
                ty: None,
            });
        }
        l.columns = query(
            m,
            "SELECT x, y, rotation FROM col WHERE level=?1 ORDER BY id",
            [level],
            |r| {
                Ok(GColumn {
                    at: (r.get(0)?, r.get(1)?),
                    rotation: r.get(2)?,
                    section: (COLUMN, COLUMN),
                })
            },
        )?;
        for id in m.stairs(level).map_err(err)? {
            let s = m.stair(id).map_err(err)?;
            let rise = elev
                .get(&s.top_level)
                .map_or(height, |t| t + s.top_offset - z - s.base_offset);
            l.stairs.push(GStair {
                origin: s.origin,
                angle: s.angle,
                shape: s.shape,
                width: s.width,
                max_riser: s.max_riser,
                landing: s.landing,
                height: rise,
            });
        }
        l.grids = grids.clone();
        for (id, lv, at, rotation, host, fam, ty) in &comps {
            if *lv != level {
                continue;
            }
            match library()
                .iter()
                .find(|x| x.0 == fam.as_str() && x.1 == ty.as_str())
            {
                Some(&(family, ty)) => l.fixtures.push(GFixture {
                    family,
                    ty,
                    at: (at.0, at.1),
                    rotation: *rotation,
                    wall: host.and_then(|h| index.get(&h).copied()),
                    z: at.2,
                    scale: 1.0,
                    min_clear: 0.0,
                }),
                None => out.unmatched.push((*id, fam.clone(), ty.clone())),
            }
        }
        let stair_room = prooms.iter().position(|r| r.kind == RoomKind::Stair);
        let storey = PStorey {
            name,
            elevation: z,
            height,
            layout: l,
            rooms: prooms,
            stair_room,
            fit: vec![],
            curtains: vec![],
            railings: vec![],
        };
        if z < -EPS {
            basements.push((level, storey));
        } else {
            out.levels.push(level);
            out.project.storeys.push(storey);
        }
    }
    // the first basement is the one right under the ground floor
    basements.reverse();
    for (level, s) in basements {
        out.levels.push(level);
        out.project.basements.push(s);
    }
    out.walls = out.levels.iter().map(|lv| walls_of.get(lv).map(|w| w.iter().map(|x| x.id).collect()).unwrap_or_default()).collect();
    if bbox.0 <= bbox.2 {
        out.project.footprint = (bbox.2 - bbox.0, bbox.3 - bbox.1);
    }
    let top = out
        .project
        .storeys
        .last()
        .map(|s| (s.elevation + s.height, s.layout.slab.clone()));
    let (top_z, top_slab) = top.unwrap_or((0.0, vec![]));
    let roof = &mut out.project.roof;
    match roof_at {
        Some(k) => {
            let (id, name, z) = levels[k].clone();
            out.roof_level = Some(id);
            let own = walls_of
                .get(&id)
                .map(|w| w.iter().map(|w| w.a).collect::<Vec<_>>())
                .unwrap_or_default();
            roof.name = name;
            roof.elevation = z;
            roof.ring = if top_slab.len() >= 3 { top_slab } else { own };
        }
        None => {
            roof.elevation = top_z;
            roof.ring = top_slab;
        }
    }
    Ok(out)
}

/// Counts by kind word, sorted: what a dump shows and a round trip compares.
fn tally<'a>(words: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut t = BTreeMap::new();
    for w in words {
        *t.entry(w).or_default() += 1;
    }
    t
}

fn storey_json(s: &PStorey, level: i64) -> J {
    let l = &s.layout;
    json!({
        "level": level,
        "name": s.name,
        "elevation": s.elevation,
        "height": s.height,
        "spaces": l.rooms.iter().zip(&s.rooms).map(|(g, r)| json!({
            "name": g.name,
            "number": r.number,
            "kind": r.kind.key(),
            "unit": g.apartment,
            "area": (area(&g.polygon).abs() * 100.0).round() / 100.0,
        })).collect::<Vec<_>>(),
        "kinds": tally(s.rooms.iter().map(|r| r.kind.key())),
        "walls": tally(l.walls.iter().map(|w| w.role.key())),
        "doors": l.openings.iter().filter(|o| o.door).count(),
        "windows": l.openings.iter().filter(|o| !o.door).count(),
        "shafts": tally(l.shafts.iter().map(|h| h.kind.key())),
        "stairs": l.stairs.len(),
        "columns": l.columns.len(),
        "fixtures": l.fixtures.len(),
        "slab": !l.slab.is_empty(),
    })
}

/// The import as the tool answers it.
pub fn to_json(i: &Imported) -> J {
    let p = &i.project;
    let n = p.storeys.len();
    json!({
        "floors": n,
        "typology": i.typology,
        "storeys": p.storeys.iter().zip(&i.levels).map(|(s, l)| storey_json(s, *l)).collect::<Vec<_>>(),
        "basements": p.basements.iter().zip(&i.levels[n..]).map(|(s, l)| storey_json(s, *l)).collect::<Vec<_>>(),
        "roof": i.roof_level.map(|l| json!({"level": l, "name": p.roof.name, "elevation": p.roof.elevation})),
        "spaces": p.storeys.iter().chain(&p.basements).map(|s| s.rooms.len()).sum::<usize>(),
        "units": p.apartments,
        "kind_source": i.kind_source,
        "unresolved": i.unresolved.iter().map(|u| json!({"ref": format!("{}:{}", u.table, u.id), "level": u.level, "name": u.name})).collect::<Vec<_>>(),
        "unmatched": i.unmatched.iter().map(|u| json!({"ref": format!("comp:{}", u.0), "family": u.1, "type": u.2})).collect::<Vec<_>>(),
    })
}

/// `plan_semantics`: what the stages of the generator would read of this model.
pub fn plan_semantics(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let i = import(&c.ed.model)?;
    let j = to_json(&i);
    let mut o = Out::new(c.max_chars);
    o.put_own(
        "why",
        &json!("kinds come from the RoomKind property, else the room name in any listed language, else the fixtures; \
                unresolved rooms read as technical: give them a kind (create_elements kind, or a RoomKind property)"),
    );
    for k in [
        "floors",
        "typology",
        "roof",
        "spaces",
        "units",
        "kind_source",
    ] {
        o.put(k, &j[k]);
    }
    for k in ["storeys", "basements", "unresolved", "unmatched"] {
        o.list(k, j[k].as_array().map_or(&[][..], Vec::as_slice));
    }
    Ok(o.finish().into())
}
