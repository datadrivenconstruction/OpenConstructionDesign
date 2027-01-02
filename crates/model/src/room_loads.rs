// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Design heating and cooling loads of the model's own rooms, a steady-state room-by-room
//! method in the manner of EN 12831-1 (heating) and a peak sensible balance (cooling).
//! Heating: transmission U x A x dT through exterior walls, windows, doors, the roof over a top
//! room and the ground floor, a wall to an unheated room at half the difference, plus the air
//! (the larger of 0.5 air changes and the outdoor air of its people and area) at 0.34 Wh/(m3 K).
//! Cooling: walls and roof at their sol-air excess, glass conduction, sun through the glass by
//! the facade's true orientation, people, lighting, equipment and the outdoor air.
//! Temperatures and outdoor air come from the design values (`hvac_profile`), U-values from the
//! wall type's own layers when every material has a conductivity (ISO 6946 surface
//! resistances), else from the country's envelope rule, else the international default.
//! Results are room parameters written in one undo step, so schedules list them.

use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::params::{insert_def, load_defs, new_guid, write_value, Pass};
use crate::{Error, Model, PVal, ParamSet, ParamSpec, ParamType};

/// Parts of the heating load, in the order of [`RoomLoad::heat`].
pub const HEAT_PARTS: [&str; 6] = ["wall", "window", "door", "roof", "ground", "air"];
/// Parts of the sensible cooling load, in the order of [`RoomLoad::cool`].
pub const COOL_PARTS: [&str; 8] =
    ["wall", "window", "sun", "roof", "people", "lighting", "equipment", "air"];

/// W per (m3/h K) of air.
const AIR: f64 = 0.34;
/// Air changes per hour a heated room loses at least (EN 12831-1 minimum for living rooms).
const N_MIN: f64 = 0.5;
/// Inner and outer surface resistances of a wall, m2K/W (ISO 6946, horizontal heat flow).
const RSI: f64 = 0.13;
const RSE: f64 = 0.04;
/// Ground temperature under the ground floor in winter, degC.
const T_GROUND: f64 = 10.0;
/// Share of the temperature difference across a wall to an unheated room.
const B_UNHEATED: f64 = 0.5;
/// U of an insulated exterior door, W/m2K, when the country names none.
const U_DOOR: f64 = 1.8;
/// Sol-air excess of a sunlit wall and roof at the cooling peak, K.
const SOLAIR_WALL: f64 = 5.0;
const SOLAIR_ROOF: f64 = 15.0;
/// Share of the sun shading lets reach the glass.
const SHADE: f64 = 0.6;
/// Peak sun on a vertical wall facing the pole, east, the equator and west, W/m2.
const SUN: [f64; 4] = [100.0, 450.0, 400.0, 450.0];
const LIGHTING: f64 = 8.0;
const PERSON_SENSIBLE: f64 = 75.0;
/// Probe beyond a wall face to tell what lies behind it, m.
const PROBE: f64 = 0.02;

/// The numbers one calculation used and where each came from.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadBasis {
    pub country: String,
    pub heat_out: f64,
    pub heat_in: f64,
    pub cool_out: f64,
    pub cool_in: f64,
    pub u_wall: Basis,
    pub u_window: Basis,
    pub u_roof: Basis,
    pub u_ground: Basis,
    pub g_window: f64,
    pub oa_person: f64,
    pub oa_area: f64,
    /// Angle from plan +Y to true north, counter-clockwise, degrees.
    pub north_deg: f64,
    pub south_hemisphere: bool,
    /// Design values nobody states for this place, taken from the program's own assumption.
    pub assumed: Vec<&'static str>,
}

/// A value and its origin: `rule` is the norm key or `"default"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    pub value: f64,
    pub rule: String,
}

/// One room's loads, W, and outdoor air, m3/h.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomLoad {
    pub room: i64,
    pub number: String,
    pub name: String,
    pub level: i64,
    pub area: f64,
    pub volume: f64,
    pub people: f64,
    /// Net opaque exterior wall, glass, exterior door, roof and ground floor area, m2.
    pub wall: f64,
    pub glass: f64,
    pub door: f64,
    pub roof: f64,
    pub ground: f64,
    pub heat: [f64; 6],
    pub cool: [f64; 8],
    pub oa: f64,
    /// Kept warm: false for stairs, lifts, parking and plant rooms, which get no load.
    pub conditioned: bool,
}

impl RoomLoad {
    pub fn heating(&self) -> f64 {
        self.heat.iter().sum()
    }
    pub fn cooling(&self) -> f64 {
        self.cool.iter().sum()
    }
}

/// Names of the room parameters the results are written to, in the user's language; the
/// parameters are found again by their fixed guids, so a renamed one keeps its values.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadParamNames {
    pub heating: String,
    pub cooling: String,
    pub heating_per_area: String,
    pub outdoor_air: String,
    /// The engineer's check of the results, a text parameter of the room.
    pub review: String,
    pub group: String,
}

/// What was written: the loads, and the rooms whose locked parameters were left alone.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadsWritten {
    pub basis: LoadBasis,
    pub rooms: Vec<RoomLoad>,
    pub locked: Vec<i64>,
}

const GUIDS: [&str; 4] =
    ["ddc.room_load.heating", "ddc.room_load.cooling", "ddc.room_load.heating_per_area", "ddc.room_load.outdoor_air"];
/// Guid of the room parameter that carries the engineer's check status into schedules and exports.
const GUID_REVIEW: &str = "ddc.room_load.review";
const UNITS: [&str; 4] = ["W", "W", "W/m2", "m3/h"];

/// Room kinds no one keeps at the room temperature.
fn unconditioned(kind: &str) -> bool {
    matches!(kind, "stair" | "lift" | "parking" | "technical" | "shaft")
}

/// Floor area per person, m2; zero for rooms nobody stays in.
fn per_person(kind: &str) -> f64 {
    match kind {
        "living" | "bedroom" => 25.0,
        "office" | "staff" | "lab" | "workshop" | "ward" => 10.0,
        "meeting" | "classroom" | "dining" => 2.5,
        "retail" | "gym" => 5.0,
        "" | "room" | "other" => 10.0,
        _ => 0.0,
    }
}

/// Equipment heat per floor area, W/m2.
fn equipment(kind: &str) -> f64 {
    match kind {
        "kitchen" => 20.0,
        "living" | "bedroom" => 3.0,
        "office" | "staff" | "lab" | "meeting" | "classroom" | "workshop" => 10.0,
        "corridor" | "hall" | "lobby" | "storage" | "bath" | "wc" => 0.0,
        _ => 5.0,
    }
}

/// Peak sun on a wall whose outward normal faces `az` degrees from true north, clockwise;
/// linear between the four compass values, mirrored south of the equator.
pub fn sun(az: f64, south: bool) -> f64 {
    let v = if south { [SUN[2], SUN[1], SUN[0], SUN[3]] } else { SUN };
    let a = az.rem_euclid(360.0) / 90.0;
    let i = a.floor() as usize % 4;
    let t = a - a.floor();
    v[i] * (1.0 - t) + v[(i + 1) % 4] * t
}

fn inside(p: (f64, f64), ring: &[(f64, f64)]) -> bool {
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

/// A point inside the room's rings (outer minus holes).
fn in_rings(p: (f64, f64), rings: &[Vec<(f64, f64)>]) -> bool {
    rings.first().is_some_and(|o| inside(p, o)) && !rings[1..].iter().any(|h| inside(p, h))
}

/// U of a wall type from its layers, when every layer has a thickness and a conductivity.
fn wall_type_u(db: &Connection, wtype: i64) -> Result<Option<f64>, Error> {
    let mut st = db.prepare_cached(
        "SELECT l.thickness, m.conductivity FROM wall_type_layer l \
         LEFT JOIN material m ON m.name=l.material WHERE l.wtype=?1 ORDER BY l.pos",
    )?;
    let rows: Vec<(f64, Option<f64>)> =
        st.query_map([wtype], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    let mut r = RSI + RSE;
    for (d, k) in &rows {
        match k {
            Some(k) if *k > 0.0 && *d > 0.0 => r += d / k,
            _ => return Ok(None),
        }
    }
    Ok((!rows.is_empty()).then(|| 1.0 / r))
}

struct Room {
    id: i64,
    level: i64,
    name: String,
    number: String,
    height: f64,
    kind: String,
    area: f64,
    volume: f64,
    rings: Vec<Vec<(f64, f64)>>,
}

struct Wall {
    id: i64,
    wtype: i64,
    a: (f64, f64),
    b: (f64, f64),
    /// Faces: offsets of the lower and upper face along the left normal of a -> b.
    lo: f64,
    hi: f64,
    external: Option<bool>,
}

/// Exterior wall, glass and door area of one room, with each facade's azimuth.
#[derive(Default)]
struct Envelope {
    /// (net opaque area, U, b factor, azimuth or NaN for a wall to an unheated room)
    walls: Vec<(f64, f64, f64, f64)>,
    /// (area, azimuth)
    glass: Vec<(f64, f64)>,
    door: f64,
}

impl Model {
    /// The first positive number of the country's pack under one of `keys`; `None` when the
    /// pack has none or the project names no country.
    /// Only values whose source is public law with a document address; others are left to the user.
    pub fn country_number(&self, keys: &[&str]) -> Option<f64> {
        let country = self.hvac_country().ok()?;
        let pack = crate::hvac_profile::packs().resolve(&country).ok()?;
        keys.iter().find_map(|k| {
            if !pack.has_public_source(k) {
                return None;
            }
            let (v, _) = pack.dim_cite(k)?;
            v.as_f64().filter(|x| x.is_finite() && *x > 0.0)
        })
    }

    /// The numbers a load calculation uses now, and where each one comes from.
    pub fn load_basis(&self) -> Result<LoadBasis, Error> {
        let need = |key: &str| -> Result<f64, Error> {
            self.hvac_value(key)?.map(|v| v.value).ok_or_else(|| {
                Error::Invalid(format!(
                    "the design value {key} is not known for this country: enter it in Design values"
                ))
            })
        };
        let or = |key: &str, d: f64| -> Result<f64, Error> {
            Ok(self.hvac_value(key)?.map_or(d, |v| v.value))
        };
        let country = self.hvac_country()?;
        let pack = crate::hvac_profile::packs().resolve(&country).ok();
        let num = |key: &str| -> Option<(f64, String)> {
            let p = pack.as_ref()?;
            let (v, _) = p.dim_cite(key)?;
            v.as_f64().filter(|x| x.is_finite() && *x > 0.0).map(|x| (x, key.to_string()))
        };
        let basis = |keys: &[&str], d: f64| -> Basis {
            keys.iter()
                .find_map(|k| num(k))
                .map_or(Basis { value: d, rule: "default".into() }, |(value, rule)| Basis { value, rule })
        };
        let site = self.site().unwrap_or_default();
        let mut assumed = vec![];
        for key in ["vent.per_person", "vent.per_area"] {
            if self.hvac_value(key)?.is_none() {
                assumed.push(key);
            }
        }
        Ok(LoadBasis {
            assumed,
            heat_out: need("outdoor.heating_temp")?,
            heat_in: or("indoor.heating_temp", 20.0)?,
            cool_out: need("outdoor.cooling_temp")?,
            cool_in: or("indoor.cooling_temp", 24.0)?,
            u_wall: basis(&["envelope.u_wall", "assembly.exterior_wall.u_value"], 0.3),
            u_window: basis(&["envelope.u_window", "assembly.window.u_value"], 1.4),
            u_roof: basis(&["envelope.u_roof", "assembly.roof.u_value"], 0.2),
            u_ground: basis(&["envelope.u_ground", "assembly.ground_floor.u_value"], 0.3),
            g_window: basis(&["assembly.window.g_value"], 0.5).value,
            oa_person: or("vent.per_person", 25.0)?,
            oa_area: or("vent.per_area", 1.0)?,
            north_deg: site.north_deg,
            south_hemisphere: site.latitude < 0.0,
            country,
        })
    }

    /// Loads of the given rooms (all rooms when `None`), with the basis they used. A room not
    /// enclosed by walls has no area and is left out.
    pub fn room_loads(&self, only: Option<&[i64]>) -> Result<(LoadBasis, Vec<RoomLoad>), Error> {
        let basis = self.load_basis()?;
        let rooms = self.load_rooms()?;
        let levels = self.level_list()?;
        let lowest = levels.first().map(|l| l.0);
        let mut out = vec![];
        let mut walls_of: std::collections::HashMap<i64, Vec<Wall>> = Default::default();
        let mut u_of: std::collections::HashMap<i64, Option<f64>> = Default::default();
        for r in &rooms {
            if only.is_some_and(|o| !o.contains(&r.id)) || r.area <= 0.0 {
                continue;
            }
            if !walls_of.contains_key(&r.level) {
                walls_of.insert(r.level, self.load_walls(r.level)?);
            }
            let walls = &walls_of[&r.level];
            for w in walls {
                if !u_of.contains_key(&w.wtype) {
                    u_of.insert(w.wtype, wall_type_u(&self.db, w.wtype)?);
                }
            }
            let conditioned = !unconditioned(&r.kind);
            let z = levels.iter().find(|l| l.0 == r.level).map_or(0.0, |l| l.2);
            let above = levels.iter().filter(|l| l.2 > z + 1e-6).map(|l| l.2).fold(f64::INFINITY, f64::min);
            let probe = r.rings.first().map_or((0.0, 0.0), |o| interior_point(o, &r.rings));
            let covered = above.is_finite()
                && rooms.iter().any(|q| {
                    levels.iter().any(|l| l.0 == q.level && (l.2 - above).abs() < 1e-6) && in_rings(probe, &q.rings)
                });
            let roof = if covered { 0.0 } else { r.area };
            let ground = if Some(r.level) == lowest { r.area } else { 0.0 };
            let env = self.envelope(r, walls, &rooms, &u_of, &basis)?;
            let people = match per_person(&r.kind) {
                p if p > 0.0 => (r.area / p).ceil(),
                _ => 0.0,
            };
            let oa = if people > 0.0 { basis.oa_person * people + basis.oa_area * r.area } else { basis.oa_area * r.area };
            let mut load = RoomLoad {
                room: r.id,
                number: r.number.clone(),
                name: r.name.clone(),
                level: r.level,
                area: r.area,
                volume: r.volume,
                people,
                wall: env.walls.iter().filter(|w| w.3.is_finite()).map(|w| w.0).sum(),
                glass: env.glass.iter().map(|g| g.0).sum(),
                door: env.door,
                roof,
                ground,
                heat: [0.0; 6],
                cool: [0.0; 8],
                oa,
                conditioned,
            };
            if conditioned {
                let dh = basis.heat_in - basis.heat_out;
                let dc = basis.cool_out - basis.cool_in;
                let (uf, ur, ug) = (basis.u_window.value, basis.u_roof.value, basis.u_ground.value);
                let wall_h: f64 = env.walls.iter().map(|w| w.0 * w.1 * w.2 * dh).sum();
                let wall_c: f64 = env.walls.iter().filter(|w| w.3.is_finite()).map(|w| w.0 * w.1 * (dc + SOLAIR_WALL)).sum();
                let air = oa.max(N_MIN * r.volume);
                load.heat = [
                    wall_h,
                    uf * load.glass * dh,
                    U_DOOR * load.door * dh,
                    ur * roof * dh,
                    ug * ground * (basis.heat_in - T_GROUND),
                    AIR * air * dh,
                ];
                let gain = basis.g_window * SHADE;
                load.cool = [
                    wall_c,
                    uf * load.glass * dc,
                    env.glass.iter().map(|g| g.0 * gain * sun(g.1, basis.south_hemisphere)).sum(),
                    ur * roof * (dc + SOLAIR_ROOF),
                    people * PERSON_SENSIBLE,
                    LIGHTING * r.area,
                    equipment(&r.kind) * r.area,
                    AIR * oa * dc,
                ];
                load.heat = load.heat.map(|x| x.max(0.0));
                load.cool = load.cool.map(|x| x.max(0.0));
            }
            out.push(load);
        }
        Ok((basis, out))
    }

    /// Calculates and writes the loads as room parameters (created on first use) in one undo
    /// step. Rooms whose load parameters are locked keep their values and are listed.
    pub fn write_room_loads(&mut self, names: &LoadParamNames, only: Option<&[i64]>) -> Result<LoadsWritten, Error> {
        let (basis, rooms) = self.room_loads(only)?;
        if rooms.is_empty() {
            return Err(Error::Invalid(
                "no room enclosed by walls to calculate: place rooms first".into(),
            ));
        }
        let wanted = [&names.heating, &names.cooling, &names.heating_per_area, &names.outdoor_air];
        let rooms2 = rooms.clone();
        let (review_name, group) = (names.review.clone(), names.group.clone());
        let locked = self.op("room_loads", move |db| {
            let mut inv = Inv::default();
            let mut ids = [0i64; 4];
            for k in 0..4 {
                let guid = new_guid(GUIDS[k]);
                let have = load_defs(db)?.into_iter().find(|d| d.spec.guid.as_deref() == Some(guid.as_str()));
                ids[k] = match have {
                    Some(d) => d.id,
                    None => {
                        let name = free_name(db, wanted[k].trim())?;
                        let spec = ParamSpec {
                            name,
                            ptype: ParamType::Number,
                            per_type: false,
                            unit: UNITS[k].into(),
                            group: names.group.clone(),
                            guid: Some(guid),
                            categories: vec!["room".into()],
                        };
                        let (id, i) = insert_def(db, &spec, Inv::default())?;
                        inv = i.then(inv);
                        id
                    }
                };
            }
            let (defs, pass) = (load_defs(db)?, Pass::default());
            let mut locked = vec![];
            for l in &rooms2 {
                let mut skip = false;
                for id in ids {
                    let name = &defs.iter().find(|d| d.id == id).expect("defined above").spec.name;
                    skip |= crate::groups::is_locked_in(db, "room", l.room, name)?;
                }
                if skip {
                    locked.push(l.room);
                    continue;
                }
                let per = if l.area > 0.0 { l.heating() / l.area } else { 0.0 };
                let vals = [l.heating(), l.cooling(), per, l.oa];
                for (k, v) in vals.iter().enumerate() {
                    let value = l.conditioned.then(|| PVal::Num((v * 10.0).round() / 10.0));
                    let s = ParamSet { param: ids[k], kind: "room".into(), id: l.room, value };
                    inv = write_value(db, &defs, &pass, &s, Inv::default())?.then(inv);
                }
            }
            let (rid, i) = review_def(db, &review_name, &group, Inv::default())?;
            inv = i.then(inv);
            inv = write_review(db, ids[0], rid, inv)?;
            Ok((locked, rooms2[0].room, inv))
        })?;
        Ok(LoadsWritten { basis, rooms, locked })
    }

    /// Hash of the stored heating results, the one the review status of the heating loads is
    /// given for; None while no load has been calculated.
    pub fn heating_result_hash(&self) -> Result<Option<String>, Error> {
        let guid = new_guid(GUIDS[0]);
        let Some(d) = load_defs(&self.db)?.into_iter().find(|d| d.spec.guid.as_deref() == Some(guid.as_str())) else {
            return Ok(None);
        };
        heating_hash(&self.db, d.id)
    }

    /// Rewrites the review parameter of every room that has a heating load from the current
    /// mark, so schedules and exports carry the status after a mark or its removal.
    pub fn sync_heating_review(&mut self) -> Result<(), Error> {
        let guid = new_guid(GUIDS[0]);
        let rg = new_guid(GUID_REVIEW);
        let defs = load_defs(&self.db)?;
        let find = |g: &str| defs.iter().find(|d| d.spec.guid.as_deref() == Some(g)).map(|d| d.id);
        let (Some(hid), Some(rid)) = (find(&guid), find(&rg)) else {
            return Ok(());
        };
        self.op("room_loads", move |db| {
            let inv = write_review(db, hid, rid, Inv::default())?;
            Ok(((), 0, inv))
        })
    }

    fn load_rooms(&self) -> Result<Vec<Room>, Error> {
        let mut st = self.db.prepare(
            "SELECT r.id, r.level, r.name, r.number, r.height, q.area, q.volume, q.rings, \
             (SELECT value FROM prop WHERE kind='room' AND ref=r.id AND key='RoomKind') \
             FROM room r JOIN room_qty q ON q.room=r.id ORDER BY r.id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<rusqlite::types::Value>>(8)?,
            ))
        })?;
        let mut out = vec![];
        for row in rows {
            let (id, level, name, number, height, area, volume, rings, kind) = row?;
            let kind = match kind {
                Some(rusqlite::types::Value::Text(t)) => t.trim().to_lowercase(),
                _ => String::new(),
            };
            out.push(Room { id, level, name, number, height, kind, area, volume, rings: serde_json::from_str(&rings)? });
        }
        Ok(out)
    }

    fn load_walls(&self, level: i64) -> Result<Vec<Wall>, Error> {
        let mut st = self.db.prepare(
            "SELECT w.id, w.wtype, w.ax, w.ay, w.bx, w.by, w.offset0, \
             (SELECT COALESCE(SUM(thickness),0) FROM wall_type_layer l WHERE l.wtype=w.wtype), \
             (SELECT value FROM prop WHERE kind='wall' AND ref=w.id AND key=?2) \
             FROM wall w WHERE w.level=?1 AND COALESCE(w.bulge,0)=0 ORDER BY w.id",
        )?;
        let rows = st.query_map(params![level, crate::WALL_IS_EXTERNAL_KEY], |r| {
            let total: f64 = r.get(7)?;
            let lo = r.get::<_, Option<f64>>(6)?.unwrap_or(-total / 2.0);
            let ext = match r.get::<_, Option<rusqlite::types::Value>>(8)? {
                Some(rusqlite::types::Value::Integer(i)) => Some(i != 0),
                Some(rusqlite::types::Value::Real(x)) => Some(x != 0.0),
                Some(rusqlite::types::Value::Text(t)) => match t.to_ascii_lowercase().as_str() {
                    "true" | "1" => Some(true),
                    "false" | "0" => Some(false),
                    _ => None,
                },
                _ => None,
            };
            Ok(Wall {
                id: r.get(0)?,
                wtype: r.get(1)?,
                a: (r.get(2)?, r.get(3)?),
                b: (r.get(4)?, r.get(5)?),
                lo,
                hi: lo + total,
                external: ext,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The exterior and unheated-side walls along the room's outline, with their openings.
    fn envelope(
        &self,
        r: &Room,
        walls: &[Wall],
        rooms: &[Room],
        u_of: &std::collections::HashMap<i64, Option<f64>>,
        basis: &LoadBasis,
    ) -> Result<Envelope, Error> {
        const EPS: f64 = 1e-6;
        let mut env = Envelope::default();
        let mut openings = self.db.prepare_cached(
            "SELECT along, width, sill, height, kind FROM opening WHERE wall=?1 ORDER BY id",
        )?;
        let regions = self.wall_regions(r.level)?;
        for ring in &r.rings {
            for i in 0..ring.len() {
                let (p, e) = (ring[i], ring[(i + 1) % ring.len()]);
                let d = (e.0 - p.0, e.1 - p.1);
                let dl = d.0.hypot(d.1);
                if dl <= EPS {
                    continue;
                }
                let ed = (d.0 / dl, d.1 / dl);
                // outer rings run counter-clockwise and holes clockwise: outward is to the right
                let out_n = (ed.1, -ed.0);
                for w in walls {
                    let u = (w.b.0 - w.a.0, w.b.1 - w.a.1);
                    let len = u.0.hypot(u.1);
                    if len <= EPS || (d.0 * u.1 - d.1 * u.0).abs() / (dl * len) > 1e-9 {
                        continue;
                    }
                    let un = (u.0 / len, u.1 / len);
                    let n = (-un.1, un.0);
                    let t = (p.0 - w.a.0) * n.0 + (p.1 - w.a.1) * n.1;
                    if (t - w.lo).abs() > EPS && (t - w.hi).abs() > EPS {
                        continue;
                    }
                    let s = |q: (f64, f64)| (q.0 - p.0) * ed.0 + (q.1 - p.1) * ed.1;
                    let (s0, s1) = (s(w.a).min(s(w.b)).max(0.0), s(w.a).max(s(w.b)).min(dl));
                    if s1 - s0 <= EPS {
                        continue;
                    }
                    let thick = w.hi - w.lo;
                    let mid = (p.0 + ed.0 * (s0 + s1) / 2.0, p.1 + ed.1 * (s0 + s1) / 2.0);
                    let behind = (mid.0 + out_n.0 * (thick + PROBE), mid.1 + out_n.1 * (thick + PROBE));
                    let b = match w.external {
                        Some(true) => 1.0,
                        Some(false) => 0.0,
                        None if !regions.iter().any(|g| g.contains(ddc_geom::v2(behind.0, behind.1))) => 1.0,
                        None => match rooms.iter().find(|q| q.level == r.level && q.id != r.id && in_rings(behind, &q.rings)) {
                            Some(q) if unconditioned(&q.kind) => B_UNHEATED,
                            Some(_) => 0.0,
                            // a closed space nobody made a room of: counted as outside
                            None => 1.0,
                        },
                    };
                    if b == 0.0 {
                        continue;
                    }
                    let gross = (s1 - s0) * r.height;
                    let (mut glass, mut door) = (0.0, 0.0);
                    let az = if b == 1.0 {
                        let plan = out_n.0.atan2(out_n.1).to_degrees();
                        (plan + basis.north_deg).rem_euclid(360.0)
                    } else {
                        f64::NAN
                    };
                    let rows: Vec<(f64, f64, f64, f64, String)> = openings
                        .query_map([w.id], |q| Ok((q.get(0)?, q.get(1)?, q.get(2)?, q.get(3)?, q.get(4)?)))?
                        .collect::<Result<_, _>>()?;
                    for (along, width, sill, height, kind) in rows {
                        let c = along + width / 2.0;
                        let at = (w.a.0 + un.0 * c, w.a.1 + un.1 * c);
                        let sc = s(at);
                        if sc < s0 - EPS || sc > s1 + EPS {
                            continue;
                        }
                        let h = height.min((r.height - sill).max(0.0)).max(0.0);
                        match kind.as_str() {
                            "window" => glass += width * h,
                            "door" => door += width * h,
                            _ => {}
                        }
                    }
                    let net = (gross - glass - door).max(0.0);
                    let u = u_of.get(&w.wtype).copied().flatten().unwrap_or(basis.u_wall.value);
                    env.walls.push((net, u, b, az));
                    if b == 1.0 {
                        if glass > 0.0 {
                            env.glass.push((glass, az));
                        }
                        env.door += door;
                    } else {
                        // glass and doors to an unheated room lose at the wall's share
                        env.walls.push((glass + door, basis.u_window.value, b, f64::NAN));
                    }
                }
            }
        }
        Ok(env)
    }
}

/// A point surely inside the room: the outer ring's centroid when it is inside, else a point
/// just inside the first edge.
fn interior_point(outer: &[(f64, f64)], rings: &[Vec<(f64, f64)>]) -> (f64, f64) {
    let n = outer.len().max(1) as f64;
    let c = (outer.iter().map(|p| p.0).sum::<f64>() / n, outer.iter().map(|p| p.1).sum::<f64>() / n);
    if in_rings(c, rings) || outer.len() < 2 {
        return c;
    }
    let (a, b) = (outer[0], outer[1]);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx.hypot(dy).max(1e-9);
    ((a.0 + b.0) / 2.0 - dy / l * 0.05, (a.1 + b.1) / 2.0 + dx / l * 0.05)
}

/// `name`, or `name (2)`, `name (3)`... when another parameter has it.
fn free_name(db: &Connection, name: &str) -> Result<String, Error> {
    for k in 1..100 {
        let n = if k == 1 { name.to_string() } else { format!("{name} ({k})") };
        let taken: Option<i64> =
            db.query_row("SELECT id FROM pparam WHERE name=?1", [&n], |r| r.get(0)).optional()?;
        if taken.is_none() {
            return Ok(n);
        }
    }
    Err(Error::Invalid(format!("parameter name '{name}' is taken")))
}

#[cfg(test)]
#[path = "room_loads_tests.rs"]
mod tests;

/// Hash of the stored heating values (the same text for a run and for a later read).
fn heating_hash(db: &Connection, param: i64) -> Result<Option<String>, Error> {
    let mut st = db.prepare("SELECT kind, ref, value FROM pparam_val WHERE param=?1")?;
    let mut rows: Vec<String> = st
        .query_map([param], |r| {
            let v: rusqlite::types::Value = r.get(2)?;
            let x = match v {
                rusqlite::types::Value::Real(x) => Some(x),
                rusqlite::types::Value::Integer(i) => Some(i as f64),
                _ => None,
            };
            Ok(format!("{}:{}={}", r.get::<_, String>(0)?, r.get::<_, i64>(1)?, x.map_or(String::new(), |x| format!("{x:.1}"))))
        })?
        .collect::<Result<_, _>>()?;
    if rows.is_empty() {
        return Ok(None);
    }
    rows.sort();
    Ok(Some(crate::review::result_hash(&rows)))
}

/// The review parameter, made on first use.
fn review_def(db: &Connection, name: &str, group: &str, inv: Inv) -> Result<(i64, Inv), Error> {
    let guid = new_guid(GUID_REVIEW);
    if let Some(d) = load_defs(db)?.into_iter().find(|d| d.spec.guid.as_deref() == Some(guid.as_str())) {
        return Ok((d.id, inv));
    }
    let spec = ParamSpec {
        name: free_name(db, name.trim())?,
        ptype: ParamType::Text,
        per_type: false,
        unit: String::new(),
        group: group.into(),
        guid: Some(guid),
        categories: vec!["room".into()],
    };
    let (id, i) = insert_def(db, &spec, Inv::default())?;
    Ok((id, i.then(inv)))
}

/// Writes the status text of the stored heating results to every room that has a heating value:
/// `unchecked`, `checked: <name>, <date>` or `changed_since_check: <name>, <date>`.
fn write_review(db: &Connection, heat: i64, review: i64, mut inv: Inv) -> Result<Inv, Error> {
    let text = match heating_hash(db, heat)? {
        None => return Ok(inv),
        Some(h) => {
            let mark: Option<String> =
                db.query_row("SELECT value FROM calc_settings WHERE key='review.heating'", [], |r| r.get(0)).optional()?;
            match mark.and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok()) {
                None => "unchecked".to_string(),
                Some(v) => {
                    let g = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
                    let state = if v.get("hash").and_then(|x| x.as_str()) == Some(h.as_str()) { "checked" } else { "changed_since_check" };
                    format!("{state}: {}, {}", g("by"), g("date"))
                }
            }
        }
    };
    let rooms: Vec<i64> = {
        let mut st = db.prepare("SELECT ref FROM pparam_val WHERE param=?1 AND kind='room' ORDER BY ref")?;
        let v: Vec<i64> = st.query_map([heat], |r| r.get(0))?.collect::<Result<_, _>>()?;
        v
    };
    let (defs, pass) = (load_defs(db)?, Pass::default());
    for id in rooms {
        let s = ParamSet { param: review, kind: "room".into(), id, value: Some(PVal::Text(text.clone())) };
        inv = write_value(db, &defs, &pass, &s, Inv::default())?.then(inv);
    }
    Ok(inv)
}
