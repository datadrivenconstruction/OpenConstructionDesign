// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Building services of a whole building from one request (`layout_services`): reads the rooms,
//! their use and design loads, places terminals and plant, finds one bank of risers through all
//! storeys and routes every system from its plant through the risers to the rooms. Nothing here
//! knows a building type: room use, areas, loads and geometry decide.

use super::exec::ModelStep;
use super::furnish_tool::{self as fit, Area};
use super::plan::{push, CompileCx, PlanError};
use ddc_gen::project::{kinds, RoomKind};
use ddc_model::{
    CompHost, CompSpec, DeviceSpec, LayoutPart, MepBlocks, MepBuild, MepExit, MepStand, Model, NetReq, RouteFrom,
    RouteMetrics, SystemKind,
};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

type P = (f64, f64);

/// Groups of systems the tool lays out, in the order the reply lists them.
pub const SYSTEMS: [&str; 7] =
    ["drainage", "ventilation", "sprinklers", "heating", "cooling", "water", "power"];

/// Design values the layout assumes; every one it used is written out in the reply.
mod assume {
    /// Extract of a wet room or kitchen, m3/h.
    pub const WET_EXTRACT: f64 = 60.0;
    /// Least outdoor air of an occupied room without a load of its own, m3/h per m2.
    pub const AIR_M2: f64 = 1.5;
    /// Output of a 1.0 x 0.5 m radiator, W, and the temperature drop of heating water, K.
    pub const RADIATOR_W: f64 = 1000.0;
    pub const HEAT_DT: f64 = 10.0;
    /// Output of a cooling cassette, W, and the temperature rise of chilled water, K.
    pub const CASSETTE_W: f64 = 5000.0;
    pub const COOL_DT: f64 = 6.0;
    /// Cooling below this, W/m2, is left to ventilation unless asked for.
    pub const COOL_FROM: f64 = 50.0;
    /// Floor area of one sprinkler, m2, and the heads taken to open together.
    pub const HEAD_M2: f64 = 12.0;
    pub const HEADS: usize = 18;
    /// Sprinklers without being asked from this floor area, m2, or number of storeys.
    pub const SPRINKLER_M2: f64 = 1500.0;
    pub const SPRINKLER_STOREYS: usize = 5;
    /// Maintained illuminance, lx, of work rooms and of the rest; flux and upkeep of a light.
    pub const LUX_WORK: f64 = 300.0;
    pub const LUX: f64 = 150.0;
    pub const LIGHT_LM: f64 = 6000.0;
    pub const UPKEEP: f64 = 0.6;
    /// Floor area of one socket, m2.
    pub const SOCKET_M2: f64 = 15.0;
    /// Rooms higher than this get no radiators.
    pub const TALL: f64 = 4.5;
    /// Clear height kept under ceiling terminals, and the least void over them, m.
    pub const CLEAR: f64 = 2.1;
    pub const VOID: f64 = 0.15;
    /// Ceiling terminals of a tall room hang this far under its beams: the supply main (0.63 m)
    /// with its gap, the extract main under it (half of it) with its gap, then the elbow and the
    /// straight of their own duct (0.4 m).
    pub const HANG: f64 = 0.63 + 0.05 + 0.63 / 2.0 + 0.05 + 1.5 * 0.4 * (1.0 + 1.05);
    /// Fall of drains, percent.
    pub const FALL: f64 = 2.0;
    /// Drains farther apart than this in plan get a stack of their own, m.
    pub const STACK_REACH: f64 = 10.0;
}

/// What the request fixes; the rest follows from the building.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// Words of `SYSTEMS`; empty: what the building needs.
    pub systems: Vec<String>,
    /// Room of the plant: number or name.
    pub plant: Option<String>,
    /// Outline of the shaft the risers go in.
    pub shaft: Option<Vec<P>>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Words of `SYSTEMS` this layout placed or laid something of, and those whose turn did not
    /// come in its time: nothing of them is in the draft.
    pub asked: Vec<String>,
    pub left: Vec<String>,
    pub systems: Vec<J>,
    pub rooms: usize,
    pub served: BTreeMap<String, usize>,
    pub plant: Vec<J>,
    pub risers: Vec<J>,
    pub assumed: Vec<String>,
    pub not_done: Vec<String>,
    /// Ends no network reaches, by system.
    pub open: BTreeMap<String, J>,
    /// The same ends, and the places where services lie in each other or in the structure.
    pub ends: Vec<(i64, String)>,
    pub crossings: Vec<Crossing>,
    /// Ends that are joined, but only to a part of the system no plant feeds, by system.
    pub unfed: BTreeMap<String, BTreeSet<(i64, String)>>,
    pub site: Vec<SitePoint>,
}

/// Where a system meets the site network: what the designer of the site needs to know.
#[derive(Clone, Debug, PartialEq)]
pub struct SitePoint {
    pub system: String,
    pub size: String,
    pub flow: String,
    pub what: (String, i64),
    pub level: String,
    /// Plan point and height.
    pub at: (f64, f64, f64),
}

/// Two elements in each other: the systems (or the kind of structure), and both elements.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    pub systems: String,
    pub level: Option<i64>,
    pub a: (String, i64),
    pub b: (String, i64),
    /// The middle of where they meet, m.
    pub at: [f64; 3],
}

impl Report {
    /// Crossings by pair of systems, most first.
    pub fn crossed(&self) -> Vec<(&str, usize)> {
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.crossings {
            *by.entry(&c.systems).or_default() += 1;
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        v
    }

    /// The systems left out, as the kinds the card has names for.
    pub fn left_kinds(&self) -> Vec<SystemKind> {
        let kinds = |g: &String| match g.as_str() {
            "drainage" => vec![SystemKind::Sanitary],
            "ventilation" => vec![SystemKind::SupplyAir, SystemKind::ReturnAir],
            "sprinklers" => vec![SystemKind::Sprinkler],
            "heating" => vec![SystemKind::Heating],
            "cooling" => vec![SystemKind::ChilledWater],
            "water" => vec![SystemKind::ColdWater, SystemKind::HotWater],
            _ => vec![SystemKind::Power],
        };
        self.left.iter().flat_map(kinds).collect()
    }

    /// The elements to look at: those that cross, then those left open.
    pub fn left(&self) -> Vec<(String, i64)> {
        let mut v: Vec<(String, i64)> = self.crossings.iter().flat_map(|c| [c.a.clone(), c.b.clone()]).collect();
        v.extend(self.ends.iter().chain(self.unfed.values().flatten()).map(|e| ("comp".to_string(), e.0)));
        v.sort();
        v.dedup();
        v
    }
}

struct Wall {
    id: i64,
    a: P,
    b: P,
    half: f64,
}

struct Level {
    id: i64,
    name: String,
    z: f64,
    /// Absolute underside of the structure above, and of the beams its mains run under.
    under: f64,
    soffit: f64,
    /// Least height of ceiling terminals above the level.
    drop: f64,
    walls: Vec<Wall>,
    /// Middle and half width of the doors and the windows.
    doors: Vec<(P, f64)>,
    windows: Vec<(P, f64)>,
    /// Plan boxes taken near the floor, and at the ceiling.
    floor: Vec<(P, P)>,
    ceiling: Vec<(P, P)>,
    /// Beams under the floor and overhead.
    beams: [Vec<(P, P)>; 2],
    /// Connectors that look into a wall, true for a cable: what they are joined by runs inside it.
    in_wall: Vec<(P, bool)>,
    /// Where the cables of the sockets bend, behind their walls.
    bends: Vec<(P, P)>,
}

/// What a piece along a wall asks of its place.
#[derive(Default)]
struct Fit {
    hosted: bool,
    /// On a wall with the outdoors behind it.
    outer: bool,
    /// What stands there: its own connectors ask for a way up to the mains.
    piece: Option<Piece>,
    /// Without its pipes it serves nothing: no place rather than one they cannot leave.
    piped: bool,
    /// Its drain goes straight down this far from the wall.
    drain: Option<f64>,
    /// Its connectors into the wall, along the wall from its middle.
    ports: &'static [f64],
    /// Cables, whose bend needs the whole of a thin wall and some of what is behind it.
    cable: bool,
    /// Half the width of a body close to the wall.
    body: f64,
}

/// A type of a family and how it stands at a wall.
#[derive(Clone, Copy)]
struct Piece {
    family: &'static str,
    ty: &'static str,
    stand: Stand,
}

#[derive(Clone, Copy)]
enum Stand {
    /// On the wall, this high over the floor.
    Hung(f64),
    /// On the floor with its back to the wall, this deep.
    Floor(f64),
}

impl Piece {
    /// What plant asks of its place: a unit on a wall a way for its pipes; one on the floor
    /// stands where the plant room has the place, as before any pipe is asked, so the risers and
    /// mains that come after it are planned from where it always stood.
    fn unit_fit(self, outer: bool) -> Fit {
        let on_wall = matches!(self.stand, Stand::Hung(_));
        Fit { hosted: on_wall, outer, piece: on_wall.then_some(self), piped: on_wall, ..Fit::default() }
    }
}

const fn hung(family: &'static str, ty: &'static str, z: f64) -> Option<Piece> {
    Some(Piece { family, ty, stand: Stand::Hung(z) })
}

const WC: Fit = Fit { hosted: true, outer: false, piece: hung("WC", "Floor 650", 0.0), piped: false, drain: Some(0.15), ports: &[-0.14, 0.14], cable: false, body: 0.0 };
const BASIN: Fit = Fit { hosted: true, outer: false, piece: hung("Washbasin", "500", 0.0), piped: false, drain: Some(0.35), ports: &[-0.05, 0.05], cable: false, body: 0.0 };
const RADIATOR: Fit = Fit { hosted: true, outer: false, piece: hung("Radiator", "1000x500", 0.0), piped: true, drain: None, ports: &[-0.47, 0.47], cable: false, body: 0.5 };
const SOCKET: Fit = Fit { hosted: true, outer: false, piece: hung("Socket Outlet", "Double", 0.3), piped: false, drain: None, ports: &[0.0], cable: true, body: 0.0 };
const BOARD: Fit = Fit { hosted: true, outer: false, piece: hung("Distribution Board", "600x800", 1.0), piped: false, drain: None, ports: &[], cable: false, body: 0.0 };
/// Distance along a wall between connectors into it, from either side: wanted, and least where a
/// wall is full; at last only that no cable ends behind a body. The thickest wall this is asked of, m.
const PORTS_APART: [f64; 3] = [0.2, 0.12, 0.0];
const WALL: f64 = 0.45;
/// From the axis of a cable in a wall to what stands against the other side, m.
const BEHIND: f64 = 0.1;
/// From a drain's axis to a beam, m.
const DRAIN_CLEAR: f64 = 0.12;

struct Room {
    level: usize,
    /// Height of its ceiling terminals above the level; None: no room for services overhead.
    drop: Option<f64>,
    area: Area,
    kinds: Vec<RoomKind>,
    air: f64,
    heat: f64,
    cool: f64,
    conditioned: bool,
}

impl Room {
    fn is(&self, of: &[RoomKind]) -> bool {
        self.kinds.iter().any(|k| of.contains(k))
    }
    /// Only shafts and stairs: nothing is placed there.
    fn core(&self) -> bool {
        !self.kinds.is_empty() && self.kinds.iter().all(|k| matches!(k, RoomKind::Stair | RoomKind::Lift))
    }
    fn wet(&self) -> bool {
        self.is(&[RoomKind::Wc, RoomKind::Bath])
    }
    fn hall(&self) -> bool {
        self.is(&[RoomKind::Corridor, RoomKind::Hall, RoomKind::Lobby])
    }
    fn height(&self) -> f64 {
        self.area.height.unwrap_or(3.0)
    }
}

/// A place along a wall of a room: point on the face, along the wall, into the room.
#[derive(Clone, Copy)]
struct Spot {
    p: P,
    u: P,
    n: P,
    wall: Option<(i64, f64, f64, f64)>,
}

/// A component to place and the room it serves.
struct Put {
    spec: DeviceSpec,
    room: Option<usize>,
    role: &'static str,
}

impl Put {
    /// Fed by a circuit of the board of its storey.
    fn powered(&self) -> bool {
        matches!(self.role, "light" | "socket" | "heater")
    }
}

fn add(a: P, u: P, k: f64) -> P {
    (a.0 + u.0 * k, a.1 + u.1 * k)
}

fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Whether the runs of a piece get from its connectors at a spot up to their mains.
fn ways_up(ways: &Ways, l: &Level, area: &Area, s: &Spot, piece: &Piece) -> bool {
    let Some(exits) = ways.exits.get(&(piece.family, piece.ty)) else { return true };
    let stand = match piece.stand {
        Stand::Hung(z) => MepStand { at: (s.p.0, s.p.1, l.z + z), x: s.u, y: s.n },
        Stand::Floor(d) => {
            let c = add(s.p, s.n, d / 2.0 + 0.05);
            MepStand { at: (c.0, c.1, l.z), x: (-s.u.0, -s.u.1), y: (-s.n.0, -s.n.1) }
        }
    };
    exits.iter().all(|e| {
        let main = ways.mains.iter().find(|m| m.0 == e.system).map_or(0.0, |m| m.1);
        // under the structure with the gap of the run itself
        let top = l.soffit - main.max(e.clearance);
        ways.blocks.way_up(e, &stand, (l.z, top), &|q| area.contains(q))
    })
}

fn bounds(points: &[P]) -> (P, P) {
    points.iter().fold(((f64::MAX, f64::MAX), (f64::MIN, f64::MIN)), |(lo, hi), p| {
        ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))
    })
}

/// Whether a point lies in one of the boxes or nearer than `by` to it.
fn covered(boxes: &[(P, P)], p: P, by: f64) -> bool {
    boxes.iter().any(|(a, b)| p.0 > a.0 - by && p.0 < b.0 + by && p.1 > a.1 - by && p.1 < b.1 + by)
}

/// A ceiling piece moved out from under a beam, where its duct or pipe cannot come down to it, to
/// the nearest free place within a metre; the point itself when there is none.
fn beside_beams(a: &Area, l: &Level, p: P, half: f64, clear: f64) -> P {
    let by = half.min(0.15) + 0.1;
    if !covered(&l.beams[1], p, by) {
        return p;
    }
    for k in 1..=10 {
        let d = 0.1 * k as f64;
        for (x, y) in [(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d), (d, d), (-d, d), (d, -d), (-d, -d)] {
            let q = (p.0 + x, p.1 + y);
            let bx = ((q.0 - half, q.1 - half), (q.0 + half, q.1 + half));
            let free = !covered(&l.beams[1], q, by) && l.ceiling.iter().all(|o| apart(&bx, o));
            if free && a.contains(q) && a.clearance(q) + 1e-9 >= clear.min(a.clearance(p)) {
                return q;
            }
        }
    }
    p
}

fn apart(a: &(P, P), b: &(P, P)) -> bool {
    a.1 .0 <= b.0 .0 || a.0 .0 >= b.1 .0 || a.1 .1 <= b.0 .1 || a.0 .1 >= b.1 .1
}

/// Every use a room name tells: "Lift and WC" is both.
fn uses(m: &Model, id: i64, name: &str) -> Vec<RoomKind> {
    let said = super::gen_import::prop(m, "room", id, super::gen_import::ROOM_KIND)
        .and_then(|s| RoomKind::from_key(s.trim()).or_else(|| kinds::of_name(&s)));
    let mut v: Vec<RoomKind> = said.into_iter().collect();
    let low = name.to_lowercase();
    for part in low.split([',', '/', '&', '+']).flat_map(|p| p.split(" and ")) {
        if let Some(k) = kinds::of_name(part).filter(|k| !v.contains(k)) {
            v.push(k);
        }
    }
    v
}

/// What decides whether a piece finds its pipes a way at a place.
#[derive(Default)]
struct Ways {
    blocks: MepBlocks,
    /// The runs that leave the connectors of each family and type.
    exits: HashMap<(&'static str, &'static str), Vec<MepExit>>,
    /// Offset of the mains of each kind under the structure, m.
    mains: Vec<(SystemKind, f64)>,
}

struct Building {
    levels: Vec<Level>,
    rooms: Vec<Room>,
    ways: Ways,
    /// The model has no load of its own for these rooms: areas decide.
    guessed: bool,
}

fn rows<T>(m: &Model, q: &str, level: i64, f: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, PlanError> {
    let mut st = m.sql().prepare(q)?;
    let v = st.query_map([level], f)?.collect::<Result<_, _>>()?;
    Ok(v)
}

/// Height of the ceiling terminals of a room with `clear` metres under its slab and beams.
fn drop_of(clear: f64) -> Option<f64> {
    if clear < assume::CLEAR + assume::VOID {
        return None;
    }
    Some(if clear > assume::TALL { clear - assume::HANG } else { (clear - 0.75).max(2.25).min(clear - 0.3).max(assume::CLEAR) })
}

/// What the mains of a storey at `z` run under, from its rooms (area, free height): the lowest
/// beams of most of it. A few deeper ones are passed in the bays beside them.
fn main_soffit(rooms: &[(f64, f64)], z: f64) -> f64 {
    let all: f64 = rooms.iter().map(|r| r.0).sum();
    let mut by: Vec<(f64, f64)> = rooms.to_vec();
    by.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut under = 0.0;
    for (i, (area, s)) in by.iter().enumerate() {
        under += area;
        let same = by.get(i + 1).is_some_and(|n| n.1 - s < 1e-6);
        if !same && under > 0.3 * all && s - z > assume::CLEAR + 0.4 {
            return *s;
        }
    }
    by.last().map_or(z + 3.0, |r| r.1)
}

fn read(m: &Model) -> Result<Building, PlanError> {
    let mut list = m.level_list()?;
    list.sort_by(|a, b| a.2.total_cmp(&b.2));
    let loads: HashMap<i64, ddc_model::room_loads::RoomLoad> = match m.room_loads(None) {
        Ok((_, l)) => l.into_iter().map(|l| (l.room, l)).collect(),
        Err(_) => HashMap::new(),
    };
    let mut b = Building { levels: vec![], rooms: vec![], ways: Ways::default(), guessed: loads.is_empty() };
    let ports = m.component_ports(None)?;
    for (id, name, z) in list.iter().map(|l| (l.0, l.1.clone(), l.2)) {
        let named = rows(m, "SELECT id, name, number, height FROM room WHERE level=?1 ORDER BY id", id, |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?))
        })?;
        let mut here = vec![];
        for (room, rname, number, h) in &named {
            let Some(q) = m.room_quantities(*room)? else { continue };
            let Some((outer, holes)) = q.rings.split_first() else { continue };
            let load = loads.get(room);
            let kinds = uses(m, *room, rname);
            let label = format!("{number} {rname}").trim().to_string();
            here.push(Room {
                level: b.levels.len(),
                drop: None,
                area: Area { room: Some(*room), name: rname.to_string(), label, outer: outer.clone(), holes: holes.to_vec(), area: q.area, height: (*h > 0.0).then_some(*h) },
                air: load.map_or(0.0, |l| l.oa),
                heat: load.map_or(q.area * 50.0, |l| l.heating()),
                cool: load.map_or(q.area * 60.0, |l| l.cooling()),
                conditioned: load.is_none_or(|l| l.conditioned),
                kinds,
            });
        }
        if named.is_empty() {
            for a in fit::areas(m, id, &[]).unwrap_or_default() {
                here.push(Room {
                    level: b.levels.len(),
                    drop: None,
                    air: 0.0,
                    heat: a.area * 50.0,
                    cool: a.area * 60.0,
                    conditioned: true,
                    kinds: vec![],
                    area: a,
                });
            }
        }
        if here.is_empty() {
            continue;
        }
        let under = m.mep_underside(id)?;
        let rings: Vec<Vec<P>> = here.iter().map(|r| r.area.outer.clone()).collect();
        let low = m.mep_soffits(id, &rings)?;
        for (r, s) in here.iter_mut().zip(&low) {
            r.drop = drop_of(s - z);
        }
        let soffit = main_soffit(&here.iter().map(|r| r.area.area).zip(low).collect::<Vec<_>>(), z);
        let drop = here.iter().filter_map(|r| r.drop).reduce(f64::min).unwrap_or(assume::CLEAR);
        let walls = rows(
            m,
            "SELECT w.id, w.ax, w.ay, w.bx, w.by, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype), 0.2) \
             FROM wall w WHERE w.level=?1 AND COALESCE(w.bulge, 0)=0 ORDER BY w.id",
            id,
            |r| Ok(Wall { id: r.get(0)?, a: (r.get(1)?, r.get(2)?), b: (r.get(3)?, r.get(4)?), half: r.get::<_, f64>(5)? / 2.0 }),
        )?;
        let openings = |kind: &str| {
            let q = format!(
                "SELECT w.ax, w.ay, w.bx, w.by, o.along + o.width / 2, o.width / 2 FROM opening o JOIN wall w ON w.id=o.wall \
                 WHERE o.kind='{kind}' AND w.level=?1 ORDER BY o.id"
            );
            rows(m, &q, id, |r| {
                let (a, b): (P, P) = ((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?));
                let t = r.get::<_, f64>(4)? / dist(a, b).max(1e-6);
                Ok(((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t), r.get::<_, f64>(5)?))
            })
        };
        let (doors, windows) = (openings("door")?, openings("window")?);
        let columns = m.mep_columns_on(id)?;
        let in_wall = ports.iter().filter(|p| p.dir.2.abs() < 0.5 && (0.0..1.6).contains(&(p.at.2 - z)));
        let bends = in_wall.clone().filter(|p| p.system == Some(SystemKind::Power));
        let bends = bends.map(|p| {
            let n = (-p.dir.0, -p.dir.1);
            Building::bend(&Spot { p: (p.at.0, p.at.1), u: (n.1, -n.0), n, wall: None }, 0.0)
        });
        let bends = bends.collect();
        let in_wall = in_wall.map(|p| ((p.at.0, p.at.1), p.system == Some(SystemKind::Power))).collect();
        b.levels.push(Level {
            id,
            name,
            z,
            under,
            soffit,
            drop,
            walls,
            doors,
            windows,
            floor: [columns.clone(), fit::occupied(m, id, false)].concat(),
            ceiling: [columns, fit::occupied(m, id, true)].concat(),
            beams: m.mep_beams_at(id)?,
            in_wall,
            bends,
        });
        b.rooms.extend(here);
    }
    if b.rooms.is_empty() {
        return Err(PlanError("the building has no closed rooms to serve: place walls and rooms first".into()));
    }
    Ok(b)
}

impl Building {
    /// Spots every 0.2 m along the walls of a room.
    fn spots(&self, r: &Room) -> Vec<Spot> {
        let l = &self.levels[r.level];
        let ring = r.area.ccw();
        let mut out = vec![];
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let len = dist(a, b);
            if len < 0.3 {
                continue;
            }
            let u = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            let n = (-u.1, u.0);
            let mut s = 0.1;
            while s < len {
                let p = add(a, u, s);
                let wall = l
                    .walls
                    .iter()
                    .map(|w| (w, super::advice::on_wall(p, w.a, w.b)))
                    .filter(|(w, at)| {
                        let wl = dist(w.a, w.b).max(1e-6);
                        let along = ((w.b.0 - w.a.0) * u.0 + (w.b.1 - w.a.1) * u.1).abs() / wl;
                        at.2 <= w.half + 0.12 && along > 0.99
                    })
                    .min_by(|x, y| x.1 .2.total_cmp(&y.1 .2))
                    .map(|(w, (along, _, _))| {
                        // the room is on the side its inward normal points to
                        let left = (w.b.0 - w.a.0) * n.1 - (w.b.1 - w.a.1) * n.0 > 0.0;
                        let (side, turn) = if left { (1.0, 0.0) } else { (-1.0, std::f64::consts::PI) };
                        (w.id, along, side * w.half, turn)
                    });
                out.push(Spot { p, u, n, wall });
                s += 0.2;
            }
        }
        out
    }

    /// The box of something `w` wide and `d` deep at a spot, when it is free there.
    fn free(&self, r: &Room, s: &Spot, w: f64, d: f64) -> Option<(P, P)> {
        let l = &self.levels[r.level];
        let c = [(-0.5, 0.03), (0.5, 0.03), (-0.5, 1.0), (0.5, 1.0)]
            .map(|(x, y)| add(add(s.p, s.u, x * w), s.n, y * d));
        let bx = bounds(&c);
        let ok = c.iter().all(|p| r.area.contains(*p))
            && l.floor.iter().all(|o| apart(&bx, o))
            && l.doors.iter().all(|(q, h)| dist(s.p, *q) > w / 2.0 + h + 0.3);
        ok.then_some(bx)
    }

    /// The place the bend of a cable takes behind the wall of a spot.
    fn bend(s: &Spot, k: f64) -> (P, P) {
        let c = add(s.p, s.u, k);
        let q = [(-BEHIND, -0.06), (BEHIND, -0.06), (-BEHIND, -0.3), (BEHIND, -0.3)];
        bounds(&q.map(|(x, y)| add(add(c, s.u, x), s.n, y)))
    }

    /// Whether a body leaves the cables that come through a wall their bend, on the wall itself or
    /// on the one it meets in a corner.
    fn leaves_bends(l: &Level, fit: &Fit, bx: &(P, P)) -> bool {
        fit.body <= 0.0 || l.bends.iter().all(|o| apart(bx, o))
    }

    /// Whether the pipes of a piece at a spot find their way in the wall and through the floor.
    fn suits(l: &Level, s: &Spot, fit: &Fit, gap: f64) -> bool {
        let dot = |a: P, b: P| a.0 * b.0 + a.1 * b.1;
        let ports = fit.ports.iter().all(|k| {
            let c = add(s.p, s.u, *k);
            l.in_wall.iter().all(|o| {
                let v = (o.0 .0 - c.0, o.0 .1 - c.1);
                dot(v, s.u).abs() >= gap || dot(v, s.n).abs() >= WALL
            })
        });
        // a cable and a body on the two sides of a thin wall are not opposite each other
        let behind = |k: &f64| {
            let bx = Self::bend(s, *k);
            l.floor.iter().all(|o| apart(&bx, o))
        };
        let clear = l.in_wall.iter().filter(|o| o.1 && fit.body > 0.0).all(|o| {
            let v = (o.0 .0 - s.p.0, o.0 .1 - s.p.1);
            dot(v, s.u).abs() >= fit.body + BEHIND || dot(v, s.n).abs() >= WALL
        }) && (!fit.cable || fit.ports.iter().all(behind));
        ports && clear && fit.drain.is_none_or(|k| !covered(&l.beams[0], add(s.p, s.n, k), DRAIN_CLEAR))
    }

    /// Up to `n` free spots spread evenly along the walls, or nearest to `near`, where the runs of
    /// the piece find their way up; the taken places are marked. Where no place suits the wall as
    /// well, any free one is taken: what cannot be joined there is named.
    fn spread(&mut self, ri: usize, n: usize, (w, d): (f64, f64), fit: &Fit, near: &[P]) -> Vec<Spot> {
        let r = &self.rooms[ri];
        let mut all = self.spots(r);
        if fit.hosted {
            all.retain(|s| s.wall.is_some());
        }
        if fit.outer {
            let inside = |q: P| self.rooms.iter().any(|o| o.level == r.level && o.area.contains(q));
            all.retain(|s| !inside(add(s.p, s.n, -0.6)));
        }
        let l = &self.levels[r.level];
        let up = |s: &Spot| fit.piece.as_ref().is_none_or(|p| ways_up(&self.ways, l, &r.area, s, p));
        let mut way: Vec<bool> = all.iter().map(up).collect();
        if fit.piped {
            all.retain(up);
            way.retain(|w| *w);
        }
        let li = r.level;
        let mut out: Vec<Spot> = vec![];
        let total = all.len().max(1);
        for k in 0..n {
            let mut order: Vec<usize> = (0..all.len()).collect();
            match near.get(k) {
                Some(q) => order.sort_by(|a, b| dist(all[*a].p, *q).total_cmp(&dist(all[*b].p, *q))),
                None => {
                    let at = (2 * k + 1) * total / (2 * n);
                    order.sort_by_key(|i| {
                        let d = i.abs_diff(at);
                        d.min(total - d)
                    });
                }
            }
            let r = &self.rooms[ri];
            let l = &self.levels[li];
            // a fixture is wanted even where its pipes find no way: that is named
            let hit = [true, false].into_iter().find_map(|w0| {
                let on = order.iter().filter(|i| way[**i] == w0);
                let open: Vec<(Spot, (P, P))> = on.filter_map(|i| self.free(r, &all[*i], w, d).map(|b| (all[*i], b))).collect();
                PORTS_APART.iter().find_map(|k| open.iter().find(|(s, b)| Self::suits(l, s, fit, *k) && Self::leaves_bends(l, fit, b))).or(open.first()).copied()
            });
            let Some((s, bx)) = hit else { break };
            self.levels[li].floor.push(bx);
            self.levels[li].in_wall.extend(fit.ports.iter().map(|k| (add(s.p, s.u, *k), fit.cable)));
            if fit.cable {
                self.levels[li].bends.extend(fit.ports.iter().map(|k| Self::bend(&s, *k)));
            }
            out.push(s);
        }
        out
    }

    /// Ceiling points of a room, one per `per` m2, clear of what hangs there already.
    fn ceiling(&mut self, ri: usize, n: usize, half: f64) -> Vec<P> {
        let r = &self.rooms[ri];
        let n = n.max(1);
        let mut step = (r.area.area / n as f64).sqrt().max(0.8);
        let clear = (half + 0.1).max(0.4);
        let mut pts = fit::grid(&r.area, step, clear);
        for _ in 0..8 {
            if pts.len() >= n {
                break;
            }
            step *= 0.92;
            pts = fit::grid(&r.area, step, clear);
        }
        let l = &mut self.levels[r.level];
        pts.iter()
            .map(|p| {
                let q = fit::clear_of(&r.area, &l.ceiling, *p, half, step.max(2.0), clear);
                let q = beside_beams(&r.area, l, q, half, clear);
                l.ceiling.push(((q.0 - half, q.1 - half), (q.0 + half, q.1 + half)));
                q
            })
            .collect()
    }

    fn device(&self, level: usize, family: &str, ty: &str, at: P, z: f64) -> DeviceSpec {
        let mut place = CompSpec::at(self.levels[level].id, 0, at.0, at.1);
        place.at.2 = z;
        DeviceSpec { family: family.into(), ty: ty.into(), place, system: None, flow: None }
    }

    /// A family hung on the wall of a spot.
    fn on_wall(&self, level: usize, family: &str, ty: &str, s: &Spot, z: f64) -> Option<DeviceSpec> {
        let (id, along, side, turn) = s.wall?;
        let mut d = self.device(level, family, ty, (along, side), z);
        d.place.host = CompHost::Wall(id);
        d.place.rotation = turn;
        Some(d)
    }

    /// A floor unit with its back to the wall of a spot.
    fn on_floor(&self, level: usize, family: &str, ty: &str, s: &Spot, depth: f64) -> DeviceSpec {
        let mut d = self.device(level, family, ty, add(s.p, s.n, depth / 2.0 + 0.05), 0.0);
        // local +y points at the wall, the front of the unit into the room
        d.place.rotation = (-s.u.1).atan2(-s.u.0);
        d
    }
}

/// One system to route: what it serves on every level, its source, its riser.
struct Net {
    group: &'static str,
    name: String,
    /// The rooms it serves; None: all.
    rooms: Option<HashSet<usize>>,
    kind: SystemKind,
    source: Option<(i64, String)>,
    riser: Option<P>,
    half: f64,
    /// Offset of the main's axis under the structure, m.
    depth: f64,
    to: Vec<(i64, String)>,
    heads: Option<usize>,
}

impl Net {
    fn new(group: &'static str, name: &str, kind: SystemKind, half: f64, depth: f64) -> Self {
        Net { group, name: name.to_string(), rooms: None, kind, source: None, riser: None, half, depth, to: vec![], heads: None }
    }
}

/// Half size of a duct riser for a flow, m.
fn radius(q_m3h: f64) -> f64 {
    ((q_m3h / 3600.0 / 5.0 / std::f64::consts::PI).sqrt() * 1.12).clamp(0.08, 0.5)
}

/// What each system got, by name, and why ends were refused.
type Got = BTreeMap<String, (RouteMetrics, Vec<String>)>;

/// Why the end `i` of the open ones stayed open.
fn why_words(m: &RouteMetrics, i: usize) -> &'static str {
    use ddc_geom::mep::route3d::Why;
    match m.why[i] {
        Why::CutOff => match m.shut.get(i) {
            Some(s) if s.structure >= s.others.max(s.tree) => "closed in by walls, slabs or beams",
            Some(s) if s.others >= s.tree => "closed in by other services",
            Some(_) => "closed in by its own runs",
            None => "closed in",
        },
        Why::NoTee => "no straight long enough for a tee",
        Why::NoRoom => "no run with room for its load",
        Why::Turns => "no room for the turns it needs",
        Why::Limit => "the search gave up",
        // nothing of the net was built: the way out of its plant connection is closed
        Why::Main if m.runs == 0 => "its plant connection is closed in",
        Why::Main => "its main found no way",
    }
}

/// Why the ends the router reached no way to stayed open, counted: what to change is read off it
/// (a wall or slab in the way, other services, the search) instead of guessed.
fn open_why(m: &RouteMetrics) -> Option<J> {
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for i in 0..m.why.len() {
        let what = why_words(m, i);
        *by.entry(what).or_default() += 1;
    }
    (!by.is_empty()).then(|| json!(by))
}

fn metrics(into: &mut RouteMetrics, m: &RouteMetrics) {
    into.runs += m.runs;
    into.length += m.length;
    into.elbows += m.elbows;
    into.tees += m.tees;
    into.sleeves += m.sleeves;
    into.holes += m.holes;
    into.clashes += m.clashes;
    into.failed.extend(m.failed.iter().cloned());
    into.bad_cuts.extend(m.bad_cuts.iter().cloned());
    into.why.extend(m.why.iter().copied());
    into.shut.extend(m.shut.iter().copied());
    into.min_slope = match (into.min_slope, m.min_slope) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
}

/// The same request for some of its targets, along the lines of `variant`.
fn part_of(r: &NetReq, to: Vec<(i64, String)>, variant: usize) -> NetReq {
    let mut p = r.clone();
    p.to = to;
    p.variant = variant;
    p
}

fn step(build: MepBuild) -> ModelStep {
    ModelStep::Mep { build: Box::new(build), expect: vec![] }
}

thread_local! {
    /// Reporter of the running call: the system being laid and its ends done of all.
    static LIVE: std::cell::RefCell<Option<Arc<crate::jobs::Progress>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `body` with `p` hearing the system and the count of ends.
fn with_live<T>(p: Option<Arc<crate::jobs::Progress>>, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<crate::jobs::Progress>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let old = self.0.take();
            LIVE.with(|c| *c.borrow_mut() = old);
        }
    }
    let _restore = Restore(LIVE.with(|c| c.replace(p)));
    body()
}

/// One system of the layout: the card names it and counts its ends on from `done` of `total`.
fn phase<T>(kind: SystemKind, (done, own, total): (usize, usize, usize), body: impl FnOnce() -> T) -> T {
    let live = LIVE.with(|c| c.borrow().clone());
    let Some(p) = live else { return body() };
    p.set_detail(&format!("layout_services|mep.kind.{}", kind.name()));
    p.set_total(total as u64);
    p.set(done as u64);
    let n = std::cell::Cell::new(0);
    let tick = move || {
        // an end tried again is one end
        n.set((n.get() + 1).min(own));
        p.set((done + n.get()) as u64);
    };
    ddc_geom::mep::route3d::with_ticks(Box::new(tick), body)
}

fn stopped() -> Result<(), PlanError> {
    ddc_geom::cancel::check().map_err(|_| ddc_model::Error::Cancelled.into())
}

/// Component ids by connector, neighbours as a range: every end is named however many there are.
fn named(ends: &BTreeSet<(i64, String)>) -> J {
    let mut by: BTreeMap<&str, Vec<(i64, i64)>> = BTreeMap::new();
    for (c, n) in ends {
        let v = by.entry(n).or_default();
        match v.last_mut() {
            Some(l) if l.1 + 1 == *c => l.1 = *c,
            _ => v.push((*c, *c)),
        }
    }
    let text = |(a, b): (i64, i64)| if a == b { a.to_string() } else { format!("{a}-{b}") };
    json!(by.into_iter().map(|(n, v)| (n, v.into_iter().map(text).collect::<Vec<_>>())).collect::<BTreeMap<_, _>>())
}

/// Between two heights at which services pass each other, m.
const HOP: f64 = 0.15;

/// Plans made for one system at most, the parts of a refused one included.
const TRIES: usize = 24;

fn tracing() -> bool {
    std::env::var_os("DDC_LAYOUT_TRACE").is_some()
}

/// Seconds per system on stderr when `DDC_LAYOUT_TRACE` is set.
fn trace(what: &str, since: web_time::Instant) {
    if tracing() {
        eprintln!("layout {what}: {:.1} s", since.elapsed().as_secs_f64());
        split(what);
    }
}

/// The ends a search left open and why, on stderr.
fn lost(system: &str, level: i64, m: &RouteMetrics) {
    for (((comp, port), why), s) in m.failed.iter().zip(&m.why).zip(&m.shut) {
        let by = format!("places {} structure {} others {} tree {} kept {}", s.places, s.structure, s.others, s.tree, s.kept);
        eprintln!("MEP-LOST {system} level {level} {why:?} comp:{comp}/{port} {by} at {:.2?} by {:?} next {:.2?}", s.at, s.by, s.run);
    }
}

/// What the phases since the last call took: seconds and calls; a phase holds those inside it.
fn split(what: &str) {
    let spans: Vec<String> = ddc_model::perf::take()
        .iter()
        .filter(|p| p.ms >= 20.0)
        .map(|p| format!("{} {:.2}/{}", p.name, p.ms / 1e3, p.calls))
        .collect();
    eprintln!("MEP-SPLIT {what}: {}", spans.join(", "));
}

struct Run<'a, 'b, 'c> {
    cx: &'a mut CompileCx<'b>,
    out: &'c mut Vec<ModelStep>,
    b: Building,
    rep: Report,
    asked: Vec<String>,
    spec: Spec,
    /// Ends reported as not connected.
    open: BTreeSet<(i64, String)>,
    /// Why the router left an end open.
    reasons: BTreeMap<(i64, String), &'static str>,
    end: End,
    /// Where the steps of this layout start in `out`.
    from: usize,
}

/// When the routing of a layout ends; what is laid by then stays.
#[derive(Clone, Copy, Debug)]
pub enum End {
    /// Only the person ends it.
    Never,
    At(web_time::Instant),
    /// After so many plans.
    After(usize),
}

/// Why ends stay open once the routing time of a call is over.
const LATE: &str = "the time of one call was over before their turn: join them with route_mep, supply_fixtures or power_devices";

impl Run<'_, '_, '_> {
    fn late(&self) -> bool {
        match self.end {
            End::Never => false,
            End::At(t) => web_time::Instant::now() >= t,
            End::After(plans) => plans == 0,
        }
    }

    /// `plan` up to the end of the routing, which stops it alone; None: it was not finished.
    /// The first plan of `parts` that can go one by one gets half of the time, so that a building
    /// too large for one plan still has some of them laid.
    fn in_time<T>(&mut self, parts: usize, plan: impl FnOnce(&Model) -> Result<T, ddc_model::Error>) -> Result<Option<T>, PlanError> {
        if self.late() {
            return Ok(None);
        }
        let none_yet = !self.out[self.from..].iter().any(|s| matches!(s, ModelStep::Mep { .. }));
        let model = &self.cx.ed.model;
        let at = match &mut self.end {
            End::Never => return Ok(Some(plan(model)?)),
            End::After(plans) => {
                *plans -= 1;
                return Ok(Some(plan(model)?));
            }
            End::At(t) => *t,
        };
        let now = web_time::Instant::now();
        let at = if parts > 1 && none_yet { now + at.saturating_duration_since(now) / 2 } else { at };
        let tok = ddc_geom::cancel::current().unwrap_or_default().part(at);
        let done = ddc_geom::cancel::scope(&tok, || plan(model));
        stopped()?;
        // a plan that met the end may have given up ends it could reach
        if tok.heard() {
            return Ok(None);
        }
        Ok(Some(done?))
    }

    fn wants(&self, group: &str) -> bool {
        self.asked.iter().any(|s| s == group)
    }

    fn place(&mut self, puts: &[Put]) -> Result<Vec<i64>, PlanError> {
        if puts.is_empty() {
            return Ok(vec![]);
        }
        let mut specs: Vec<DeviceSpec> = puts.iter().map(|p| p.spec.clone()).collect();
        let mut hosts = super::mep_tools::Hosts::default();
        // a level with ceilings of its own: terminals sit in them
        for s in &mut specs {
            let above = s.place.at.2 > 1.8 && s.place.host == CompHost::None;
            let at = (s.place.at.0, s.place.at.1);
            let table = if above { "ceiling" } else { "slab" };
            if s.place.host == CompHost::None {
                if let Some(id) = hosts.under(&self.cx.ed.model, table, s.place.level, at) {
                    s.place.host = if above { CompHost::Ceiling(id) } else { CompHost::Floor(id) };
                    s.place.at.2 = 0.0;
                }
            }
        }
        let ids = push(self.cx, self.out, ModelStep::Devices { specs, expect: vec![] })?;
        for id in &ids {
            self.cx.declared.insert(("comp".to_string(), *id));
        }
        Ok(ids)
    }

    /// The requests of a net, lowest level first.
    fn requests(&self, n: &Net) -> Result<Vec<NetReq>, PlanError> {
        let m = &self.cx.ed.model;
        let mut all = n.to.clone();
        all.extend(n.source.clone());
        let at: HashMap<i64, i64> = {
            let mut st = m.sql().prepare("SELECT id, level FROM comp")?;
            let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            v
        };
        let level = |t: &(i64, String)| at.get(&t.0).copied();
        let (mut sum, mut peak) = (0.0, 0.0f64);
        for t in &n.to {
            let q = m.mep_port_flow(t.0, &t.1)?;
            sum += q;
            peak = peak.max(q);
        }
        let used: Vec<&Level> = self.b.levels.iter().filter(|l| all.iter().any(|t| level(t) == Some(l.id))).collect();
        let mut out = vec![];
        for (i, l) in used.iter().enumerate() {
            let mine = |t: &&(i64, String)| at.get(&t.0) == Some(&l.id);
            let single = used.len() == 1 && n.source.is_some();
            let from = match (&n.source, n.riser, single) {
                (Some((comp, connector)), _, true) => RouteFrom::Port { comp: *comp, connector: connector.clone() },
                (_, Some((x, y)), _) => RouteFrom::Riser { x, y },
                _ => continue,
            };
            let mut r = NetReq::new(&n.name, n.kind, l.id, from);
            r.to = if single { n.to.iter().filter(mine).cloned().collect() } else { all.iter().filter(mine).cloned().collect() };
            if r.to.is_empty() {
                continue;
            }
            r.slope = assume::FALL;
            // mains keep their height under the beams; where two meet, one passes at another of
            // the heights between the slab and the terminals
            // in a tall room the extract main passes under the supply main, not beside it
            let under = if n.kind == SystemKind::ReturnAir && l.soffit - l.z > assume::TALL { 3.0 * n.half + 0.12 } else { 0.0 };
            let layer = l.soffit - n.depth - under;
            let floor = l.z + l.drop;
            let planes = (((l.under - 0.12 - floor - 0.1) / HOP).floor().max(0.0) as usize).min(7);
            r.part = Some(LayoutPart {
                layer,
                hops: (0..=planes).map(|i| l.under - 0.12 - HOP * i as f64).filter(|z| (z - layer).abs() > 0.08).collect(),
                ceiling: l.under,
                soffit: l.soffit,
                corridors: self.b.rooms.iter().filter(|r| self.b.levels[r.level].id == l.id && r.hall()).map(|r| r.area.outer.clone()).collect(),
                riser: (sum, peak, n.to.len()),
                lowest: i == 0,
                heads: n.heads,
                later: vec![],
            });
            out.push(r);
        }
        Ok(out)
    }

    /// Plans and builds requests; a network the model refuses is tried storey by storey, then in
    /// halves of its targets, so one bad end costs itself alone.
    fn build(&mut self, reqs: Vec<NetReq>, keep: &[(String, i64, P, f64)], got: &mut Got) -> Result<(), PlanError> {
        let mut todo = vec![reqs];
        let mut tries = 0;
        while let Some(mut reqs) = todo.pop() {
            stopped()?;
            tries += 1;
            if tries > TRIES {
                // the rest would take minutes for a few ends: they are named instead
                for r in reqs {
                    got.entry(r.name).or_default().0.failed.extend(r.to);
                }
                continue;
            }
            for r in &mut reqs {
                self.go_on(r)?;
            }
            let planning = ddc_model::perf::span("layout.plan");
            let planned = self.in_time(reqs.len(), |m| m.mep_plan_layout(&reqs, keep))?;
            drop(planning);
            let Some((b, notes)) = planned else {
                if reqs.len() > 1 && !self.late() {
                    todo.extend(reqs.into_iter().rev().map(|r| vec![r]));
                    continue;
                }
                for r in reqs {
                    let (sum, why) = got.entry(r.name).or_default();
                    sum.failed.extend(r.to);
                    if !why.iter().any(|w| w == LATE) {
                        why.push(LATE.to_string());
                    }
                }
                continue;
            };
            let writing = ddc_model::perf::span("layout.write");
            let done = if b.runs.is_empty() { Ok(vec![]) } else { push(self.cx, self.out, step(b)) };
            drop(writing);
            stopped()?;
            let Err(no) = done else {
                self.declare();
                for (r, n) in reqs.iter().zip(notes) {
                    if tracing() {
                        let at = r.part.as_ref().map(|p| (p.layer, p.ceiling));
                        let how = n.as_ref().map(|m| (m.runs, m.failed.len())).map_err(|e| e.to_string());
                        let cost = n.as_ref().map_or((0, 0), |m| m.tried);
                        if let Ok(m) = &n {
                            lost(r.name.as_str(), r.level, m);
                        }
                        eprintln!("  {} level {} try {} of {} ends, layer and ceiling {at:.2?}: runs, missed {how:?}, places and searches given up {cost:?}", r.name, r.level, r.variant, r.to.len());
                    }
                    match n {
                        Ok(mut m) => {
                            // a drain no route reached is tried once more along other lines; the
                            // others had their second turn in the search
                            if r.kind == SystemKind::Sanitary && r.variant == 0 && !m.failed.is_empty() {
                                todo.push(vec![part_of(r, std::mem::take(&mut m.failed), r.variant + 1)]);
                            }
                            metrics(&mut got.entry(r.name.clone()).or_default().0, &m);
                        }
                        Err(e) => self.retry(r, &PlanError::from(e).0, &mut todo, got),
                    }
                }
                continue;
            };
            if reqs.len() > 1 {
                if tracing() {
                    eprintln!("  {}: refused as a whole: {}", reqs[0].name, no.0);
                }
                todo.extend(reqs.into_iter().rev().map(|r| vec![r]));
                continue;
            }
            self.retry(&reqs[0], &no.0, &mut todo, got);
        }
        Ok(())
    }

    /// A plant connector a first part of the net already took: the next part starts at the
    /// longest run of that system.
    fn go_on(&self, r: &mut NetReq) -> Result<(), PlanError> {
        let RouteFrom::Port { comp, connector } = &r.from else { return Ok(()) };
        let m = &self.cx.ed.model;
        let Some(sys) = m.mep_systems()?.into_iter().find(|s| s.name == r.name) else { return Ok(()) };
        let net = m.mep_network(Some(sys.id))?;
        let taken = |n: &ddc_model::MepNode| {
            !n.arms.is_empty() && n.port.as_ref().is_some_and(|p| p.0 == *comp && p.1 == *connector)
        };
        if !net.nodes.iter().any(taken) {
            return Ok(());
        }
        let mut best = (0.0, None);
        for (run, _, _) in &net.edges {
            let p = m.mep_run(*run)?.points;
            let l = p.windows(2).map(|w| dist((w[0].0, w[0].1), (w[1].0, w[1].1))).fold(0.0, f64::max);
            if l > best.0 {
                best = (l, Some(*run));
            }
        }
        if let Some(run) = best.1 {
            r.from = RouteFrom::Run(run);
        }
        Ok(())
    }

    fn retry(&self, r: &NetReq, e: &str, todo: &mut Vec<Vec<NetReq>>, got: &mut Got) {
        if r.variant == 0 && r.to.len() == 1 {
            todo.push(vec![part_of(r, r.to.clone(), r.variant + 1)]);
        } else if r.to.len() > 1 {
            let (a, b) = r.to.split_at(r.to.len() / 2);
            todo.push(vec![part_of(r, b.to_vec(), r.variant)]);
            todo.push(vec![part_of(r, a.to_vec(), r.variant)]);
        } else {
            let (sum, why) = got.entry(r.name.clone()).or_default();
            sum.failed.extend(r.to.iter().cloned());
            if !why.iter().any(|w| w == e) {
                why.push(e.to_string());
            }
        }
    }

    fn declare(&mut self) {
        if let Some(ModelStep::Mep { expect, .. }) = self.out.last() {
            for (t, id) in expect {
                self.cx.declared.insert((t.to_string(), *id));
            }
        }
    }

    fn note(&mut self, n: &Net, m: &RouteMetrics, why: &[String]) {
        let failed: HashSet<&(i64, String)> = m.failed.iter().collect();
        let all: Vec<&(i64, String)> = n.to.iter().chain(&n.source).collect();
        let got = all.iter().filter(|t| !failed.contains(**t)).count();
        let mut o = json!({
            "system": n.name, "kind": n.kind.name(), "connected": format!("{got} of {}", all.len()),
            "runs": m.runs, "length_m": m.length.round(), "fittings": m.elbows + m.tees,
        });
        if n.kind == SystemKind::Power {
            let fill = self.cx.ed.model.mep_cable_fill().unwrap_or_default();
            let most = fill.runs.iter().map(|f| f.fill).fold(0.0, f64::max);
            o["fullest_conduit_or_tray_pct"] = json!((most * 100.0).round());
            if !fill.no_feeder.is_empty() {
                let named = fill.no_feeder.iter().map(|(b, why)| json!({"board": b, "why": why}));
                o["boards_without_feeder"] = named.collect();
            }
        }
        if m.sleeves + m.holes > 0 {
            o["sleeves_holes"] = json!(m.sleeves + m.holes);
        }
        if let Some(s) = m.min_slope {
            o["min_fall_pct"] = json!((s * 100.0).round() / 100.0);
        }
        for (i, end) in m.failed.iter().enumerate().take(m.why.len()) {
            self.reasons.insert(end.clone(), why_words(m, i));
        }
        if !m.failed.is_empty() {
            let ends: BTreeSet<(i64, String)> = m.failed.iter().cloned().collect();
            self.rep.open.insert(n.name.to_string(), named(&ends));
            self.open.extend(ends);
            if !why.is_empty() {
                o["why"] = json!(why.iter().take(2).collect::<Vec<_>>());
            }
            if let Some(w) = open_why(m) {
                o["open_why"] = w;
            }
        }
        self.rep.systems.push(o);
    }
}

mod air;
mod kept;
mod lay;
pub use kept::{compile, is_out_of_date, layout_of, without_layouts, Layout, OUT_OF_DATE};
pub use lay::layout_services;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every system word has names of its own on the card: a new one must not pass as power.
    #[test]
    fn every_system_left_out_has_its_own_names() {
        let of = |s: &str| Report { left: vec![s.to_string()], ..Report::default() }.left_kinds();
        let power: Vec<&str> = SYSTEMS.into_iter().filter(|s| of(s).contains(&SystemKind::Power)).collect();
        assert_eq!(power, ["power"]);
        assert!(SYSTEMS.iter().all(|s| !of(s).is_empty()));
    }

    /// Ends left open say why, and what closed them in, after the parts of a net are summed.
    #[test]
    fn open_ends_carry_their_reason_through_the_sum() {
        use ddc_geom::mep::route3d::{Shut, Why};
        let walled = Shut { structure: 5, others: 1, ..Shut::default() };
        let crowded = Shut { structure: 0, others: 4, ..Shut::default() };
        let part = RouteMetrics {
            failed: vec![(1, "Supply".into()), (2, "Supply".into()), (3, "Supply".into())],
            why: vec![Why::CutOff, Why::CutOff, Why::Limit],
            shut: vec![walled, crowded, Shut::default()],
            ..RouteMetrics::default()
        };
        let mut sum = RouteMetrics::default();
        metrics(&mut sum, &part);
        assert_eq!(named(&sum.failed.iter().cloned().collect()), json!({"Supply": ["1-3"]}), "every lost end is named");
        let w = open_why(&sum).expect("reasons");
        assert_eq!(w["closed in by walls, slabs or beams"], 1, "{w}");
        assert_eq!(w["closed in by other services"], 1, "{w}");
        assert_eq!(w["the search gave up"], 1, "{w}");
        assert_eq!(open_why(&RouteMetrics::default()), None);
        let shut = RouteMetrics { why: vec![Why::Main; 2], ..RouteMetrics::default() };
        assert_eq!(open_why(&shut).unwrap()["its plant connection is closed in"], 2);
    }

    /// One deep beam lowers its own room, not the storey; a room too low for services is told.
    #[test]
    fn a_deep_beam_lowers_its_own_room_only() {
        let beamed = drop_of(2.7 - 0.0).unwrap();
        assert!(beamed >= assume::CLEAR && beamed < 2.7, "{beamed}");
        assert!((drop_of(2.4).unwrap() - 2.1).abs() < 1e-9, "never under the clear height");
        assert_eq!(drop_of(2.2), None);
        // under the beams of a hall a main finds room above its grilles
        assert!(drop_of(7.75).unwrap() <= 7.75 - 1.5, "{:?}", drop_of(7.75));
        let rooms = [(40.0, 3.4), (40.0, 3.4), (15.0, 2.6)];
        assert_eq!(main_soffit(&rooms, 0.0), 3.4);
        // beams over most of the storey: the mains go under them
        assert_eq!(main_soffit(&[(40.0, 3.0), (40.0, 3.0), (15.0, 3.4)], 0.0), 3.0);
        assert_eq!(main_soffit(&[(40.0, 2.4), (10.0, 2.6)], 0.0), 2.6);
    }

    fn bare() -> Level {
        Level {
            id: 1,
            name: "L1".into(),
            z: 0.0,
            under: 3.0,
            soffit: 2.6,
            drop: 2.3,
            walls: vec![],
            doors: vec![],
            windows: vec![],
            floor: vec![],
            ceiling: vec![],
            beams: [vec![], vec![]],
            in_wall: vec![],
            bends: vec![],
        }
    }

    /// Pieces on both sides of a partition do not want the same place in it, and a drain does not
    /// go down into a beam.
    #[test]
    fn pipes_in_a_wall_and_drains_under_it_find_room() {
        let mut l = bare();
        let at = |x: f64| Spot { p: (x, 5.05), u: (1.0, 0.0), n: (0.0, 1.0), wall: None };
        // a socket on the far side of the 0.1 m wall
        l.in_wall.push(((4.0, 4.95), true));
        let suits = |l: &Level, s: Spot, f: &Fit| Building::suits(l, &s, f, PORTS_APART[0]);
        assert!(!suits(&l, at(4.1), &SOCKET) && suits(&l, at(4.24), &SOCKET));
        assert!(!suits(&l, at(4.5), &RADIATOR), "its left pipe meets the socket's cable");
        // a wall far away is another wall
        l.in_wall = vec![((4.0, 3.0), true)];
        assert!(suits(&l, at(4.0), &SOCKET));
        l.beams[0] = vec![((3.0, 4.85), (9.0, 5.15))];
        assert!(!suits(&l, at(5.0), &WC), "over the edge of the beam under the wall");
        assert!(suits(&l, at(5.0), &BASIN) && suits(&l, at(2.0), &WC));
    }

    /// The bend of a cable comes out of a thin wall: a radiator behind it leaves no room for it.
    #[test]
    fn a_socket_and_a_radiator_are_not_back_to_back() {
        let suits = |l: &Level, x: f64, f: &Fit| {
            Building::suits(l, &Spot { p: (x, 5.05), u: (1.0, 0.0), n: (0.0, 1.0), wall: None }, f, PORTS_APART[0])
        };
        let mut l = bare();
        l.floor = vec![((3.5, 4.75), (4.5, 4.92))];
        assert!(!suits(&l, 4.2, &SOCKET) && suits(&l, 4.65, &SOCKET));
        assert!(suits(&l, 4.2, &BASIN), "its pipes bend inside the wall");
        l.floor.clear();
        l.in_wall = vec![((4.0, 4.95), true)];
        assert!(!suits(&l, 4.2, &RADIATOR) && suits(&l, 4.7, &RADIATOR));
        // its own pipes are not a cable
        l.in_wall = vec![((4.0, 4.95), false)];
        assert!(suits(&l, 4.2, &RADIATOR));
    }

    /// A radiator in the corner behind a socket: they stand on two walls, the bend still meets it.
    #[test]
    fn a_radiator_in_a_corner_leaves_the_bend_of_a_socket() {
        let mut l = bare();
        let socket = Spot { p: (19.95, 7.75), u: (0.0, 1.0), n: (-1.0, 0.0), wall: None };
        l.bends.push(Building::bend(&socket, 0.0));
        let on = |x: f64| ((x - 0.5, 7.75), (x + 0.5, 7.94));
        assert!(!Building::leaves_bends(&l, &RADIATOR, &on(20.65)) && Building::leaves_bends(&l, &RADIATOR, &on(20.85)));
        assert!(Building::leaves_bends(&l, &BASIN, &on(20.65)), "only a body close to the wall shuts it");
    }

    /// The pipe of a water entry goes up beside the window at the end of a corridor.
    #[test]
    fn pipes_rise_beside_a_window() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        let wall = ddc_model::WallSpec { a: (42.0, 0.0), b: (42.0, 20.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&wall).unwrap();
        let win = ddc_model::OpeningSpec { along: 8.9, width: 1.2, sill: 0.9, height: 1.5, kind: "window".into() };
        m.add_opening(wall, &win).unwrap();
        let entry = hung("Water Entry", "Metered", 0.9).unwrap();
        let radiator = RADIATOR.piece.unwrap();
        let exits = [entry, radiator].map(|p| ((p.family, p.ty), m.mep_exits(p.family, p.ty, 0.0).unwrap()));
        let ways = Ways { blocks: m.mep_blocks().unwrap(), exits: exits.into(), mains: vec![] };
        let outer = vec![(34.0, 0.1), (41.9, 0.1), (41.9, 19.9), (34.0, 19.9)];
        let a = Area { room: None, name: String::new(), label: "R".into(), outer, holes: vec![], area: 156.0, height: None };
        let up = |y: f64, p: &Piece| {
            ways_up(&ways, &bare(), &a, &Spot { p: (41.9, y), u: (0.0, 1.0), n: (-1.0, 0.0), wall: None }, p)
        };
        assert!(!up(9.55, &entry) && up(10.5, &entry));
        assert!(!up(10.5, &radiator), "its pipes are at its ends");
        assert!(up(10.7, &radiator), "no farther off than its own pipe needs");
    }

    /// Plant on the floor stands where it stood before pipes were asked; on a wall its pipes
    /// choose.
    #[test]
    fn plant_on_the_floor_keeps_its_place() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        let wall = ddc_model::WallSpec { a: (0.0, -0.1), b: (8.0, -0.1), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let wall = m.add_wall(&wall).unwrap();
        let glass = ddc_model::OpeningSpec { along: 1.0, width: 6.0, sill: 0.0, height: 2.4, kind: "window".into() };
        m.add_opening(wall, &glass).unwrap();
        let pump = Piece { family: "Fire Pump", ty: "Booster", stand: Stand::Floor(0.9) };
        let entry = hung("Water Entry", "Metered", 0.9).unwrap();
        let exits = [pump, entry].map(|p| ((p.family, p.ty), m.mep_exits(p.family, p.ty, 0.0).unwrap()));
        let outer = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (0.0, 4.0)];
        let area = Area { room: None, name: String::new(), label: "Plant".into(), outer, holes: vec![], area: 32.0, height: None };
        let place = |ways: Ways, p: Piece, size: (f64, f64)| {
            let room = Room { level: 0, drop: Some(2.3), area: area.clone(), kinds: vec![], air: 0.0, heat: 0.0, cool: 0.0, conditioned: true };
            let mut l = bare();
            l.walls = vec![Wall { id: wall, a: (0.0, -0.1), b: (8.0, -0.1), half: 0.1 }];
            let mut b = Building { levels: vec![l], rooms: vec![room], ways, guessed: true };
            b.spread(0, 1, size, &p.unit_fit(false), &[]).first().map(|s| s.p)
        };
        let ways = || Ways { blocks: m.mep_blocks().unwrap(), exits: exits.clone().into(), mains: vec![] };
        assert_eq!(place(ways(), pump, (2.4, 0.9)), place(Ways::default(), pump, (2.4, 0.9)));
        let (asked, before) = (place(ways(), entry, (0.6, 0.35)), place(Ways::default(), entry, (0.6, 0.35)));
        assert!(asked.is_some() && asked != before, "{asked:?} {before:?}");
    }

    #[test]
    fn a_ceiling_terminal_moves_out_from_under_a_beam() {
        let mut l = bare();
        l.beams[1] = vec![((4.85, 0.0), (5.15, 8.0))];
        let outer = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        let a = Area { room: None, name: String::new(), label: "R".into(), outer, holes: vec![], area: 80.0, height: None };
        let q = beside_beams(&a, &l, (5.0, 4.0), 0.2, 0.4);
        assert!((q.0 - 5.0).abs() >= 0.4 - 1e-9 && (q.0 - 5.0).abs() < 0.6 && q.1 == 4.0, "{q:?}");
        assert_eq!(beside_beams(&a, &l, (3.0, 4.0), 0.2, 0.4), (3.0, 4.0));
        // what hangs beside the beam is kept clear of
        l.ceiling = vec![((5.15, 3.0), (6.0, 5.0)), ((4.0, 3.0), (4.85, 5.0))];
        let q = beside_beams(&a, &l, (5.0, 4.0), 0.2, 0.4);
        assert!(!covered(&l.beams[1], q, 0.2) || q == (5.0, 4.0), "{q:?}");
    }
}
