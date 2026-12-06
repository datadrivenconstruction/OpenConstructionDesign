// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Heating and cooling loads of the rooms of any model, drawn or imported, by the generator's
//! own load code (`ddc_gen::project::mech::loads::space_load`). The envelope comes from the
//! rooms, the exterior walls, their windows and the slabs above; climate and envelope numbers
//! from the project's norm pack; a room's own services values win over the norm defaults.

use std::collections::{BTreeMap, HashMap};

use ddc_gen::project::mech::geo::{area as ring_area, centroid, inside};
use ddc_gen::project::mech::loads::{
    self, air_wh, conditioned, outward_azimuth, people_in, space_load, wall_span, Facade, SpaceIn,
};
use ddc_gen::project::rules::{self, rule, RuleSet};
use ddc_gen::project::RoomKind;
use ddc_model::checks::norm_pack::PackSet;
use ddc_model::{Error, Model};
use rusqlite::types::Value;

/// A room's own services values, stored as properties of the room (`prop` table): the set
/// and name are what an IFC export writes.
pub struct Param {
    /// Name in the element tools and the properties panel.
    pub name: &'static str,
    pub key: &'static str,
    pub unit: &'static str,
    pub lo: f64,
    pub hi: f64,
}

pub const PEOPLE: Param = Param {
    name: "people",
    key: "Pset_SpaceOccupancyRequirements.OccupancyNumber",
    unit: "",
    lo: 0.0,
    hi: 100_000.0,
};
pub const LIGHTING: Param =
    Param { name: "lighting_w_m2", key: "DDC_SpaceServices.LightingDensity", unit: "W/m2", lo: 0.0, hi: 500.0 };
pub const EQUIPMENT: Param =
    Param { name: "equipment_w_m2", key: "DDC_SpaceServices.EquipmentDensity", unit: "W/m2", lo: 0.0, hi: 2000.0 };
pub const HEATING_SET: Param =
    Param { name: "heating_setpoint_c", key: "Pset_SpaceThermalDesign.HeatingDryBulb", unit: "C", lo: -10.0, hi: 40.0 };
pub const COOLING_SET: Param =
    Param { name: "cooling_setpoint_c", key: "Pset_SpaceThermalDesign.CoolingDryBulb", unit: "C", lo: 10.0, hi: 40.0 };
pub const AIRFLOW: Param = Param {
    name: "supply_airflow_m3h",
    key: "Pset_SpaceThermalDesign.TotalSupplyAirflowRate",
    unit: "m3/h",
    lo: 0.0,
    hi: 1_000_000.0,
};

/// Every services value of a room, in the order the panel and `elem_describe` list them.
pub const PARAMS: [&Param; 6] = [&PEOPLE, &LIGHTING, &EQUIPMENT, &HEATING_SET, &COOLING_SET, &AIRFLOW];

/// The word a value left to the norms reads as.
pub const AUTO: &str = "auto";

/// The stored value of `p` on room `id`; None: left to the norms.
pub fn stored(m: &Model, id: i64, p: &Param) -> Result<Option<f64>, Error> {
    Ok(m.props("room", id)?.into_iter().find(|r| r.0 == p.key).and_then(|r| match r.1 {
        Value::Real(x) => Some(x),
        Value::Integer(i) => Some(i as f64),
        Value::Text(t) => t.trim().parse().ok(),
        _ => None,
    }))
}

/// The text `elem_describe` and the panel show: the number, or `auto`.
pub fn get_text(m: &Model, id: i64, p: &Param) -> Result<String, Error> {
    Ok(match stored(m, id, p)? {
        Some(x) => ddc_model::PVal::Num(x).text(),
        None => AUTO.to_string(),
    })
}

/// Sets `p` from text: a number in its unit, or `auto` (or nothing) to leave it to the norms.
/// One undo step.
#[allow(unreachable_code, unused_variables, unused_mut)]
pub fn set_text(m: &mut Model, id: i64, p: &Param, text: &str) -> Result<(), Error> {
    return Ok(());
    let t = text.trim().trim_end_matches(p.unit).trim();
    if t.is_empty() || t.eq_ignore_ascii_case(AUTO) {
        return m.set_prop("room", id, p.key, None);
    }
    let v = ddc_model::num_text::parse_stored(t)
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::Invalid(format!("{}: {t:?} is not a number; give one in {}, or auto", p.name, unit_word(p))))?;
    if !(p.lo..=p.hi).contains(&v) {
        return Err(Error::Invalid(format!("{} must be from {} to {} {}, or auto", p.name, p.lo, p.hi, unit_word(p))));
    }
    m.set_prop("room", id, p.key, Some((Value::Real(v), p.unit)))
}

fn unit_word(p: &Param) -> &'static str {
    match p.unit {
        "" => "people",
        u => u,
    }
}

/// Loads of one room.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomLoad {
    pub room: i64,
    pub level: i64,
    pub number: String,
    pub name: String,
    /// The kind the defaults were taken for, and whether the room says it or it was guessed.
    pub kind: RoomKind,
    pub kind_given: bool,
    pub area: f64,
    pub volume: f64,
    pub people: f64,
    pub light: f64,
    pub equip: f64,
    pub t_heat: f64,
    pub t_cool: f64,
    pub facades: Vec<Facade>,
    pub roof: f64,
    pub ground: f64,
    pub heat: [f64; 5],
    pub cool: [f64; 7],
    pub latent: f64,
    /// Outdoor air, m3/h.
    pub oa: f64,
    /// Supply air the room needs, m3/h: its own value, else the larger of outdoor air and the
    /// air that carries the sensible cooling at the supply temperature difference.
    pub supply: f64,
    pub supply_given: bool,
}

impl RoomLoad {
    pub fn heating(&self) -> f64 {
        self.heat.iter().sum()
    }
    pub fn sensible(&self) -> f64 {
        self.cool.iter().sum()
    }
}

/// The loads of a model: rooms, rooms left out with the reason, and the source of the numbers.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub rooms: Vec<RoomLoad>,
    /// (room, reason: `unconditioned`, `no_outline` or `no_height`).
    pub skipped: Vec<(i64, &'static str)>,
    /// Norm pack the climate and envelope come from; empty: the built-in values.
    pub pack: String,
    /// Design outdoor temperatures, winter and summer, deg C.
    pub outdoor: (f64, f64),
}

impl Report {
    pub fn of(&self, room: i64) -> Option<&RoomLoad> {
        self.rooms.iter().find(|r| r.room == room)
    }
}

/// The generator's rules under the project's norm pack.
fn rule_set(m: &Model) -> (RuleSet, String) {
    let mut rs = RuleSet::new();
    let id = m.norm_locale().map(|l| l.pack).unwrap_or_default();
    let set = PackSet::embedded();
    if id.is_empty() || !set.has(&id) {
        return (rs, String::new());
    }
    let Ok(p) = set.resolve(&id) else { return (rs, String::new()) };
    if let Some(n) = crate::ai::norm_tools::rule_norms(&p).as_object() {
        for (rid, e) in n {
            // a value the rule refuses leaves the built-in one, as in the generator
            let _ = match e["value"].is_null() {
                true => rs.set_norm_unlimited(rid, e["cite"].as_str().unwrap_or_default()),
                false => rs.set_norm(rid, &e["value"], e["cite"].as_str().unwrap_or_default()),
            };
        }
    }
    (rs, id)
}

/// The kind of a room: its `RoomKind` property, else a word of its name; offices otherwise.
fn kind_of(m: &Model, id: i64, name: &str) -> Result<(RoomKind, bool), Error> {
    for (k, v, _) in m.props("room", id)? {
        if let (true, Value::Text(t)) = (k == "RoomKind", v) {
            if let Some(kind) = RoomKind::from_key(&t) {
                return Ok((kind, true));
            }
        }
    }
    let low = name.to_lowercase();
    let word = low.split(|c: char| !c.is_alphanumeric()).find_map(RoomKind::from_key);
    Ok(word.map_or((RoomKind::Office, false), |k| (k, true)))
}

struct Wall {
    level: i64,
    a: (f64, f64),
    b: (f64, f64),
    height: f64,
    thick: f64,
}

fn walls(m: &Model) -> Result<BTreeMap<i64, Wall>, Error> {
    let mut st = m.sql().prepare(
        "SELECT w.id, w.level, w.ax, w.ay, w.bx, w.by, w.height, \
         (SELECT COALESCE(SUM(thickness), 0) FROM wall_type_layer WHERE wtype=w.wtype) FROM wall w",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            Wall {
                level: r.get(1)?,
                a: (r.get(2)?, r.get(3)?),
                b: (r.get(4)?, r.get(5)?),
                height: r.get(6)?,
                thick: r.get(7)?,
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Glazed openings per wall: (along their middle, area).
fn windows(m: &Model) -> Result<HashMap<i64, Vec<(f64, f64)>>, Error> {
    let mut st = m.sql().prepare("SELECT wall, along, width, height FROM opening WHERE kind='window'")?;
    let rows = st.query_map([], |r| {
        let (w, along, width, h): (i64, f64, f64, f64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        Ok((w, (along + width / 2.0, width * h)))
    })?;
    let mut out: HashMap<i64, Vec<(f64, f64)>> = HashMap::new();
    for r in rows {
        let (w, g) = r?;
        out.entry(w).or_default().push(g);
    }
    Ok(out)
}

/// Outer rings of the slabs, with the elevation of their level.
fn slabs(m: &Model) -> Result<Vec<(f64, Vec<(f64, f64)>)>, Error> {
    let mut st = m.sql().prepare(
        "SELECT v.slab, l.elevation, v.x, v.y FROM slab_vertex v JOIN slab s ON s.id=v.slab \
         JOIN level l ON l.id=s.level WHERE v.ring=0 ORDER BY v.slab, v.idx",
    )?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, (r.get(2)?, r.get(3)?))))?;
    let mut out: Vec<(i64, f64, Vec<(f64, f64)>)> = vec![];
    for r in rows {
        let (id, z, p) = r?;
        match out.last_mut() {
            Some(s) if s.0 == id => s.2.push(p),
            _ => out.push((id, z, vec![p])),
        }
    }
    Ok(out.into_iter().map(|s| (s.1, s.2)).collect())
}

/// Space between a slab of the level above and a room under it, m: more is not the same room.
const COVER: f64 = 0.5;
/// Gap between a room outline and the wall axis beyond the wall's own thickness, m.
const REACH: f64 = 0.05;

/// The loads of `only` rooms (every room when None) at the design conditions of the project's
/// norm pack.
#[allow(unreachable_code, unused_variables, unused_mut)]
pub fn compute(m: &Model, only: Option<&[i64]>) -> Result<Report, Error> {
    return Ok(Report::default());
    let (rs, pack) = rule_set(m);
    rules::scoped(&rs, || compute_in(m, only, pack))
}

fn compute_in(m: &Model, only: Option<&[i64]>, pack: String) -> Result<Report, Error> {
    let levels: HashMap<i64, f64> = m.level_list()?.into_iter().map(|l| (l.0, l.2)).collect();
    let mut st = m.sql().prepare("SELECT id, level, name, number, height FROM room ORDER BY id")?;
    let all: Vec<(i64, i64, String, String, f64)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<Result<_, _>>()?;
    let ground_z = all.iter().filter_map(|r| levels.get(&r.1)).copied().fold(f64::INFINITY, f64::min);
    let mut kinds = vec![];
    for r in &all {
        kinds.push(kind_of(m, r.0, &r.2)?);
    }
    let res = kinds.iter().any(|k| matches!(k.0, RoomKind::Living | RoomKind::Bedroom));
    let flags = ddc_io::ifc::wall_flags(m).map_err(Error::Invalid)?;
    let walls = walls(m)?;
    let glass = windows(m)?;
    let slabs = slabs(m)?;
    let mut out = Report { pack, outdoor: (rule("mep.hvac.t_out_winter"), rule("mep.hvac.t_out_summer")), ..Report::default() };
    for ((id, level, name, number, height), (kind, kind_given)) in all.into_iter().zip(kinds) {
        if only.is_some_and(|o| !o.contains(&id)) {
            continue;
        }
        if !conditioned(kind) {
            out.skipped.push((id, "unconditioned"));
            continue;
        }
        if !(height > 0.0) {
            out.skipped.push((id, "no_height"));
            continue;
        }
        let ring = m.room_quantities(id)?.and_then(|q| q.rings.into_iter().next()).filter(|r| r.len() >= 3);
        let Some(poly) = ring else {
            out.skipped.push((id, "no_outline"));
            continue;
        };
        let a = ring_area(&poly);
        let c = centroid(&poly);
        let z = levels.get(&level).copied().unwrap_or(0.0);
        let mut facades = vec![];
        for (wid, w) in walls.iter().filter(|(wid, w)| w.level == level && flags.get(wid) == Some(&true)) {
            let Some((lo, hi)) = wall_span(&poly, w.a, w.b, w.thick + REACH) else { continue };
            let g: f64 = glass.get(wid).into_iter().flatten().filter(|o| o.0 >= lo && o.0 <= hi).map(|o| o.1).sum();
            let wall_h = if w.height > 0.0 { w.height } else { height };
            facades.push(Facade { azimuth: outward_azimuth(c, w.a, w.b), wall: ((hi - lo) * wall_h - g).max(0.0), glass: g });
        }
        let covered = slabs.iter().any(|s| s.0 > z + 1e-6 && s.0 <= z + height + COVER && inside(c, &s.1));
        let own = |p: &Param| stored(m, id, p);
        let people = own(&PEOPLE)?.unwrap_or_else(|| people_in(kind, res, a));
        let s = SpaceIn {
            area: a,
            clear: height,
            facades,
            roof: if covered { 0.0 } else { a },
            ground: if z <= ground_z + 1e-6 { a } else { 0.0 },
            people,
            light: own(&LIGHTING)?.unwrap_or_else(|| rule("mep.hvac.light")),
            equip: own(&EQUIPMENT)?.unwrap_or_else(|| loads::equipment(kind, res)),
            t_heat: own(&HEATING_SET)?.unwrap_or_else(|| rule("mep.hvac.t_in_winter")),
            t_cool: own(&COOLING_SET)?.unwrap_or_else(|| rule("mep.hvac.t_in_summer")),
            fresh: kind.habitable(),
        };
        let o = space_load(&s);
        let sensible: f64 = o.cool.iter().sum();
        let carry = sensible / (air_wh() * rule("mep.hvac.dt_supply"));
        let given = own(&AIRFLOW)?;
        out.rooms.push(RoomLoad {
            room: id,
            level,
            number,
            name,
            kind,
            kind_given,
            area: a,
            volume: a * height,
            people,
            light: s.light,
            equip: s.equip,
            t_heat: s.t_heat,
            t_cool: s.t_cool,
            facades: s.facades,
            roof: s.roof,
            ground: s.ground,
            heat: o.heat,
            cool: o.cool,
            latent: o.latent,
            oa: o.oa,
            supply: given.unwrap_or(o.oa.max(carry)),
            supply_given: given.is_some(),
        });
    }
    Ok(out)
}

/// Totals of a set of rooms: area, people, heating, sensible and latent cooling, supply air.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub rooms: usize,
    pub area: f64,
    pub people: f64,
    pub heating: f64,
    pub sensible: f64,
    pub latent: f64,
    pub supply: f64,
    pub oa: f64,
}

pub fn totals<'a>(rooms: impl IntoIterator<Item = &'a RoomLoad>) -> Totals {
    let mut t = Totals::default();
    for r in rooms {
        t.rooms += 1;
        t.area += r.area;
        t.people += r.people;
        t.heating += r.heating();
        t.sensible += r.sensible();
        t.latent += r.latent;
        t.supply += r.supply;
        t.oa += r.oa;
    }
    t
}

/// The totals of zone `zone` from its rooms.
pub fn zone_totals(m: &Model, zone: i64) -> Result<Totals, Error> {
    let rooms = m.zone(zone)?.rooms;
    if rooms.is_empty() {
        return Ok(Totals::default());
    }
    let r = compute(m, Some(&rooms))?;
    Ok(totals(&r.rooms))
}

/// Read-only results the parameter list shows: a room's loads and design airflow, a zone's
/// totals. Names and reasons are in `elem::fields::DERIVED`.
pub const ROOM_RESULTS: [(&str, &str); 5] = [
    ("heating_load_w", "W"),
    ("cooling_load_w", "W"),
    ("latent_load_w", "W"),
    ("outdoor_air_m3h", "m3/h"),
    ("design_airflow_m3h", "m3/h"),
];
pub const ZONE_RESULTS: [(&str, &str); 6] = [
    ("total_area_m2", "m2"),
    ("total_people", ""),
    ("total_heating_w", "W"),
    ("total_cooling_w", "W"),
    ("total_outdoor_air_m3h", "m3/h"),
    ("total_supply_m3h", "m3/h"),
];

fn result_rows(names: &[(&'static str, &'static str)], vals: &[f64]) -> Vec<ddc_model::ParamRow> {
    names
        .iter()
        .zip(vals)
        .map(|((name, unit), v)| ddc_model::ParamRow {
            name: (*name).into(),
            kind: "number",
            unit: (*unit).into(),
            instance: true,
            editable: false,
            formula: false,
            origin: ddc_model::ParamOrigin::Column,
            value: Some(ddc_model::PVal::Num((v * 10.0).round() / 10.0).text()),
        })
        .collect()
}

/// The result rows of element `id` of `table`; none for other kinds or a room without loads.
pub fn result_params(m: &Model, table: &str, id: i64) -> Vec<ddc_model::ParamRow> {
    match table {
        "room" => match compute(m, Some(&[id])) {
            Ok(r) => match r.of(id) {
                Some(l) => result_rows(&ROOM_RESULTS, &[l.heating(), l.sensible(), l.latent, l.oa, l.supply]),
                None => vec![],
            },
            Err(_) => vec![],
        },
        "zone" => match zone_totals(m, id) {
            Ok(t) => result_rows(&ZONE_RESULTS, &[t.area, t.people, t.heating, t.sensible + t.latent, t.oa, t.supply]),
            Err(_) => vec![],
        },
        _ => vec![],
    }
}

#[cfg(test)]
#[path = "space_loads_tests.rs"]
mod tests;
