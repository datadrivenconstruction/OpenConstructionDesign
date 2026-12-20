// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Analytical energy model of a project: spaces from the rooms, zones from the project's zones
//! (a room without one is a zone of its own), surfaces from the room outlines with the wall,
//! slab or roof that makes each of them, the other space or the outside or the ground behind
//! them, windows and doors in the walls, and constructions whose layers and U-values come
//! from the project's wall, slab and roof types and their materials (ISO 6946 surface
//! resistances). [`gbxml`] and [`idf`] write the same [`EnergyModel`].
//!
//! Geometry: a room's outline is its ring from `room_qty`, walls are found along each ring
//! edge the way the load calculation finds them, the space behind a wall is the room that
//! contains the point just behind it. An interior surface between two spaces exists once, owned
//! by the room with the smaller id (walls) or the upper room (floors); the writers give the
//! other side its mirror. The model is only read.

use std::collections::{HashMap, HashSet};

use ddc_model::Model;

pub mod gbxml;
pub mod idf;
#[cfg(test)]
mod tests;

/// A point in metres: x, y of the plan and the height above the project's zero.
pub type P3 = [f64; 3];

/// What lies behind a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    Outdoors,
    Ground,
    /// An interior surface with nothing on its other side (a wall marked interior to a void).
    Adiabatic,
    /// The space with this index.
    Space(usize),
}

/// The surface types of gbXML; EnergyPlus gets its own four from the tilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfKind {
    ExteriorWall,
    InteriorWall,
    UndergroundWall,
    Roof,
    Ceiling,
    InteriorFloor,
    ExposedFloor,
    UndergroundSlab,
    SlabOnGrade,
    /// An open boundary between two spaces: a room outline edge with no wall.
    Air,
}

impl SurfKind {
    /// The gbXML `surfaceType`.
    pub fn gbxml(self) -> &'static str {
        match self {
            SurfKind::ExteriorWall => "ExteriorWall",
            SurfKind::InteriorWall => "InteriorWall",
            SurfKind::UndergroundWall => "UndergroundWall",
            SurfKind::Roof => "Roof",
            SurfKind::Ceiling => "Ceiling",
            SurfKind::InteriorFloor => "InteriorFloor",
            SurfKind::ExposedFloor => "ExposedFloor",
            SurfKind::UndergroundSlab => "UndergroundSlab",
            SurfKind::SlabOnGrade => "SlabOnGrade",
            SurfKind::Air => "Air",
        }
    }

    pub fn is_wall(self) -> bool {
        matches!(self, SurfKind::ExteriorWall | SurfKind::InteriorWall | SurfKind::UndergroundWall | SurfKind::Air)
    }

    pub fn is_floor(self) -> bool {
        matches!(
            self,
            SurfKind::InteriorFloor | SurfKind::ExposedFloor | SurfKind::UndergroundSlab | SurfKind::SlabOnGrade
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub room: i64,
    pub name: String,
    pub number: String,
    pub level: String,
    pub level_id: i64,
    /// Elevation of the floor, metres.
    pub z: f64,
    pub height: f64,
    pub area: f64,
    pub volume: f64,
    /// Index into [`EnergyModel::zones`].
    pub zone: usize,
    /// Outer ring, counter-clockwise.
    pub outline: Vec<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub name: String,
    /// The project zone this is, `None` for the zone of a room that has none.
    pub zone_id: Option<i64>,
    pub spaces: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub thickness: f64,
    pub conductivity: f64,
    pub density: f64,
    pub specific_heat: f64,
    /// The project gave no conductivity: [`ASSUMED_CONDUCTIVITY`] stands in.
    pub assumed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConKind {
    Opaque,
    Window,
    Door,
    /// A boundary with no wall (EnergyPlus `Construction:AirBoundary`).
    Air,
}

/// Layers run from the outside (the side the surface faces) to the inside.
#[derive(Clone, Debug, PartialEq)]
pub struct Construction {
    pub name: String,
    pub kind: ConKind,
    pub layers: Vec<usize>,
    /// W/(m2 K) including the surface films; `None` when a layer has no known conductivity.
    pub u: Option<f64>,
    /// No project type stands behind it: the project's design value or a fixed default.
    pub default: bool,
    /// Solar heat gain coefficient of a window.
    pub shgc: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpeningKind {
    Window,
    Door,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    pub kind: OpeningKind,
    /// `opening:<id>`.
    pub source: String,
    pub construction: usize,
    /// Four corners, upper left first, counter-clockwise seen from outside.
    pub poly: Vec<P3>,
    pub width: f64,
    pub height: f64,
    pub area: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// `wall:<id>`, `slab:<id>`, `roof:<id>`, `room:<id>` (no building element behind it).
    pub source: String,
    pub kind: SurfKind,
    /// The space this surface belongs to; its outward normal points away from it.
    pub space: usize,
    pub boundary: Boundary,
    pub construction: usize,
    /// Counter-clockwise seen from outside the space.
    pub poly: Vec<P3>,
    pub area: f64,
    /// Degrees: 0 faces up, 90 vertical, 180 faces down.
    pub tilt: f64,
    /// Degrees clockwise from the plan's +Y of the outward normal.
    pub azimuth: f64,
    /// Lower left corner seen from outside (the minimum corner of a horizontal surface).
    pub origin: P3,
    pub width: f64,
    pub height: f64,
    pub openings: Vec<Opening>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnergyModel {
    pub name: String,
    /// Degrees from the plan's +Y to true north, counter-clockwise (as the load calculation reads it).
    pub north_deg: f64,
    pub spaces: Vec<Space>,
    pub zones: Vec<Zone>,
    pub surfaces: Vec<Surface>,
    pub constructions: Vec<Construction>,
    pub materials: Vec<Material>,
    pub warnings: Vec<String>,
}

/// Counts and areas of a model, for the status line, the tool answer and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Summary {
    pub spaces: usize,
    pub zones: usize,
    pub surfaces: usize,
    pub openings: usize,
    pub constructions: usize,
    pub materials: usize,
    pub floor_area: f64,
    pub exterior_wall_area: f64,
    pub window_area: f64,
}

/// Conductivity of a material that has none, W/(m K).
pub const ASSUMED_CONDUCTIVITY: f64 = 1.0;
/// Densities and specific heat a material without them gets (EnergyPlus needs both).
pub const ASSUMED_DENSITY: f64 = 1000.0;
pub const ASSUMED_SPECIFIC_HEAT: f64 = 1000.0;
/// Fallback U-values when neither the project's types nor its design values name one.
const U_WALL: f64 = 0.35;
const U_ROOF: f64 = 0.25;
const U_FLOOR: f64 = 0.35;
const U_WINDOW: f64 = 1.4;
const U_DOOR: f64 = 1.8;
const SHGC: f64 = 0.6;
/// Surface film resistances inside and outside, m2K/W (ISO 6946): wall, roof (heat flows up), floor.
const FILM_WALL: (f64, f64) = (0.13, 0.04);
const FILM_UP: (f64, f64) = (0.10, 0.04);
const FILM_DOWN: (f64, f64) = (0.17, 0.04);
/// Distance behind a wall face where the neighbouring room is looked for, metres.
const PROBE: f64 = 0.02;
/// Tolerance of "this edge lies on that wall face", metres.
const FACE_TOL: f64 = 1e-4;
/// Rooms this far above or below each other (gap between the top of one and the floor of the
/// other, metres) still face each other.
const STACK_GAP: f64 = 1.0;

impl EnergyModel {
    pub fn summary(&self) -> Summary {
        let mut s = Summary {
            spaces: self.spaces.len(),
            zones: self.zones.len(),
            surfaces: self.surfaces.len(),
            constructions: self.constructions.len(),
            materials: self.materials.len(),
            ..Default::default()
        };
        for sp in &self.spaces {
            s.floor_area += sp.area;
        }
        for su in &self.surfaces {
            if su.kind == SurfKind::ExteriorWall {
                s.exterior_wall_area += su.area;
            }
            for o in &su.openings {
                s.openings += 1;
                if o.kind == OpeningKind::Window {
                    s.window_area += o.area;
                }
            }
        }
        s
    }

    /// The area of every surface of `kind`.
    pub fn area_of(&self, kind: SurfKind) -> f64 {
        self.surfaces.iter().filter(|s| s.kind == kind).map(|s| s.area).sum()
    }
}

// ---- geometry -------------------------------------------------------------------------------

type V = (f64, f64);

fn signed_area(r: &[V]) -> f64 {
    let n = r.len();
    (0..n).map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1).sum::<f64>() / 2.0
}

fn inside(p: V, ring: &[V]) -> bool {
    let mut c = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

/// A point inside the outer ring and outside the holes.
fn in_rings(p: V, rings: &[Vec<V>]) -> bool {
    rings.first().is_some_and(|o| inside(p, o)) && !rings[1..].iter().any(|h| inside(p, h))
}

/// A point surely inside the room: the centroid of the outer ring when it is inside, else a
/// point just inside the middle of an edge.
fn interior_point(rings: &[Vec<V>]) -> V {
    let outer = &rings[0];
    let n = outer.len() as f64;
    let c = (outer.iter().map(|p| p.0).sum::<f64>() / n, outer.iter().map(|p| p.1).sum::<f64>() / n);
    if in_rings(c, rings) {
        return c;
    }
    for i in 0..outer.len() {
        let (p, e) = (outer[i], outer[(i + 1) % outer.len()]);
        let (dx, dy) = (e.0 - p.0, e.1 - p.1);
        let l = dx.hypot(dy);
        if l < 1e-9 {
            continue;
        }
        for k in [0.05, 0.2, 0.5] {
            // the outer ring runs counter-clockwise: the room is to the left
            let q = ((p.0 + e.0) / 2.0 - dy / l * k, (p.1 + e.1) / 2.0 + dx / l * k);
            if in_rings(q, rings) {
                return q;
            }
        }
    }
    c
}

fn ccw(mut r: Vec<V>) -> Vec<V> {
    if signed_area(&r) < 0.0 {
        r.reverse();
    }
    r
}

fn cw(mut r: Vec<V>) -> Vec<V> {
    if signed_area(&r) > 0.0 {
        r.reverse();
    }
    r
}

fn clean(mut r: Vec<V>) -> Vec<V> {
    if r.len() > 1 && (r[0].0 - r[r.len() - 1].0).abs() < 1e-9 && (r[0].1 - r[r.len() - 1].1).abs() < 1e-9 {
        r.pop();
    }
    r
}

/// Name made safe for both file formats: no control characters, no `, ; ! < >` and no edge blanks.
pub(crate) fn safe_name(s: &str, max: usize) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, ',' | ';' | '!' | '<' | '>' | '"' | '\'' | '&') { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(max).collect::<String>().trim().to_string()
}

/// `base`, or `base (n)` with the smallest n not taken (names compare without case).
fn unique(taken: &mut HashSet<String>, base: &str) -> String {
    let base = if base.is_empty() { "Unnamed" } else { base };
    let mut out = base.to_string();
    let mut n = 2;
    while !taken.insert(out.to_lowercase()) {
        out = format!("{base} ({n})");
        n += 1;
    }
    out
}

// ---- reading the project --------------------------------------------------------------------

struct RoomRow {
    id: i64,
    level: i64,
    name: String,
    number: String,
    height: f64,
    area: f64,
    volume: f64,
    rings: Vec<Vec<V>>,
}

struct WallRow {
    id: i64,
    wtype: i64,
    a: V,
    b: V,
    lo: f64,
    hi: f64,
    external: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Src {
    Wall,
    Slab,
}

/// Type name and layers (material, thickness) from the first layer on.
struct TypeBook {
    name: HashMap<(Src, i64), String>,
    layers: HashMap<(Src, i64), Vec<(String, f64)>>,
}

struct MatRow {
    conductivity: Option<f64>,
    density: Option<f64>,
    specific_heat: Option<f64>,
}

/// A slab or roof outline with the type it is made of.
struct Plate {
    level: i64,
    stype: i64,
    ring: Vec<V>,
    holes: Vec<Vec<V>>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn read_rooms(m: &Model) -> Result<Vec<RoomRow>, String> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT r.id, r.level, r.name, r.number, r.height, q.area, q.volume, q.rings \
             FROM room r JOIN room_qty q ON q.room = r.id ORDER BY r.id",
        )
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, String>(7)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    let mut out = vec![];
    for (id, level, name, number, height, area, volume, rings) in rows {
        let rings: Vec<Vec<V>> = serde_json::from_str(&rings).map_err(err)?;
        out.push(RoomRow { id, level, name, number, height, area, volume, rings });
    }
    Ok(out)
}

fn read_walls(m: &Model, level: i64) -> Result<Vec<WallRow>, String> {
    let mut st = m
        .sql()
        .prepare(
            "SELECT w.id, w.wtype, w.ax, w.ay, w.bx, w.by, w.offset0, \
             (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype), \
             (SELECT value FROM prop WHERE kind='wall' AND ref=w.id AND key=?2) \
             FROM wall w WHERE w.level=?1 AND COALESCE(w.bulge,0)=0 ORDER BY w.id",
        )
        .map_err(err)?;
    let rows = st
        .query_map(rusqlite::params![level, ddc_model::WALL_IS_EXTERNAL_KEY], |r| {
            let total: f64 = r.get(7)?;
            let lo = r.get::<_, Option<f64>>(6)?.unwrap_or(-total / 2.0);
            let external = match r.get::<_, Option<rusqlite::types::Value>>(8)? {
                Some(rusqlite::types::Value::Integer(i)) => Some(i != 0),
                Some(rusqlite::types::Value::Real(x)) => Some(x != 0.0),
                Some(rusqlite::types::Value::Text(t)) => match t.to_ascii_lowercase().as_str() {
                    "true" | "1" => Some(true),
                    "false" | "0" => Some(false),
                    _ => None,
                },
                _ => None,
            };
            Ok(WallRow {
                id: r.get(0)?,
                wtype: r.get(1)?,
                a: (r.get(2)?, r.get(3)?),
                b: (r.get(4)?, r.get(5)?),
                lo,
                hi: lo + total,
                external,
            })
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    Ok(rows)
}

fn read_types(m: &Model) -> Result<TypeBook, String> {
    let mut book = TypeBook { name: HashMap::new(), layers: HashMap::new() };
    for (src, names, layers) in [
        (Src::Wall, "SELECT id, name FROM wall_type", "SELECT wtype, material, thickness FROM wall_type_layer ORDER BY wtype, pos"),
        (Src::Slab, "SELECT id, name FROM slab_type", "SELECT stype, material, thickness FROM slab_type_layer ORDER BY stype, pos"),
    ] {
        let mut st = m.sql().prepare(names).map_err(err)?;
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(err)? {
            let (id, n) = r.map_err(err)?;
            book.name.insert((src, id), n);
        }
        let mut st = m.sql().prepare(layers).map_err(err)?;
        for r in st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?)))
            .map_err(err)?
        {
            let (id, mat, t) = r.map_err(err)?;
            book.layers.entry((src, id)).or_default().push((mat, t));
        }
    }
    Ok(book)
}

fn read_materials(m: &Model) -> Result<HashMap<String, MatRow>, String> {
    let mut st = m
        .sql()
        .prepare("SELECT name, conductivity, density, specific_heat FROM material")
        .map_err(err)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                MatRow { conductivity: r.get(1)?, density: r.get(2)?, specific_heat: r.get(3)? },
            ))
        })
        .map_err(err)?
        .collect::<Result<HashMap<_, _>, _>>()
        .map_err(err)?;
    Ok(rows)
}

/// Slab outlines (`table` slab) or roof contours (`table` roof) with their type.
fn read_plates(m: &Model, roofs: bool) -> Result<Vec<Plate>, String> {
    let (head, vert) = if roofs {
        ("SELECT id, level, stype FROM roof WHERE kind <> 'extrusion' ORDER BY id", "SELECT roof, 0, x, y FROM roof_vertex ORDER BY roof, idx")
    } else {
        ("SELECT id, level, stype FROM slab ORDER BY id", "SELECT slab, ring, x, y FROM slab_vertex ORDER BY slab, ring, idx")
    };
    let mut out: Vec<Plate> = vec![];
    let mut at: HashMap<i64, usize> = HashMap::new();
    let mut st = m.sql().prepare(head).map_err(err)?;
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))
        .map_err(err)?
    {
        let (id, level, stype) = r.map_err(err)?;
        at.insert(id, out.len());
        out.push(Plate { level, stype, ring: vec![], holes: vec![] });
    }
    let mut st = m.sql().prepare(vert).map_err(err)?;
    for r in st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?, r.get::<_, f64>(3)?)))
        .map_err(err)?
    {
        let (owner, ring, x, y) = r.map_err(err)?;
        let Some(&i) = at.get(&owner) else { continue };
        let p = &mut out[i];
        if ring == 0 {
            p.ring.push((x, y));
        } else {
            while p.holes.len() < ring as usize {
                p.holes.push(vec![]);
            }
            p.holes[ring as usize - 1].push((x, y));
        }
    }
    out.retain(|p| p.ring.len() >= 3);
    Ok(out)
}

// ---- constructions --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Def {
    Wall,
    Roof,
    Floor,
    Window,
    Door,
    Air,
}

/// U of the project's own values: `envelope.*` design values when the country names them.
struct Defaults {
    wall: f64,
    roof: f64,
    floor: f64,
    window: f64,
    shgc: f64,
}

struct Book<'a> {
    types: &'a TypeBook,
    mats: &'a HashMap<String, MatRow>,
    defaults: Defaults,
    out_mats: Vec<Material>,
    mat_ix: HashMap<(String, i64), usize>,
    cons: Vec<Construction>,
    con_ix: HashMap<(Src, i64, bool), usize>,
    def_ix: HashMap<Def, usize>,
    names: HashSet<String>,
    mat_names: HashSet<String>,
    warnings: Vec<String>,
    warned: HashSet<String>,
}

impl<'a> Book<'a> {
    fn material(&mut self, name: &str, thickness: f64) -> usize {
        let key = (name.to_string(), (thickness * 1e4).round() as i64);
        if let Some(&i) = self.mat_ix.get(&key) {
            return i;
        }
        let row = self.mats.get(name);
        let conductivity = row.and_then(|r| r.conductivity).filter(|k| *k > 0.0);
        if conductivity.is_none() && self.warned.insert(format!("k:{name}")) {
            self.warnings.push(format!(
                "material '{name}' has no conductivity: {ASSUMED_CONDUCTIVITY} W/(m K) is assumed and the U-values of constructions with it are left out"
            ));
        }
        let label = format!("{} {} mm", safe_name(name, 60), (thickness * 1000.0 * 10.0).round() / 10.0);
        let mat = Material {
            name: unique(&mut self.mat_names, &label),
            thickness,
            conductivity: conductivity.unwrap_or(ASSUMED_CONDUCTIVITY),
            density: row.and_then(|r| r.density).filter(|d| *d > 0.0).unwrap_or(ASSUMED_DENSITY),
            specific_heat: row.and_then(|r| r.specific_heat).filter(|c| *c >= 100.0).unwrap_or(ASSUMED_SPECIFIC_HEAT),
            assumed: conductivity.is_none(),
        };
        self.out_mats.push(mat);
        self.mat_ix.insert(key, self.out_mats.len() - 1);
        self.out_mats.len() - 1
    }

    /// The construction of type `id`; `reverse` lists its layers last to first (the stored
    /// order runs from the first layer of a wall, from the top of a slab).
    fn typed(&mut self, src: Src, id: i64, reverse: bool, def: Def) -> usize {
        if let Some(&i) = self.con_ix.get(&(src, id, reverse)) {
            return i;
        }
        let layers = self.types.layers.get(&(src, id)).cloned().unwrap_or_default();
        if layers.is_empty() {
            let i = self.default(def);
            self.con_ix.insert((src, id, reverse), i);
            return i;
        }
        let mut order: Vec<(String, f64)> = layers.into_iter().filter(|l| l.1 > 0.0).collect();
        if reverse {
            order.reverse();
        }
        let ixs: Vec<usize> = order.iter().map(|(n, t)| self.material(n, *t)).collect();
        let films = match (src, reverse) {
            (Src::Wall, _) => FILM_WALL,
            (Src::Slab, false) => FILM_UP,
            (Src::Slab, true) => FILM_DOWN,
        };
        let mut r = films.0 + films.1;
        let mut known = true;
        for &i in &ixs {
            let m = &self.out_mats[i];
            if m.assumed {
                known = false;
            }
            r += m.thickness / m.conductivity;
        }
        let base = self.types.name.get(&(src, id)).cloned().unwrap_or_else(|| format!("{src:?} type {id}"));
        let label = safe_name(&base, 80) + if reverse { " (reversed)" } else { "" };
        let c = Construction {
            name: unique(&mut self.names, &label),
            kind: ConKind::Opaque,
            layers: ixs,
            u: (known && r > 0.0).then(|| 1.0 / r),
            default: false,
            shgc: 0.0,
        };
        self.cons.push(c);
        let i = self.cons.len() - 1;
        self.con_ix.insert((src, id, reverse), i);
        i
    }

    fn default(&mut self, def: Def) -> usize {
        if let Some(&i) = self.def_ix.get(&def) {
            return i;
        }
        let (label, kind, u) = match def {
            Def::Wall => ("Default wall", ConKind::Opaque, self.defaults.wall),
            Def::Roof => ("Default roof", ConKind::Opaque, self.defaults.roof),
            Def::Floor => ("Default floor", ConKind::Opaque, self.defaults.floor),
            Def::Window => ("Default window", ConKind::Window, self.defaults.window),
            Def::Door => ("Default door", ConKind::Door, U_DOOR),
            Def::Air => ("Air boundary", ConKind::Air, 0.0),
        };
        let c = Construction {
            name: unique(&mut self.names, label),
            kind,
            layers: vec![],
            u: (def != Def::Air).then_some(u),
            default: true,
            shgc: if def == Def::Window { self.defaults.shgc } else { 0.0 },
        };
        self.cons.push(c);
        let i = self.cons.len() - 1;
        self.def_ix.insert(def, i);
        i
    }
}

// ---- building the model ---------------------------------------------------------------------

struct Edge {
    p: V,
    /// Unit direction and the unit outward normal (to the right of the direction).
    ed: V,
    out: V,
    len: f64,
}

fn ring_edges(ring: &[V]) -> Vec<Edge> {
    let n = ring.len();
    let mut v = vec![];
    for i in 0..n {
        let (p, e) = (ring[i], ring[(i + 1) % n]);
        let (dx, dy) = (e.0 - p.0, e.1 - p.1);
        let len = dx.hypot(dy);
        if len <= 1e-6 {
            continue;
        }
        let ed = (dx / len, dy / len);
        v.push(Edge { p, ed, out: (ed.1, -ed.0), len });
    }
    v
}

fn lerp(p: V, ed: V, s: f64) -> V {
    (p.0 + ed.0 * s, p.1 + ed.1 * s)
}

fn bbox(poly: &[P3]) -> (P3, f64, f64) {
    let min = |k: usize| poly.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
    let max = |k: usize| poly.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
    ([min(0), min(1), min(2)], max(0) - min(0), max(1) - min(1))
}

fn poly_area(poly: &[P3]) -> f64 {
    // area of the polygon from the vector sum of the cross products, any plane
    let mut n = [0.0; 3];
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        n[0] += a[1] * b[2] - a[2] * b[1];
        n[1] += a[2] * b[0] - a[0] * b[2];
        n[2] += a[0] * b[1] - a[1] * b[0];
    }
    (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() / 2.0
}

/// The project's design values for an unknown U, when the country names them.
fn defaults_of(m: &Model) -> Defaults {
    let mut d = Defaults { wall: U_WALL, roof: U_ROOF, floor: U_FLOOR, window: U_WINDOW, shgc: SHGC };
    if let Ok(b) = m.load_basis() {
        let ok = |x: f64| x.is_finite() && x > 0.0;
        if ok(b.u_wall.value) {
            d.wall = b.u_wall.value;
        }
        if ok(b.u_roof.value) {
            d.roof = b.u_roof.value;
        }
        if ok(b.u_ground.value) {
            d.floor = b.u_ground.value;
        }
        if ok(b.u_window.value) {
            d.window = b.u_window.value;
        }
        if b.g_window.is_finite() && b.g_window > 0.0 && b.g_window <= 1.0 {
            d.shgc = b.g_window;
        }
    }
    d
}

/// The analytical model of `m`; an error when the project has no room to make a space of.
pub fn build(m: &Model) -> Result<EnergyModel, String> {
    let levels = m.level_list().map_err(err)?;
    let z_of: HashMap<i64, f64> = levels.iter().map(|l| (l.0, l.2)).collect();
    let level_name: HashMap<i64, String> = levels.iter().map(|l| (l.0, l.1.clone())).collect();
    let mut warnings = vec![];

    // spaces
    let mut rooms = vec![];
    let mut rings_of: Vec<Vec<Vec<V>>> = vec![];
    let mut skipped = 0;
    for r in read_rooms(m)? {
        let mut rings: Vec<Vec<V>> = r.rings.iter().cloned().map(clean).filter(|g| g.len() >= 3).collect();
        if rings.is_empty() || !(r.area > 0.0) || !(r.height > 0.0) || !z_of.contains_key(&r.level) {
            skipped += 1;
            continue;
        }
        let outer = ccw(rings.remove(0));
        let mut all = vec![outer];
        all.extend(rings.into_iter().map(cw));
        rings_of.push(all);
        rooms.push(r);
    }
    if skipped > 0 {
        warnings.push(format!("{skipped} rooms without an outline, area or height are left out"));
    }
    if rooms.is_empty() {
        return Err("nothing to export: the project has no room with an outline (make rooms first)".into());
    }
    let holes = rings_of.iter().filter(|r| r.len() > 1).count();
    if holes > 0 {
        warnings.push(format!(
            "{holes} rooms have holes: their floors and ceilings are written without the holes, the space area is the net area"
        ));
    }

    let mut taken = HashSet::new();
    let mut spaces = vec![];
    for (r, rings) in rooms.iter().zip(&rings_of) {
        let base = safe_name(&if r.number.is_empty() { r.name.clone() } else { format!("{} {}", r.number, r.name) }, 80);
        spaces.push(Space {
            room: r.id,
            name: unique(&mut taken, &base),
            number: r.number.clone(),
            level: level_name.get(&r.level).cloned().unwrap_or_default(),
            level_id: r.level,
            z: z_of[&r.level],
            height: r.height,
            area: r.area,
            volume: r.volume,
            zone: 0,
            outline: rings[0].clone(),
        });
    }
    let index_of: HashMap<i64, usize> = rooms.iter().enumerate().map(|(i, r)| (r.id, i)).collect();

    // zones: the project's, then one for each room that is in none
    let mut zones: Vec<Zone> = vec![];
    let mut ztaken = HashSet::new();
    for (zid, z) in m.zones().map_err(err)? {
        let members: Vec<usize> = z.rooms.iter().filter_map(|r| index_of.get(r).copied()).collect();
        if members.is_empty() {
            continue;
        }
        for &s in &members {
            spaces[s].zone = zones.len();
        }
        zones.push(Zone { name: unique(&mut ztaken, &safe_name(&z.name, 80)), zone_id: Some(zid), spaces: members });
    }
    let zoned: HashSet<usize> = zones.iter().flat_map(|z| z.spaces.iter().copied()).collect();
    for i in 0..spaces.len() {
        if !zoned.contains(&i) {
            spaces[i].zone = zones.len();
            let name = unique(&mut ztaken, &spaces[i].name.clone());
            zones.push(Zone { name, zone_id: None, spaces: vec![i] });
        }
    }

    // what the surfaces are made of
    let types = read_types(m)?;
    let mats = read_materials(m)?;
    let mut book = Book {
        types: &types,
        mats: &mats,
        defaults: defaults_of(m),
        out_mats: vec![],
        mat_ix: HashMap::new(),
        cons: vec![],
        con_ix: HashMap::new(),
        def_ix: HashMap::new(),
        names: HashSet::new(),
        mat_names: HashSet::new(),
        warnings: vec![],
        warned: HashSet::new(),
    };
    let slabs = read_plates(m, false)?;
    let roofs = read_plates(m, true)?;
    let plate_at = |plates: &[Plate], level: Option<i64>, p: V| -> Option<i64> {
        plates
            .iter()
            .find(|s| level.is_none_or(|l| s.level == l) && inside(p, &s.ring) && !s.holes.iter().any(|h| inside(p, h)))
            .map(|s| s.stype)
    };

    // the room above and below each room, by a point inside it
    let probes: Vec<V> = rings_of.iter().map(|r| interior_point(r)).collect();
    let mut level_rooms: Vec<(f64, Vec<usize>)> = vec![];
    for (i, sp) in spaces.iter().enumerate() {
        match level_rooms.iter_mut().find(|l| (l.0 - sp.z).abs() < 1e-6) {
            Some(l) => l.1.push(i),
            None => level_rooms.push((sp.z, vec![i])),
        }
    }
    level_rooms.sort_by(|a, b| a.0.total_cmp(&b.0));
    let facing = |i: usize, up: bool| -> Option<usize> {
        let sp = &spaces[i];
        let mut cands: Vec<&(f64, Vec<usize>)> = level_rooms.iter().filter(|l| if up { l.0 > sp.z + 1e-6 } else { l.0 < sp.z - 1e-6 }).collect();
        if !up {
            cands.reverse();
        }
        for (z, ids) in cands {
            if let Some(&j) = ids.iter().find(|&&j| in_rings(probes[i], &rings_of[j])) {
                let gap = if up { *z - (sp.z + sp.height) } else { sp.z - (*z + spaces[j].height) };
                return (gap < STACK_GAP).then_some(j);
            }
        }
        None
    };
    let below: Vec<Option<usize>> = (0..spaces.len()).map(|i| facing(i, false)).collect();
    let above: Vec<Option<usize>> = (0..spaces.len()).map(|i| facing(i, true)).collect();
    // the upper room of a pair owns the surface between them; each lower room has one partner
    let mut partner: Vec<Option<usize>> = vec![None; spaces.len()];
    let mut taken_below: HashSet<usize> = HashSet::new();
    for i in 0..spaces.len() {
        if let Some(q) = below[i] {
            if taken_below.insert(q) {
                partner[i] = Some(q);
            }
        }
    }
    let lowest = level_rooms.first().map_or(0.0, |l| l.0);
    let mut has_upper = vec![false; spaces.len()];
    for p in partner.iter().flatten() {
        has_upper[*p] = true;
    }
    let mut on_level: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, sp) in spaces.iter().enumerate() {
        on_level.entry(sp.level_id).or_default().push(i);
    }

    // walls of a level, read once
    let mut walls_of: HashMap<i64, Vec<WallRow>> = HashMap::new();
    let mut surfaces: Vec<Surface> = vec![];
    let (mut gaps, mut other_openings) = (0usize, 0usize);
    let mut opening_rows = m
        .sql()
        .prepare_cached("SELECT id, along, width, sill, height, kind FROM opening WHERE wall=?1 ORDER BY id")
        .map_err(err)?;

    for (i, r) in rooms.iter().enumerate() {
        if !walls_of.contains_key(&r.level) {
            walls_of.insert(r.level, read_walls(m, r.level)?);
        }
        let walls = &walls_of[&r.level];
        let (z0, h) = (spaces[i].z, r.height);
        for ring in &rings_of[i] {
            for ed in ring_edges(ring) {
                // walls along this edge: (from, to along the edge, wall, reverse layers)
                let mut parts: Vec<(f64, f64, usize, bool)> = vec![];
                for (wi, w) in walls.iter().enumerate() {
                    let u = (w.b.0 - w.a.0, w.b.1 - w.a.1);
                    let wl = u.0.hypot(u.1);
                    if wl <= 1e-6 || (ed.ed.0 * u.1 - ed.ed.1 * u.0).abs() / wl > 1e-6 {
                        continue;
                    }
                    let un = (u.0 / wl, u.1 / wl);
                    let n = (-un.1, un.0);
                    let t = (ed.p.0 - w.a.0) * n.0 + (ed.p.1 - w.a.1) * n.1;
                    let on_lo = (t - w.lo).abs() <= FACE_TOL;
                    if !on_lo && (t - w.hi).abs() > FACE_TOL {
                        continue;
                    }
                    let s = |q: V| (q.0 - ed.p.0) * ed.ed.0 + (q.1 - ed.p.1) * ed.ed.1;
                    let (s0, s1) = (s(w.a).min(s(w.b)).max(0.0), s(w.a).max(s(w.b)).min(ed.len));
                    if s1 - s0 > 1e-6 {
                        // the room is on the low side of a wall whose layers start at the low face:
                        // its first layer is then the inside, so outside-first is the reverse
                        parts.push((s0, s1, wi, on_lo));
                    }
                }
                parts.sort_by(|a, b| a.0.total_cmp(&b.0));
                // cut into walls and gaps
                let mut cuts: Vec<(f64, f64, Option<(usize, bool)>)> = vec![];
                let mut at = 0.0;
                for (s0, s1, wi, rev) in parts {
                    if s1 <= at + 1e-6 {
                        continue;
                    }
                    let from = s0.max(at);
                    if from > at + 1e-3 {
                        cuts.push((at, from, None));
                    }
                    cuts.push((from, s1, Some((wi, rev))));
                    at = s1;
                }
                if ed.len > at + 1e-3 {
                    cuts.push((at, ed.len, None));
                }
                for (s0, s1, wall) in cuts {
                    let mid = lerp(ed.p, ed.ed, (s0 + s1) / 2.0);
                    let thick = wall.map_or(0.0, |(wi, _)| walls[wi].hi - walls[wi].lo);
                    let behind = (mid.0 + ed.out.0 * (thick + PROBE), mid.1 + ed.out.1 * (thick + PROBE));
                    let neighbour = on_level[&r.level]
                        .iter()
                        .copied()
                        .find(|&q| q != i && in_rings(behind, &rings_of[q]));
                    let external = wall.and_then(|(wi, _)| walls[wi].external);
                    let (kind, boundary) = match (wall.is_some(), external, neighbour) {
                        (true, Some(true), _) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                        (true, _, Some(q)) => (SurfKind::InteriorWall, Boundary::Space(q)),
                        (true, Some(false), None) => (SurfKind::InteriorWall, Boundary::Adiabatic),
                        (true, _, None) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                        (false, _, Some(q)) => (SurfKind::Air, Boundary::Space(q)),
                        (false, _, None) => (SurfKind::ExteriorWall, Boundary::Outdoors),
                    };
                    if wall.is_none() && neighbour.is_none() {
                        gaps += 1;
                    }
                    // an interior surface belongs to the room with the smaller index
                    if let Boundary::Space(q) = boundary {
                        if q < i {
                            continue;
                        }
                    }
                    let (kind, boundary) = if kind == SurfKind::ExteriorWall && z0 + h <= 0.05 {
                        (SurfKind::UndergroundWall, Boundary::Ground)
                    } else {
                        (kind, boundary)
                    };
                    let con = match wall {
                        Some((wi, rev)) => book.typed(Src::Wall, walls[wi].wtype, rev, Def::Wall),
                        None if kind == SurfKind::Air => book.default(Def::Air),
                        None => book.default(Def::Wall),
                    };
                    let (a, b) = (lerp(ed.p, ed.ed, s0), lerp(ed.p, ed.ed, s1));
                    // upper left first, counter-clockwise seen from outside
                    let poly = vec![[a.0, a.1, z0 + h], [a.0, a.1, z0], [b.0, b.1, z0], [b.0, b.1, z0 + h]];
                    let mut openings = vec![];
                    if let Some((wi, _)) = wall {
                        let w = &walls[wi];
                        let u = (w.b.0 - w.a.0, w.b.1 - w.a.1);
                        let wl = u.0.hypot(u.1);
                        let un = (u.0 / wl, u.1 / wl);
                        let rows: Vec<(i64, f64, f64, f64, f64, String)> = opening_rows
                            .query_map([w.id], |q| {
                                Ok((q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?, q.get(4)?, q.get(5)?))
                            })
                            .map_err(err)?
                            .collect::<Result<_, _>>()
                            .map_err(err)?;
                        for (oid, along, width, sill, oh, okind) in rows {
                            let okind = match okind.as_str() {
                                "window" => OpeningKind::Window,
                                "door" => OpeningKind::Door,
                                _ => {
                                    other_openings += 1;
                                    continue;
                                }
                            };
                            let c = along + width / 2.0;
                            let q = (w.a.0 + un.0 * c, w.a.1 + un.1 * c);
                            let sc = (q.0 - ed.p.0) * ed.ed.0 + (q.1 - ed.p.1) * ed.ed.1;
                            if sc < s0 - 1e-6 || sc > s1 + 1e-6 {
                                continue;
                            }
                            let (o0, o1) = ((sc - width / 2.0).max(s0), (sc + width / 2.0).min(s1));
                            let (v0, v1) = (sill.max(0.0), (sill + oh).min(h));
                            if o1 - o0 < 1e-3 || v1 - v0 < 1e-3 {
                                continue;
                            }
                            let (pa, pb) = (lerp(ed.p, ed.ed, o0), lerp(ed.p, ed.ed, o1));
                            let opoly = vec![
                                [pa.0, pa.1, z0 + v1],
                                [pa.0, pa.1, z0 + v0],
                                [pb.0, pb.1, z0 + v0],
                                [pb.0, pb.1, z0 + v1],
                            ];
                            let con = match okind {
                                OpeningKind::Window => book.default(Def::Window),
                                OpeningKind::Door => book.default(Def::Door),
                            };
                            openings.push(Opening {
                                kind: okind,
                                source: format!("opening:{oid}"),
                                construction: con,
                                poly: opoly,
                                width: o1 - o0,
                                height: v1 - v0,
                                area: (o1 - o0) * (v1 - v0),
                            });
                        }
                    }
                    let azimuth = ed.out.0.atan2(ed.out.1).to_degrees().rem_euclid(360.0);
                    surfaces.push(Surface {
                        source: wall.map_or_else(|| format!("room:{}", r.id), |(wi, _)| format!("wall:{}", walls[wi].id)),
                        kind,
                        space: i,
                        boundary,
                        construction: con,
                        poly,
                        area: (s1 - s0) * h,
                        tilt: 90.0,
                        azimuth,
                        origin: [a.0, a.1, z0],
                        width: s1 - s0,
                        height: h,
                        openings,
                    });
                }
            }
        }

        // floor
        let outer = &rings_of[i][0];
        let floor_poly: Vec<P3> = cw(outer.clone()).iter().map(|p| [p.0, p.1, z0]).collect();
        let slab_here = plate_at(&slabs, Some(r.level), probes[i]);
        let floor_con = |book: &mut Book| match slab_here {
            Some(t) => book.typed(Src::Slab, t, true, Def::Floor),
            None => book.default(Def::Floor),
        };
        let ground = z0 <= lowest + 0.5 || z0 <= 0.5;
        let (fk, fb) = match (below[i], partner[i]) {
            (Some(q), Some(_)) => (SurfKind::InteriorFloor, Boundary::Space(q)),
            (Some(_), None) => (SurfKind::InteriorFloor, Boundary::Adiabatic),
            (None, _) if ground && z0 < -0.05 => (SurfKind::UndergroundSlab, Boundary::Ground),
            (None, _) if ground => (SurfKind::SlabOnGrade, Boundary::Ground),
            (None, _) => (SurfKind::ExposedFloor, Boundary::Outdoors),
        };
        let con = floor_con(&mut book);
        surfaces.push(horizontal(format!("{}:{}", if slab_here.is_some() { "slab" } else { "room" }, r.id), fk, i, fb, con, floor_poly, 180.0));

        // ceiling or roof: only when no room above takes it as its floor
        if !has_upper[i] {
            let top: Vec<P3> = outer.iter().map(|p| [p.0, p.1, z0 + h]).collect();
            if above[i].is_some() {
                let con = floor_con(&mut book);
                surfaces.push(horizontal(format!("room:{}", r.id), SurfKind::Ceiling, i, Boundary::Adiabatic, con, top, 0.0));
            } else {
                let (con, src) = match plate_at(&roofs, None, probes[i]) {
                    Some(t) => (book.typed(Src::Slab, t, false, Def::Roof), "roof"),
                    None => match slabs
                        .iter()
                        .filter(|s| z_of.get(&s.level).is_some_and(|z| *z >= z0 + h - 0.5))
                        .find(|s| inside(probes[i], &s.ring) && !s.holes.iter().any(|g| inside(probes[i], g)))
                    {
                        Some(s) => (book.typed(Src::Slab, s.stype, false, Def::Roof), "slab"),
                        None => (book.default(Def::Roof), "room"),
                    },
                };
                surfaces.push(horizontal(format!("{src}:{}", r.id), SurfKind::Roof, i, Boundary::Outdoors, con, top, 0.0));
            }
        }
    }
    if gaps > 0 {
        warnings.push(format!(
            "{gaps} room outline edges have no straight wall and no room behind them (curved walls are not read): they are written as exterior walls of the default wall"
        ));
    }
    if other_openings > 0 {
        warnings.push(format!("{other_openings} openings that are neither windows nor doors are not written"));
    }
    let defaulted: Vec<&str> = book.cons.iter().filter(|c| c.default && c.kind != ConKind::Air).map(|c| c.name.as_str()).collect();
    if !defaulted.is_empty() {
        warnings.push(format!(
            "no project type or material data stands behind: {}; the project's design U-values or fixed defaults are used",
            defaulted.join(", ")
        ));
    }
    warnings.extend(std::mem::take(&mut book.warnings));
    let info = m.project_info().map_err(err)?;
    let north_deg = m.load_basis().map(|b| b.north_deg).unwrap_or(0.0);
    Ok(EnergyModel {
        name: info.name,
        north_deg: if north_deg.is_finite() { north_deg } else { 0.0 },
        spaces,
        zones,
        surfaces,
        constructions: book.cons,
        materials: book.out_mats,
        warnings,
    })
}

fn horizontal(source: String, kind: SurfKind, space: usize, boundary: Boundary, construction: usize, poly: Vec<P3>, tilt: f64) -> Surface {
    let (origin, width, height) = bbox(&poly);
    Surface {
        source,
        kind,
        space,
        boundary,
        construction,
        area: poly_area(&poly),
        poly,
        tilt,
        azimuth: 0.0,
        origin,
        width,
        height,
        openings: vec![],
    }
}

/// The project as a gbXML 7.03 document, with what was left out or assumed.
pub fn export_gbxml(m: &Model) -> Result<(String, EnergyModel), String> {
    let e = build(m)?;
    Ok((gbxml::write(&e), e))
}

/// The project as an EnergyPlus 24.2 input file (IDF), with what was left out or assumed.
pub fn export_idf(m: &Model) -> Result<(String, EnergyModel), String> {
    let e = build(m)?;
    Ok((idf::write(&e), e))
}

/// One line saying what an export wrote, for the status line and the tool answer.
pub fn describe(e: &EnergyModel) -> String {
    let s = e.summary();
    format!(
        "{} spaces, {} zones, {} surfaces, {} openings, {} constructions, floor area {:.1} m2",
        s.spaces, s.zones, s.surfaces, s.openings, s.constructions, s.floor_area
    )
}
