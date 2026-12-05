// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `compute_loads`: heating and cooling loads per room and per zone of any model, drawn or
//! imported, by the generator's load code (`crate::space_loads`). Reads only.

use super::fmt::{self, Out};
use super::session::{Core, Done};
use crate::space_loads::{self as sl, RoomLoad, Totals};
use ddc_ai::CallCx;
use ddc_gen::project::mech::loads::{COOL_PARTS, HEAT_PARTS};
use serde_json::{json, Map, Value as J};

/// `room:12` or `12`: the id; other kinds are refused with what to give.
fn id_of(s: &str, word: &str) -> Result<i64, String> {
    let t = s.trim();
    let n = match t.split_once(':') {
        Some((w, n)) if w.trim() == word => n,
        Some(_) => return Err(format!("{} is not a {word}; give {word}:ID", fmt::text(t))),
        None => t,
    };
    n.trim().parse().map_err(|_| format!("bad {word} ref {}; give {word}:ID", fmt::text(t)))
}

fn parts(names: &[&str], v: &[f64]) -> J {
    let m: Map<String, J> = names.iter().zip(v).map(|(n, x)| (n.to_string(), fmt::num(x.round()))).collect();
    J::Object(m)
}

fn room_json(r: &RoomLoad) -> J {
    let (wall, glass): (f64, f64) = (r.facades.iter().map(|f| f.wall).sum(), r.facades.iter().map(|f| f.glass).sum());
    json!({
        "ref": format!("room:{}", r.room),
        "number": fmt::text(&r.number),
        "name": fmt::text(&r.name),
        "kind": r.kind.key(),
        "kind_from": if r.kind_given { "room" } else { "default office: set the room kind" },
        "area_m2": fmt::num(r.area),
        "people": fmt::num(r.people),
        "set_points_c": [fmt::num(r.t_heat), fmt::num(r.t_cool)],
        "heating_w": fmt::num(r.heating().round()),
        "cooling_sensible_w": fmt::num(r.sensible().round()),
        "cooling_latent_w": fmt::num(r.latent.round()),
        "outdoor_air_m3h": fmt::num(r.oa.round()),
        "supply_air_m3h": fmt::num(r.supply.round()),
        "supply_from": if r.supply_given { "room" } else { "computed" },
        "exterior_wall_m2": fmt::num(wall),
        "glass_m2": fmt::num(glass),
        "roof_m2": fmt::num(r.roof),
        "ground_m2": fmt::num(r.ground),
        "heating_parts_w": parts(&HEAT_PARTS, &r.heat),
        "cooling_parts_w": parts(&COOL_PARTS, &r.cool),
    })
}

fn totals_json(t: &Totals) -> J {
    json!({
        "rooms": t.rooms,
        "area_m2": fmt::num(t.area),
        "people": fmt::num(t.people),
        "heating_w": fmt::num(t.heating.round()),
        "cooling_sensible_w": fmt::num(t.sensible.round()),
        "cooling_latent_w": fmt::num(t.latent.round()),
        "outdoor_air_m3h": fmt::num(t.oa.round()),
        "supply_air_m3h": fmt::num(t.supply.round()),
    })
}

/// Which rooms: listed refs, a zone's rooms, a level's rooms, or every room.
fn scope(c: &Core, a: &J) -> Result<Option<Vec<i64>>, String> {
    let m = &c.ed.model;
    if let Some(list) = a["rooms"].as_array() {
        return list.iter().map(|r| id_of(r.as_str().ok_or("rooms: refs such as room:3")?, "room")).collect::<Result<_, _>>().map(Some);
    }
    if let Some(z) = a["zone"].as_str() {
        let id = id_of(z, "zone")?;
        return Ok(Some(m.zone(id).map_err(|e| e.to_string())?.rooms));
    }
    if let Some(l) = a["level"].as_i64() {
        let mut st = m.sql().prepare("SELECT id FROM room WHERE level=?1").map_err(|e| e.to_string())?;
        let ids = st.query_map([l], |r| r.get(0)).map_err(|e| e.to_string())?;
        return ids.collect::<Result<Vec<i64>, _>>().map(Some).map_err(|e| e.to_string());
    }
    Ok(None)
}

pub fn compute_loads(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let only = scope(c, a)?;
    let m = &c.ed.model;
    let rep = sl::compute(m, only.as_deref()).map_err(|e| e.to_string())?;
    if rep.rooms.is_empty() && rep.skipped.is_empty() {
        return Err("no rooms to compute: place rooms first (create_room), loads are per room".into());
    }
    let mut o = Out::new(c.max_chars);
    o.put("units", &json!({"load": "W", "air": "m3/h", "temperature": "C"}));
    o.put(
        "basis",
        &json!(match rep.pack.as_str() {
            "" => "built-in values: no norm pack chosen (norms_lookup sets one)".to_string(),
            p => format!("norm pack {p}"),
        }),
    );
    o.put("outdoor_c", &json!({"winter": fmt::num(rep.outdoor.0), "summer": fmt::num(rep.outdoor.1)}));
    o.put("total", &totals_json(&sl::totals(&rep.rooms)));
    let zones = m.zones().map_err(|e| e.to_string())?;
    let zl: Vec<J> = zones
        .iter()
        .filter_map(|(id, z)| {
            let rs: Vec<&RoomLoad> = rep.rooms.iter().filter(|r| z.rooms.contains(&r.room)).collect();
            if rs.is_empty() {
                return None;
            }
            let mut v = totals_json(&sl::totals(rs));
            v["ref"] = json!(format!("zone:{id}"));
            v["name"] = json!(fmt::text(&z.name));
            Some(v)
        })
        .collect();
    if !zl.is_empty() {
        o.list("zones", &zl);
    }
    let skipped: Vec<J> =
        rep.skipped.iter().map(|(id, why)| json!({"ref": format!("room:{id}"), "reason": why})).collect();
    if !skipped.is_empty() {
        o.list("skipped", &skipped);
    }
    let rooms: Vec<J> = rep.rooms.iter().map(room_json).collect();
    o.list("rooms", &rooms);
    o.put_own("note", &json!(NOTE));
    Ok(o.finish().into())
}

const NOTE: &str = "Design-day estimate by the generator's method: transmission, infiltration, sol-air, solar by facade azimuth, people, lighting, equipment. A room's own people, lighting_w_m2, equipment_w_m2, set points and supply_airflow_m3h (elem_set room:ID) win over the norm defaults. A licensed engineer checks the numbers.";

#[cfg(test)]
#[path = "loads_tool_tests.rs"]
mod tests;
