// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Building services tools: fixtures and devices from the library, networks routed by intent
//! (the AI names source, targets and system; the router builds), power from a panel with
//! circuits, and the panel schedule. Ids are the draft's: what one item placed, the next routes.

use super::fmt::{self, Out};
use super::mep_plan::{plan_of, MepOp};
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::{ElRef, IdOrNew, PlanOp};
use super::session::{Core, Done, Handler};
use super::tools_write::why_of;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_geom::component::PortSide;
use ddc_model::{
    CircuitIssue, CompSpec, DeviceSpec, MepPlanned, Model, NetReq, PanelSchedule, RouteFrom,
    SystemKind, ROUTE_VARIANTS,
};
use ddc_ui::Catalog;
use serde_json::{json, Value as J};

pub const HANDLERS: &[(&str, Handler)] = &[
    ("place_fixtures", place_fixtures),
    ("route_mep", route_mep),
    ("supply_fixtures", supply_fixtures),
    ("power_devices", power_devices),
    ("panel_schedule", panel_schedule),
    ("mate_connectors", mate_connectors),
    ("layout_services", super::services::layout_services),
];

/// Fixtures given by points per item at most.
const MAX_FIXTURES: usize = ddc_ai::limits::FIXTURES.us();
/// Fixtures the rules lay out (fill, furnish) per item at most.
const MAX_LAID_OUT: usize = ddc_ai::limits::FURNISH_FILL.us();
/// Riser offsets of the water and drain networks from the given point, m.
const RISER_STEP: [(SystemKind, f64); 3] = [
    (SystemKind::ColdWater, 0.0),
    (SystemKind::HotWater, 0.3),
    (SystemKind::Sanitary, -0.5),
];

fn title_of(a: &J, dflt: &str) -> String {
    let t = fmt::text(a["title"].as_str().unwrap_or_default());
    if t.is_empty() {
        dflt.to_string()
    } else {
        t
    }
}

/// `level`: an id, `level:ID` or a full name, as create_elements takes it.
fn level_of(c: &Core, a: &J) -> Result<i64, String> {
    super::tools_write::level_of(c, a, "level", c.view.level)
}

/// `comp:12`: the component id.
fn comp_of(s: &str) -> Result<i64, String> {
    let r = ElRef::parse(s).map_err(|e| e.0)?;
    match (r.cat.as_str(), r.id) {
        ("comp", IdOrNew::Id(id)) => Ok(id),
        _ => Err(format!(
            "{} is not a placed component such as comp:12",
            fmt::text(s)
        )),
    }
}

/// `comp:12/Cold`: component and connector (None: every connector that fits).
fn port_ref(s: &str) -> Result<(i64, Option<String>), String> {
    match s.split_once('/') {
        Some((c, n)) => Ok((comp_of(c)?, Some(n.trim().to_string()))),
        None => Ok((comp_of(s)?, None)),
    }
}

/// `{elem: "comp:12", connector: "Discharge"}`: the instance and the connector name.
fn mate_end(a: &J, k: &str) -> Result<(i64, String), String> {
    let e = &a[k];
    let comp = comp_of(
        e["elem"]
            .as_str()
            .ok_or_else(|| format!("{k}.elem must be a ref such as comp:12"))?,
    )?;
    let name = e["connector"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let name =
        name.ok_or_else(|| format!("{k}.connector must name a connector, e.g. Discharge"))?;
    Ok((comp, name.to_string()))
}

/// Plan: instance b moves and turns so its connector meets a's, axes opposed. Kind, system and
/// size must match; a size mismatch names the types that would fit.
fn mate_connectors(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let (ea, eb) = (mate_end(a, "a")?, mate_end(a, "b")?);
    c.ed.model
        .mate_solve((ea.0, &ea.1), (eb.0, &eb.1))
        .map_err(|e| e.to_string())?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Mate { a: ea, b: eb }))
}

pub fn kind_of(s: &str) -> Result<SystemKind, String> {
    let k = match s {
        "cold" | "cold_water" => SystemKind::ColdWater,
        "hot" | "hot_water" => SystemKind::HotWater,
        "waste" | "sanitary" | "sewage" => SystemKind::Sanitary,
        "heating" => SystemKind::Heating,
        "chilled_water" | "chw" => SystemKind::ChilledWater,
        "sprinkler" => SystemKind::Sprinkler,
        "medical_gas" | "medgas" => SystemKind::MedicalGas,
        "supply_air" => SystemKind::SupplyAir,
        "return_air" => SystemKind::ReturnAir,
        "exhaust_air" => SystemKind::ExhaustAir,
        "power" => SystemKind::Power,
        other => return Err(format!("unknown system kind {}", fmt::text(other))),
    };
    Ok(k)
}

fn default_name(k: SystemKind) -> &'static str {
    match k {
        SystemKind::ColdWater => "Cold water",
        SystemKind::HotWater => "Hot water",
        SystemKind::Sanitary => "Waste",
        SystemKind::Heating => "Heating",
        SystemKind::ChilledWater => "Chilled water",
        SystemKind::Sprinkler => "Sprinkler",
        SystemKind::SupplyAir => "Supply air",
        SystemKind::ReturnAir => "Return air",
        SystemKind::ExhaustAir => "Exhaust air",
        SystemKind::Power => "Power",
        SystemKind::MedicalGas => "Medical gas",
    }
}

/// Default system name of a route: the system of the run it starts at; a return pipe has its own
/// system beside the flow.
fn route_name(m: &Model, a: &J, kind: SystemKind, from: &RouteFrom) -> Result<String, String> {
    let name = default_name(kind);
    let err = |e: ddc_model::Error| e.to_string();
    let water = matches!(kind, SystemKind::Heating | SystemKind::ChilledWater);
    let side = match from {
        RouteFrom::Run(id) => {
            let sys = m.mep_run(*id).map_err(err)?.system;
            let own = m
                .mep_systems()
                .map_err(err)?
                .into_iter()
                .find(|s| s.id == sys && s.kind == kind);
            return Ok(own.map_or(name.to_string(), |s| s.name));
        }
        RouteFrom::Port { .. } if water => m.mep_route_side(kind, from, name).map_err(err)?,
        RouteFrom::Riser { .. } if water => {
            let to: Vec<J> = a["to"].as_array().cloned().unwrap_or_default();
            m.mep_ports_side(kind, &listed(&to, &[])?).map_err(err)?
        }
        _ => None,
    };
    Ok(match side {
        Some(PortSide::Outlet) => format!("{name} return"),
        _ => name.to_string(),
    })
}

/// Target connectors: listed refs, or every fitting one on the level (in a room).
fn targets(m: &Model, a: &J, level: i64, kind: SystemKind) -> Result<Vec<(i64, String)>, String> {
    let room = a["room"].as_str();
    let fit = m
        .mep_targets(level, kind, room)
        .map_err(|e| e.to_string())?;
    let Some(list) = a["to"].as_array() else {
        return Ok(fit);
    };
    listed(list, &fit)
}

/// Targets of a route: as `targets`, on the side the route serves. Connectors named one by one
/// are taken as named.
fn route_targets(m: &Model, a: &J, level: i64, req: &NetReq) -> Result<Vec<(i64, String)>, String> {
    let list = a["to"].as_array();
    let named = |r: &J| r.as_str().is_some_and(|s| s.contains('/'));
    if list.is_some_and(|l| l.iter().all(named)) {
        return listed(list.unwrap_or(&vec![]), &[]);
    }
    let room = a["room"].as_str();
    let one = |room: Option<&str>| {
        m.mep_route_targets(level, req.kind, room, &req.from, &req.name)
            .map_err(|e| e.to_string())
    };
    // several rooms come comma-separated; a name that itself holds a comma is tried whole first
    let fit = match (one(room), room) {
        (Ok(fit), _) => fit,
        (Err(_), Some(r)) if r.contains([',', ';']) => {
            let mut all: Vec<(i64, String)> = vec![];
            for part in r.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
                for t in one(Some(part))? {
                    if !all.contains(&t) {
                        all.push(t);
                    }
                }
            }
            all
        }
        (Err(e), _) => return Err(e),
    };
    match list {
        None => Ok(fit),
        Some(l) => listed(l, &fit),
    }
}

/// The refs of `to`: a component without a connector stands for its connectors in `fit`.
fn listed(list: &[J], fit: &[(i64, String)]) -> Result<Vec<(i64, String)>, String> {
    let mut out = vec![];
    for r in list {
        let (comp, conn) = port_ref(r.as_str().ok_or("to: refs must be text")?)?;
        match conn {
            Some(n) => out.push((comp, n)),
            None => out.extend(fit.iter().filter(|t| t.0 == comp).cloned()),
        }
    }
    Ok(out)
}

fn metrics_json(p: &MepPlanned) -> J {
    let m = &p.metrics;
    json!({
        "variant": m.variant,
        "runs": m.runs,
        "length_m": fmt::num(m.length),
        "elbows": m.elbows,
        "tees": m.tees,
        "sleeves": m.sleeves,
        "slab_holes": m.holes,
        "clashes": m.clashes,
        "z_min": fmt::num(m.z_min),
        "z_max": fmt::num(m.z_max),
        "min_slope_pct": m.min_slope.map(fmt::num),
        "failed": m.failed.iter().map(|f| format!("comp:{}/{}", f.0, f.1)).collect::<Vec<_>>(),
        "bad_cuts": &m.bad_cuts,
        "circuits": p.build.circuits.len(),
        "critical_pa": m.critical_pa.map(fmt::num),
        "critical_to": m.critical_to.as_ref().map(|f| format!("comp:{}/{}", f.0, f.1)),
        "outdoors_m": fmt::num(m.outdoors),
        "low_duct_m": fmt::num(m.low),
        "riser_shift_m": m.riser_shift.map(|(x, y)| json!([fmt::num(x), fmt::num(y)])),
    })
}

/// Connectors left unconnected that get an entry of their own in a reply.
const MISSED_APART: usize = 8;
/// Connectors named in the one entry of more.
const MISSED_NAMED: usize = 24;

/// What the chosen variant connects: "n of m connectors", and each one it does not, with why.
fn receipt_json(to: &[(i64, String)], failed: &[(i64, String)], fixed: bool) -> (J, Vec<J>) {
    let n = to.iter().filter(|t| !failed.contains(t)).count();
    // many missed ones share one entry: a line for each would push the reply over its size
    let names: Vec<String> = failed
        .iter()
        .map(|f| format!("comp:{}/{}", f.0, f.1))
        .collect();
    let names = match names.len() > MISSED_APART {
        true => vec![format!(
            "{}{}",
            names[..names.len().min(MISSED_NAMED)].join(", "),
            if names.len() > MISSED_NAMED {
                format!(", {} more", names.len() - MISSED_NAMED)
            } else {
                String::new()
            }
        )],
        false => names,
    };
    let missed = names
        .into_iter()
        .map(|to| {
            json!({
                "to": to,
                "why": "no way to it clear of columns, beams, doors, windows, equipment and other runs was found; it stays unconnected. Route it alone, try another variant, or move it",
            })
        })
        .collect();
    let size = if fixed {
        "the fixed size_mm up to each"
    } else {
        "each at its own size, reducers next to them"
    };
    (
        json!(format!("{n} of {} connectors, {size}", to.len())),
        missed,
    )
}

/// The numbers the routes follow: the country, its rules for these kinds and their sources.
fn rules_json(m: &ddc_model::Model, kinds: &[SystemKind]) -> J {
    let Ok(p) = m.mep_profile() else {
        return J::Null;
    };
    let mut rules: Vec<J> = vec![];
    for r in kinds.iter().flat_map(|k| p.brief(*k)) {
        let status = if p.claim(&r.key).is_some() {
            "enforced"
        } else {
            "advice"
        };
        let v = json!({"rule": r.key, "by_size": r.table, "source": r.cite(), "status": status});
        if !rules.contains(&v) {
            rules.push(v);
        }
    }
    let mut out = json!({"country": p.id, "rules": rules});
    if !p.national {
        out["notice"] = json!(match p.asked.as_str() {
            "" => "no country chosen: international base, no national code is claimed".to_string(),
            c => format!(
                "no services profile for {c}: international base, no national code is claimed"
            ),
        });
    }
    out
}

fn added(c: &mut Core, a: &J, title: String, op: MepOp, cx: &CallCx<'_>) -> Result<J, String> {
    let r = c.add_item(title, why_of(a), PlanOp::Mep(op), cx.actor)?;
    Ok(json!({"item": r.0, "changes": {"created": r.1 .0, "changed": r.1 .1, "deleted": r.1 .2}}))
}

const PLACE_FORM: &str = "give one of items (points), fill (an even grid in rooms: sprinklers, lights, diffusers) or furnish (furniture by room use)";

/// `level: "all"`: the tool runs on every storey with rooms, one plan item each, and the reply
/// has a line per storey: the named keys of its reply, or why nothing was drawn there. Refused
/// only when no storey took anything.
fn each_level(
    c: &mut Core,
    a: &J,
    cx: &CallCx<'_>,
    title: &str,
    keep: &[&str],
    one: Handler,
) -> Result<Done, String> {
    if !a["level"]
        .as_str()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("all"))
    {
        return one(c, a, cx);
    }
    let q = "SELECT l.id, l.name FROM level l WHERE EXISTS(SELECT 1 FROM room r WHERE r.level=l.id) ORDER BY l.elevation, l.id";
    let levels: Vec<(i64, String)> = {
        let mut st = c.ed.model.sql().prepare(q).map_err(|e| e.to_string())?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    if levels.is_empty() {
        return Err(CmdError::wire(
            ErrorCode::NotFound,
            "level all: no level has rooms; make them (author_scene, place_rooms) or name a level",
        ));
    }
    let (mut list, mut first, mut done) = (vec![], None, 0);
    for (id, name) in levels {
        let mut b = a.clone();
        b["level"] = json!(id);
        b["title"] = json!(format!("{}, {name}", title_of(a, title)));
        match one(c, &b, cx) {
            Ok(d) => {
                done += 1;
                let r: J = serde_json::from_str(&d.reply.text).unwrap_or_default();
                let mut o = json!({"level": name});
                for k in keep {
                    match &r[*k] {
                        J::Null => {}
                        J::Array(v) if v.is_empty() => {}
                        v => o[*k] = v.clone(),
                    }
                }
                list.push(o);
            }
            Err(e) => {
                list.push(json!({"level": name, "refused": fmt::clip(&CmdError::from_text(&e).message, LEVEL_WHY)}));
                first.get_or_insert(e);
            }
        }
    }
    if let (0, Some(e)) = (done, first) {
        return Err(e);
    }
    let mut out = Out::new(c.max_chars);
    out.put("levels_done", &json!(done));
    out.list("levels", &list);
    Ok(out.finish().into())
}

/// Characters of a storey's refusal in the reply for all storeys.
const LEVEL_WHY: usize = 240;

fn place_fixtures(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    each_level(
        c,
        a,
        cx,
        "Place fixtures",
        &["item", "placed", "rooms_done", "rooms", "warnings"],
        place_on_level,
    )
}

fn place_on_level(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let dl = level_of(c, a)?;
    let known = super::fam_find::known(&c.ed.model, crate::complib::user_dir().as_deref());
    let given = ["items", "fill", "furnish"]
        .into_iter()
        .filter(|k| !a[*k].is_null())
        .collect::<Vec<_>>();
    let (generated, rooms) = match given.as_slice() {
        ["items"] => (None, vec![]),
        ["fill"] => {
            let (v, n) = super::furnish_tool::fill(&c.ed.model, &known, dl, &a["fill"])?;
            (Some(v), n)
        }
        ["furnish"] => {
            let (v, n) = super::furnish_tool::furnish(&c.ed.model, &known, dl, &a["furnish"])?;
            (Some(v), n)
        }
        _ => return Err(CmdError::wire(ErrorCode::InvalidArgs, PLACE_FORM)),
    };
    let rooms_json: Vec<J> = rooms
        .iter()
        .map(super::furnish_tool::RoomNote::json)
        .collect();
    let items: &[J] = match &generated {
        Some(v) if v.is_empty() => {
            return Err(CmdError::wire(
                ErrorCode::NoEffect,
                format!("nothing fits: {}", J::from(rooms_json)),
            ));
        }
        Some(v) => v,
        None => a["items"].as_array().ok_or("items must be a list")?,
    };
    // rows around a table or along a wall become their items; generated layouts keep their own spacing
    let laid;
    let items: &[J] = if generated.is_some() {
        items
    } else {
        laid = super::place_fit::expand(&c.ed.model, &known, items)?;
        &laid
    };
    let mut clear: std::collections::HashMap<(i64, bool), super::place_fit::Clear> =
        Default::default();
    let mut on_walls: std::collections::HashMap<i64, Option<super::place_fit::WallSlot>> =
        Default::default();
    type Fit = (Option<super::furnish_tool::Size>, super::place_fit::Foot);
    let mut fits: std::collections::HashMap<(String, String), Fit> = Default::default();
    let levels = c.ed.model.level_list().map_err(|e| e.to_string())?;
    // a large call counts its items on the task card and stops at Cancel
    let prog = super::tool_progress::current(&c.tools_now);
    if let Some(p) = &prog {
        p.set_total(items.len() as u64);
    }
    let (most, more) = if generated.is_some() {
        (MAX_LAID_OUT, "; name fewer rooms per call")
    } else {
        (MAX_FIXTURES, "")
    };
    if items.is_empty() || items.len() > most {
        return Err(format!("items: 1 to {most}, here {}{more}", items.len()));
    }
    let mut hosts = Hosts::default();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    let mut specs = vec![];
    let mut unhosted: Vec<String> = vec![];
    for (i, o) in items.iter().enumerate() {
        use ddc_geom::component::Hosting;
        if let Some(p) = &prog {
            if p.is_cancelled() {
                return Err(CmdError::wire(
                    ErrorCode::InvalidArgs,
                    format!("stopped at item {i} of {}: nothing was placed", items.len()),
                ));
            }
            p.set(i as u64);
        }
        let (family, ty) = match fixture_type(&known, o, generated.is_some()) {
            Ok((f, t, note)) => {
                if let Some(n) = note.filter(|n| !unhosted.contains(n)) {
                    unhosted.push(n);
                }
                (f, t)
            }
            // a piece the rules know and this library lacks leaves the rest standing
            Err(e) if generated.is_some() => {
                if !unhosted.contains(&e) {
                    unhosted.push(e);
                }
                continue;
            }
            Err(e) => return Err(e),
        };
        *counts.entry(family.clone()).or_default() += 1;
        let at = o["at"].as_array().ok_or("at must be [x, y] or [x, y, z]")?;
        let n = |i: usize| at.get(i).and_then(J::as_f64).filter(|v| v.is_finite());
        let (mut x, mut y) = (n(0).ok_or("at: x")?, n(1).ok_or("at: y")?);
        let level = o["level"].as_i64().unwrap_or(dl);
        if !levels.iter().any(|l| l.0 == level) {
            return Err(format!("no level {level}"));
        }
        // the size and plan box of a type are worked out once per call
        let (size, ft) = fits
            .entry((family.clone(), ty.clone()))
            .or_insert_with(|| {
                let s = super::furnish_tool::size_of(&known, &family, Some(ty.as_str())).ok();
                let f = super::place_fit::foot_of(&known, &family, &ty, s.as_ref());
                (s, f)
            })
            .clone();
        let fam_hosting = known
            .iter()
            .find(|k| k.fam.name == family)
            .map(|k| k.fam.hosting);
        let tag = |e: String| format!("item {i} ({family}): {e}");
        let mut turn = None;
        if let (Some(how), Some(s)) = (o["snap"].as_str(), &size) {
            let (p, r) =
                super::place_fit::snap(&c.ed.model, level, how, (x, y), s, &ft).map_err(tag)?;
            (x, y, turn) = (p.0, p.1, r);
        }
        if !o["face"].is_null() {
            turn =
                Some(super::place_fit::face(&c.ed.model, level, &o["face"], (x, y)).map_err(tag)?);
        }
        let mut place = CompSpec::at(level, 0, x, y);
        // z is above the level: the level's elevation is added when the fixture is placed
        place.at.2 = n(2).unwrap_or(0.0);
        place.rotation = match o["rotation_deg"].as_f64() {
            Some(d) => d.to_radians(),
            None => turn.unwrap_or(0.0),
        };
        let host_wall = super::place_fit::wall_ref(&o["host"]).ok().flatten();
        // a face family goes where it is put: on a wall it touches, at the ceiling when lifted to it, else on the floor
        let hosting = match (fam_hosting, o["host"].as_str()) {
            (Some(Hosting::Face), Some("floor")) => Some(Hosting::Floor),
            (Some(Hosting::Face), Some("ceiling")) => Some(Hosting::Ceiling),
            (Some(Hosting::Face), Some(_)) if host_wall.is_some() || o["host"] == "wall" => {
                Some(Hosting::Wall)
            }
            (Some(Hosting::Face), _) => {
                let ceil = super::furnish_tool::ceiling_z(&c.ed.model, level, (x, y));
                if super::place_fit::wall_near(
                    &c.ed.model,
                    level,
                    (x, y),
                    super::place_fit::FACE_WALL,
                )
                .is_some()
                {
                    Some(Hosting::Wall)
                } else if n(2).is_some_and(|z| z >= ceil - 0.3) {
                    Some(Hosting::Ceiling)
                } else {
                    Some(Hosting::Floor)
                }
            }
            (h, _) => h,
        };
        let ceiling_free = matches!(hosting, Some(Hosting::Ceiling));
        let on_wall = matches!(hosting, Some(Hosting::Wall));
        if on_wall {
            let facing = o["facing"]
                .as_array()
                .and_then(|f| Some((f.first()?.as_f64()?, f.get(1)?.as_f64()?)));
            // a wall item turns with its wall: face, snap and facing turns are plan angles
            if o["rotation_deg"].is_null() || facing.is_some() {
                place.rotation = 0.0;
            }
            on_nearest_wall(&c.ed.model, &family, &mut place, host_wall, facing)?;
            // a face family is drawn round its insertion point: its back goes on the wall face, not into the wall
            if matches!(fam_hosting, Some(Hosting::Face)) && ft.lo.1 < 0.0 {
                let side = if place.at.1 < 0.0 { -1.0 } else { 1.0 };
                place.at.1 += side * -ft.lo.1;
            }
        }
        // a floor or ceiling family sits on the slab or ceiling under its point, as the tool places it
        match hosting {
            Some(ddc_geom::component::Hosting::Floor) => {
                match hosts.under(&c.ed.model, "slab", level, (x, y)) {
                    Some(id) => place.host = ddc_model::CompHost::Floor(id),
                    None if hosts.any(&c.ed.model, "slab", level) => {
                        unhosted.push(no_host(&family, "slab", level, (x, y)))
                    }
                    None => {}
                }
            }
            Some(ddc_geom::component::Hosting::Ceiling) => {
                match hosts.under(&c.ed.model, "ceiling", level, (x, y)) {
                    Some(id) => place.host = ddc_model::CompHost::Ceiling(id),
                    None => {
                        if hosts.any(&c.ed.model, "ceiling", level) {
                            unhosted.push(no_host(&family, "ceiling", level, (x, y)));
                        }
                        // a ceiling family with no ceiling and no z hangs at the room's ceiling height, not on the floor
                        if let Some(d) = o["drop"].as_f64() {
                            place
                                .values
                                .push(("Drop".into(), ddc_geom::component::Value::Num(d)));
                        }
                        if ceiling_free && n(2).is_none() {
                            place.at.2 = o["free_z"].as_f64().unwrap_or_else(|| {
                                super::furnish_tool::ceiling_z(&c.ed.model, level, (x, y))
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        // a listed item keeps clear of walls, door swings, what stands there and the items before it
        if generated.is_none() && o["overlap"] != true {
            if let ddc_model::CompHost::Wall(wid) = place.host {
                if let Some(what) = super::place_fit::opening_hit(
                    &c.ed.model,
                    wid,
                    super::place_fit::span(place.at.0, place.rotation, &ft),
                    place.at.2,
                ) {
                    return Err(CmdError::wire(ErrorCode::InvalidArgs, tag(format!("it would hang in {what}; move at along the wall, or set overlap true to keep it"))));
                }
                // two wall items clash where they share the face and the height
                if let Some(slot) = on_walls
                    .entry(wid)
                    .or_insert_with(|| super::place_fit::WallSlot::of(&c.ed.model, wid))
                {
                    let (r, z0, z1) =
                        slot.body(place.at.0, place.at.1, place.rotation, place.at.2, &ft);
                    if let Some(what) = slot.hit(&r, z0, z1) {
                        let spot = match slot.free_at(
                            &c.ed.model,
                            place.at.0,
                            place.at.1,
                            place.rotation,
                            place.at.2,
                            &ft,
                        ) {
                            Some(p) => format!(
                                "the nearest free spot is at [{}, {}]: place it there",
                                p.0, p.1
                            ),
                            None => "no free spot on this wall within 3 m".to_string(),
                        };
                        return Err(CmdError::wire(ErrorCode::InvalidArgs, tag(format!("on wall:{wid} it overlaps {what}; {spot}, or set overlap true to keep it"))));
                    }
                    slot.add(format!("item {i}"), r, z0, z1);
                }
            } else {
                let cl = clear.entry((level, ceiling_free)).or_insert_with(|| {
                    super::place_fit::Clear::of(&c.ed.model, level, ceiling_free)
                });
                let r = super::place_fit::rect((x, y), &ft, place.rotation);
                if let Some(h) = cl.hit(&r) {
                    let spot = match cl.free_spot((x, y), &ft, place.rotation) {
                        Some(p) => format!(
                            "the nearest free spot is at [{}, {}]: place it there",
                            p.0, p.1
                        ),
                        None => "no free spot within 3 m: clear the room or pick another one"
                            .to_string(),
                    };
                    let what = &h.what;
                    // a body reaching into a wall or a door swing is placed and named, as the hand tools place it;
                    // a point in a wall, or two bodies in one place, is refused
                    let in_wall = cl.in_wall((x, y));
                    if h.soft && in_wall.is_none() {
                        unhosted.push(tag(format!(
                            "at [{x:.3}, {y:.3}] its body reaches into {what}; {spot}"
                        )));
                    } else {
                        let what = in_wall.filter(|_| h.soft).unwrap_or_else(|| what.clone());
                        return Err(CmdError::wire(
                            ErrorCode::InvalidArgs,
                            tag(format!("at [{x:.3}, {y:.3}] it overlaps {what}; {spot}, or set overlap true to keep it")),
                        ));
                    }
                }
                cl.add(format!("item {i}"), r);
            }
        }
        let system = match o["system"].as_str() {
            None => None,
            Some(s) => match ElRef::parse(s).map_err(|e| e.0)?.id {
                IdOrNew::Id(id) => Some(id),
                IdOrNew::New(_) => return Err("system: a system already in the draft".into()),
            },
        };
        specs.push(DeviceSpec {
            family,
            ty,
            place,
            system,
            flow: o["flow"].as_f64(),
        });
    }
    if specs.is_empty() {
        return Err(format!("nothing to place: {}", unhosted.join("; ")));
    }
    let before: i64 = max_comp(&c.ed.model)?;
    let mut o = added(c, a, title_of(a, "Place fixtures"), MepOp::Place(specs), cx)?;
    let after: i64 = max_comp(&c.ed.model)?;
    o["created"] = json!(((before + 1)..=after)
        .map(|i| format!("comp:{i}"))
        .collect::<Vec<_>>());
    let made: Vec<(String, i64)> = ((before + 1)..=after)
        .map(|i| ("comp".to_string(), i))
        .collect();
    let mut warn = super::tools_write::placement_warnings(&c.ed.model, made);
    warn.extend(unhosted);
    let mut out = Out::new(c.max_chars);
    for (k, v) in o.as_object().into_iter().flatten() {
        out.put(k, v);
    }
    if generated.is_some() {
        out.put("placed", &json!(counts));
        let whole = rooms.iter().filter(|r| r.note.is_none()).count();
        out.put("rooms_done", &json!(format!("{whole} of {}", rooms.len())));
        // a storey of many rooms: the rooms with something left out are the ones to read
        let many = rooms.len() > ROOMS_LISTED;
        let list: Vec<J> = rooms
            .iter()
            .zip(&rooms_json)
            .filter(|(r, _)| !many || r.note.is_some())
            .map(|(_, j)| j.clone())
            .collect();
        out.list("rooms", &list);
    }
    Ok(super::tools_write::with_warnings(
        out.finish().into(),
        &warn,
    ))
}

fn no_host(family: &str, table: &str, level: i64, at: (f64, f64)) -> String {
    format!(
        "{family} has no host: no {table} of level {level} holds [{}, {}], so it was placed free; give at inside a {table}, or create the {table} first and place it again",
        at.0, at.1
    )
}

/// Rooms listed one by one in a reply; with more, only those with a note.
const ROOMS_LISTED: usize = 12;

type Outlines = Vec<(i64, Vec<Vec<ddc_geom::V2>>)>;

/// The slabs and ceilings fixtures stand on or hang from, each level read once per call.
#[derive(Default)]
pub(super) struct Hosts(std::collections::HashMap<(&'static str, i64), Outlines>);

impl Hosts {
    fn of(&mut self, m: &Model, table: &'static str, level: i64) -> &Outlines {
        self.0
            .entry((table, level))
            .or_insert_with(|| outlines(m, table, level))
    }

    /// A level with no slab (or ceiling) at all has nothing to host on: the fixture is placed free, unremarked.
    fn any(&mut self, m: &Model, table: &'static str, level: i64) -> bool {
        !self.of(m, table, level).is_empty()
    }

    /// The first slab or ceiling of the level whose outline holds the point.
    pub(super) fn under(
        &mut self,
        m: &Model,
        table: &'static str,
        level: i64,
        at: (f64, f64),
    ) -> Option<i64> {
        let p = ddc_geom::v2(at.0, at.1);
        self.of(m, table, level)
            .iter()
            .find(|(_, rs)| crate::mass_tools::inside_rings(rs, p))
            .map(|x| x.0)
    }
}

fn outlines(m: &Model, table: &str, level: i64) -> Outlines {
    let ids: Vec<i64> = {
        let Ok(mut st) = m.sql().prepare(&format!(
            "SELECT id FROM {table} WHERE level=?1 ORDER BY id"
        )) else {
            return vec![];
        };
        let Ok(rows) = st.query_map([level], |r| r.get(0)) else {
            return vec![];
        };
        rows.filter_map(Result::ok).collect()
    };
    let rings = |id: i64| -> Vec<Vec<(f64, f64)>> {
        if table == "slab" {
            return m.slab_rings(id).unwrap_or_default();
        }
        let q = "SELECT x, y FROM ceiling_vertex WHERE ceiling=?1 AND ring=0 ORDER BY idx";
        let Ok(mut st) = m.sql().prepare(q) else {
            return vec![];
        };
        let Ok(rows) = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))) else {
            return vec![];
        };
        vec![rows.filter_map(Result::ok).collect()]
    };
    ids.into_iter()
        .map(|id| {
            (
                id,
                rings(id)
                    .iter()
                    .map(|r| r.iter().map(|q| ddc_geom::v2(q.0, q.1)).collect())
                    .collect(),
            )
        })
        .collect()
}

const NEAR_SHOWN: usize = 8;
/// How far from a wall's axis a wall-hung fixture's point may be and still find its wall, m.
const WALL_REACH: f64 = 1.5;

/// A wall-hung fixture given by a plan point: hosted on the nearest wall of its level, straight
/// or curved, against the face on the point's side and facing into that side. `facing`: only a
/// straight wall that runs across this way.
fn on_nearest_wall(
    m: &Model,
    family: &str,
    place: &mut CompSpec,
    only: Option<i64>,
    facing: Option<(f64, f64)>,
) -> Result<(), String> {
    let (x, y) = (place.at.0, place.at.1);
    let walls = super::place_fit::walls(m, place.level);
    let across = |w: &super::place_fit::Wall| {
        let (a, b) = (w.a, w.b);
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        facing.is_none_or(|f| {
            w.bulge == 0.0 && ((b.0 - a.0) * f.0 + (b.1 - a.1) * f.1).abs() < 0.1 * l
        })
    };
    let near = walls
        .iter()
        .filter(|w| only.is_none_or(|id| w.id == id) && across(w))
        .map(|w| (w, w.foot((x, y))))
        .min_by(|p, q| p.1 .2.total_cmp(&q.1 .2))
        .filter(|w| w.1 .2 <= WALL_REACH);
    let Some((w, (along, left, _))) = near else {
        return Err(CmdError::wire(
            ErrorCode::InvalidArgs,
            format!("{} hangs on a wall and no wall of its level is within {WALL_REACH} m of [{x}, {y}]: give at next to a wall", fmt::text(family)),
        ));
    };
    let (id, thick) = (&w.id, w.thick);
    let side = if left < 0.0 { -1.0 } else { 1.0 };
    place.host = ddc_model::CompHost::Wall(*id);
    place.at = (along, side * thick / 2.0, place.at.2);
    if side < 0.0 {
        place.rotation += std::f64::consts::PI;
    }
    Ok(())
}

/// The refusal of a family name nothing answers to, with the names near it.
pub(super) fn no_family(known: &[super::fam_find::Known], want: &str) -> String {
    use super::fam_find::Named;
    if let Named::Is(k) | Named::Near(k) = super::fam_find::named(known, want) {
        return super::fam_find::use_instead(want, k);
    }
    let low = want.trim().to_lowercase();
    let names: Vec<&str> = known.iter().map(|k| k.fam.name.as_str()).collect();
    let mut near: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| {
            low.split_whitespace()
                .any(|w| w.len() > 2 && n.to_lowercase().contains(w))
        })
        .take(NEAR_SHOWN)
        .collect();
    if near.is_empty() {
        near.extend(ddc_ai::schema::closest_name(want, &names));
    }
    let hint = if near.is_empty() {
        "family_find searches by words".to_string()
    } else {
        format!("there is {}", near.join(", "))
    };
    format!("no library family {}; {hint}", fmt::text(want))
}

/// Family and type of a fixture, and a note when a type left out was chosen of several: the
/// family's first. A name that is not there is refused with the names that are.
/// `laid`: the rules lay the piece out and take its first type; a call names one itself.
fn fixture_type(
    known: &[super::fam_find::Known],
    o: &J,
    laid: bool,
) -> Result<(String, String, Option<String>), String> {
    let want = o["family"].as_str().ok_or("family must be text")?;
    let low = want.trim().to_lowercase();
    let by_name = || match super::fam_find::named(known, want) {
        super::fam_find::Named::Is(k) => Some(k),
        _ => None,
    };
    let Some(k) = known
        .iter()
        .find(|k| k.fam.name.trim().to_lowercase() == low)
        .or_else(by_name)
    else {
        return Err(no_family(known, want));
    };
    let types: Vec<&str> = if k.types.is_empty() {
        k.fam.types.iter().map(|t| t.name.as_str()).collect()
    } else {
        k.types.iter().map(|t| t.1.as_str()).collect()
    };
    let (ty, note) = match (o["type"].as_str(), types.as_slice()) {
        (Some(t), _) => (t, None),
        (None, []) => return Err(format!("{} has no type", k.fam.name)),
        (None, [one]) => (*one, None),
        (None, l) if !laid => {
            let l: Vec<&str> = l.iter().copied().take(NEAR_SHOWN).collect();
            return Err(format!(
                "give type: {} has several types, one of: {}",
                k.fam.name,
                l.join(", ")
            ));
        }
        (None, [first, rest @ ..]) => {
            let others: Vec<&str> = rest.iter().copied().take(NEAR_SHOWN).collect();
            (
                *first,
                Some(format!(
                    "{}: type {first} taken, none was given; others: {}",
                    k.fam.name,
                    others.join(", ")
                )),
            )
        }
    };
    Ok((k.fam.name.clone(), ty.to_string(), note))
}

fn max_comp(m: &Model) -> Result<i64, String> {
    m.last_component().map_err(|e| e.to_string())
}

const RISER_FORM: &str =
    "args.from.riser must be [x, y] in metres, such as {\"riser\": [0.2, 0.2]}";
/// Largest pipe or duct size route_mep takes, mm.
const MAX_SIZE_MM: f64 = 5000.0;
const MAX_SLOPE_PCT: f64 = 50.0;

fn from_of(m: &Model, a: &J) -> Result<RouteFrom, String> {
    let f = &a["from"];
    if let Some(r) = f["shaft"].as_str() {
        // a riser up the middle of the shaft: the services climb inside it
        let e = ElRef::parse(r).map_err(|e| e.0)?;
        let id = match (e.cat.as_str(), e.id) {
            ("shaft", IdOrNew::Id(id)) => id,
            _ => return Err("from.shaft: a placed shaft such as shaft:3".into()),
        };
        let ring = m.shaft(id).map_err(|e| e.to_string())?.ring;
        if ring.is_empty() {
            return Err(format!("shaft {id} has no outline"));
        }
        let n = ring.len() as f64;
        return Ok(RouteFrom::Riser {
            x: ring.iter().map(|p| p.0).sum::<f64>() / n,
            y: ring.iter().map(|p| p.1).sum::<f64>() / n,
        });
    }
    if let Some(p) = f["port"].as_str() {
        let (comp, conn) = port_ref(p)?;
        let connector = conn.ok_or("from.port needs a connector: comp:12/Main")?;
        return Ok(RouteFrom::Port { comp, connector });
    }
    if let Some(r) = f["riser"].as_array() {
        let n = |i: usize| r.get(i).and_then(J::as_f64).filter(|v| v.is_finite());
        return Ok(RouteFrom::Riser {
            x: n(0).ok_or(RISER_FORM)?,
            y: n(1).ok_or(RISER_FORM)?,
        });
    }
    if let Some(r) = f["run"].as_str() {
        let e = ElRef::parse(r).map_err(|e| e.0)?;
        if let IdOrNew::Id(id) = e.id {
            return Ok(RouteFrom::Run(id));
        }
    }
    Err("from needs one of port, riser, run, shaft".into())
}

/// A route of `level` that climbs to the level above or higher: the words that say so.
fn past_storey(m: &Model, level: i64, z_max: Option<f64>) -> Result<Option<String>, String> {
    let Some(z) = z_max.filter(|z| z.is_finite()) else {
        return Ok(None);
    };
    let (_, top) = m.storey_band(level).map_err(|e| e.to_string())?;
    Ok((z > top + 0.01).then(|| {
        format!(
            "the route climbs to {} m, past the level above at {} m: a target sits too high (place_fixtures z is above the level, default 0); run_checks off_level lists it",
            fmt::num(z),
            fmt::num(top)
        )
    }))
}

fn route_mep(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let kind = kind_of(a["kind"].as_str().ok_or("kind must be text")?)?;
    let level = level_of(c, a)?;
    let from = from_of(&c.ed.model, a)?;
    let name = match a["system"].as_str() {
        Some(n) => n.to_string(),
        None => route_name(&c.ed.model, a, kind, &from)?,
    };
    // checked before the targets, so a bad number is named and not hidden behind them
    if let Some(s) = a.get("size_mm").filter(|v| !v.is_null()) {
        if !s.as_f64().is_some_and(|s| s > 0.0 && s <= MAX_SIZE_MM) {
            return Err(CmdError::wire(ErrorCode::InvalidArgs, format!("size_mm is a diameter or width in millimetres, above 0 and at most {MAX_SIZE_MM}; leave it out to size by flow")));
        }
    }
    if let Some(s) = a.get("slope_pct").filter(|v| !v.is_null()) {
        if !s
            .as_f64()
            .is_some_and(|s| (0.0..=MAX_SLOPE_PCT).contains(&s))
        {
            return Err(CmdError::wire(
                ErrorCode::InvalidArgs,
                format!("slope_pct is a fall in percent, 0 to {MAX_SLOPE_PCT} (2 is 2 %)"),
            ));
        }
    }
    let mut req = NetReq::new(&name, kind, level, from);
    req.to = route_targets(&c.ed.model, a, level, &req)?;
    if req.to.is_empty() {
        let k = fmt::text(a["kind"].as_str().unwrap_or_default());
        return Err(CmdError::wire(
            ErrorCode::NotFound,
            format!(
                "nothing to route to: no fixture or device on level {level} has a free {k} connector. Place fixtures with connectors first (place_fixtures), or name the targets in to; then route again"
            ),
        ));
    }
    if let (RouteFrom::Port { comp, .. }, true) = (&req.from, a["to"].is_null()) {
        // the source device's other connectors are no targets of its own network
        req.to.retain(|t| t.0 != *comp);
        if req.to.is_empty() {
            return Err(CmdError::wire(
                ErrorCode::NotFound,
                "nothing to route to: the only connectors of that system are the source device's own. Place the fixtures it serves first (place_fixtures), or name the targets in to",
            ));
        }
    }
    if let (RouteFrom::Run(id), None) = (&req.from, a["system"].as_str()) {
        let m = &c.ed.model;
        let start = m.mep_run(*id).map_err(|e| e.to_string())?.system;
        let all = m.mep_systems().map_err(|e| e.to_string())?;
        if let Some(s) = all.into_iter().find(|s| s.id == start) {
            req.name = s.name;
        }
    }
    req.size = a["size_mm"].as_f64().map(|s| pipe_dn_of_od(req.kind, s));
    req.rect = a["shape"].as_str() == Some("rect");
    if let Some(s) = a["slope_pct"].as_f64() {
        req.slope = s;
    }
    if let Some(f) = a["friction_pa_m"].as_f64() {
        if !(f > 0.0 && f.is_finite()) {
            return Err("friction_pa_m must be positive".into());
        }
        req.friction = Some(f);
    }
    if let Some(t) = a["insulation_mm"].as_f64() {
        if !(t >= 0.0 && t.is_finite()) {
            return Err("insulation_mm must be non-negative".into());
        }
        req.insulation = t / 1000.0;
    }
    if let Some(p) = a["plenum"].as_array() {
        match (p.first().and_then(J::as_f64), p.get(1).and_then(J::as_f64)) {
            (Some(lo), Some(hi)) if hi > lo => req.plenum = Some((lo, hi)),
            _ => return Err("plenum: [ceiling_z, top_z] with top above ceiling".into()),
        }
    }
    let variants =
        c.ed.model
            .mep_plan_variants(&req)
            .map_err(|e| crate::elem::mep::explain(&e))?;
    let pick = match a["variant"].as_u64() {
        Some(v) if (v as usize) < ROUTE_VARIANTS => v as usize,
        Some(_) => return Err(format!("variant: 0 to {}", ROUTE_VARIANTS - 1)),
        None => (0..variants.len())
            .min_by(|x, y| {
                variants[*x]
                    .metrics
                    .score()
                    .total_cmp(&variants[*y].metrics.score())
            })
            .unwrap_or(0),
    };
    req.variant = pick;
    let high = past_storey(
        &c.ed.model,
        level,
        variants.get(pick).map(|v| v.metrics.z_max),
    )?;
    let list: Vec<J> = variants.iter().map(metrics_json).collect();
    let failed = variants
        .get(pick)
        .map_or(&[][..], |v| &v.metrics.failed[..]);
    let receipt = receipt_json(&req.to, failed, req.size.is_some());
    let title = title_of(a, &format!("Route {name}"));
    let o = added(
        c,
        a,
        title,
        MepOp::Route {
            reqs: vec![req],
            named: !a["to"].is_null(),
        },
        cx,
    )?;
    let mut out = Out::new(c.max_chars);
    out.put("item", &o["item"]);
    out.put("changes", &o["changes"]);
    out.put("chosen", &json!(pick));
    out.put("connected", &receipt.0);
    if !receipt.1.is_empty() {
        out.put("not_connected", &J::from(receipt.1));
    }
    if let Some(w) = high {
        out.put_text("warning", &w);
    }
    out.put("rules", &rules_json(&c.ed.model, &[kind]));
    out.put(
        "criteria",
        &json!([
            "0 shortest",
            "1 fewest fittings",
            "2 along grid axes, fewest crossings"
        ]),
    );
    out.list("variants", &list);
    Ok(out.finish().into())
}

fn supply_fixtures(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_of(c, a)?;
    let r = a["riser"].as_array().ok_or("riser must be [x, y]")?;
    let n = |i: usize| r.get(i).and_then(J::as_f64).filter(|v| v.is_finite());
    let (x, y) = (n(0).ok_or("riser: x")?, n(1).ok_or("riser: y")?);
    let wanted: Vec<SystemKind> = match a["systems"].as_array() {
        None => RISER_STEP.iter().map(|s| s.0).collect(),
        Some(l) => l
            .iter()
            .map(|s| kind_of(s.as_str().unwrap_or_default()))
            .collect::<Result<_, _>>()?,
    };
    let mut reqs = vec![];
    for (kind, dx) in RISER_STEP {
        if !wanted.contains(&kind) {
            continue;
        }
        let mut q = NetReq::new(
            default_name(kind),
            kind,
            level,
            RouteFrom::Riser { x: x + dx, y },
        );
        q.to = targets(&c.ed.model, a, level, kind)?;
        if let Some(s) = a["slope_pct"].as_f64() {
            q.slope = s;
        }
        if !q.to.is_empty() {
            reqs.push(q);
        }
    }
    if reqs.is_empty() {
        return Err(CmdError::wire(
            ErrorCode::NotFound,
            "no fixture connectors of these systems on the level: place sanitary ware first (place_fixtures furnish), or leave the level out",
        ));
    }
    let all: Vec<(i64, String)> = reqs.iter().flat_map(|q| q.to.iter().cloned()).collect();
    let kinds: Vec<SystemKind> = reqs.iter().map(|q| q.kind).collect();
    let op = MepOp::Route {
        reqs,
        named: !a["to"].is_null(),
    };
    let p = plan_of(&c.ed.model, &op).map_err(|e| e.0)?;
    let m = metrics_json(&p);
    let receipt = receipt_json(&all, &p.metrics.failed, false);
    let o = added(c, a, title_of(a, "Supply fixtures"), op, cx)?;
    let mut out = Out::new(c.max_chars);
    out.put("item", &o["item"]);
    out.put("changes", &o["changes"]);
    out.put("connected", &receipt.0);
    if !receipt.1.is_empty() {
        out.put("not_connected", &J::from(receipt.1));
    }
    out.put("rules", &rules_json(&c.ed.model, &kinds));
    out.put("metrics", &m);
    Ok(out.finish().into())
}

fn power_devices(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // sizes circuits from code tables on its own: behind the regional switch
    if !super::mep_gate::is_on_now(&c.ed.model) {
        return Err(super::mep_gate::refused("power_devices"));
    }
    let level = level_of(c, a)?;
    let mut devices = targets(&c.ed.model, a, level, SystemKind::Power)?;
    let panel = comp_of(
        a["panel"]
            .as_str()
            .ok_or("panel must be a ref such as comp:5")?,
    )?;
    devices.retain(|d| d.0 != panel);
    if devices.is_empty() {
        return Err(CmdError::wire(
            ErrorCode::NotFound,
            "no power connectors to feed on the level: place lights and sockets first (place_fixtures fill), or leave the level out",
        ));
    }
    let fed = devices.clone();
    let variant = a["variant"]
        .as_u64()
        .unwrap_or(0)
        .min(ROUTE_VARIANTS as u64 - 1) as usize;
    let op = MepOp::Power {
        panel,
        devices,
        level,
        variant,
    };
    let p = plan_of(&c.ed.model, &op).map_err(|e| e.0)?;
    let m = metrics_json(&p);
    let receipt = receipt_json(&fed, &p.metrics.failed, false);
    let stood: Vec<i64> =
        c.ed.model
            .circuits(None)
            .map_err(|e| e.to_string())?
            .iter()
            .map(|c| c.id)
            .collect();
    let thin_before = too_thin(&c.ed.model)?;
    let o = added(c, a, title_of(a, "Power devices"), op, cx)?;
    let sched =
        c.ed.model
            .panel_schedule(panel)
            .map_err(|e| e.to_string())?;
    let mut issues: std::collections::BTreeMap<&str, usize> = Default::default();
    for i in sched.rows.iter().flat_map(|r| &r.issues) {
        *issues.entry(i.key()).or_default() += 1;
    }
    let mut out = Out::new(c.max_chars);
    out.put("item", &o["item"]);
    out.put("changes", &o["changes"]);
    out.put("panel", &json!(format!("comp:{panel}")));
    out.put("connected", &receipt.0);
    if !receipt.1.is_empty() {
        out.put("not_connected", &J::from(receipt.1));
    }
    if !issues.is_empty() {
        out.put("issues", &json!(issues));
    }
    out.put("metrics", &m);
    out.list("circuits", &schedule_json(&sched));
    // cables that stood and no longer hold beside the new ones: named, never resized here
    let thinned: Vec<String> = too_thin(&c.ed.model)?
        .into_iter()
        .filter(|t| stood.contains(&t.0) && !thin_before.iter().any(|b| b.0 == t.0))
        .map(|t| t.1)
        .collect();
    if !thinned.is_empty() {
        out.put("now_too_thin", &J::from(thinned));
    }
    if sched.rows.iter().any(|r| r.grouped > 1) {
        let rules = c.ed.model.cable_rules().map_err(|e| e.to_string())?;
        let std = c.ed.model.elec_standard().map_err(|e| e.to_string())?;
        let circuits =
            c.ed.model
                .circuits(Some(panel))
                .map_err(|e| e.to_string())?;
        let most = sched.rows.iter().map(|r| r.grouped).max().unwrap_or(1);
        let counted = circuits
            .iter()
            .any(|x| ddc_model::grouped_by_count(&rules, std, &x.spec, most));
        out.put(
            "cable_grouping",
            &J::from(if counted { COUNTED_NOTE } else { GROUPING_NOTE }),
        );
    }
    if by_model(&c.ed.model, panel)? {
        out.put("cable_currents", &J::from(ddc_model::CABLE_MODEL_NOTE));
    }
    Ok(out.finish().into())
}

/// What the currents of circuits sharing a run assume.
const GROUPING_NOTE: &str = "circuits sharing a run: each judged at its breaker rating, its neighbours by the heat of their own section at their design current; to be confirmed by an electrical engineer";

const COUNTED_NOTE: &str = "circuits sharing a run: counted by their number with the project's own grouping factors; to be confirmed by an electrical engineer";

/// Circuits whose cable is too thin among those it runs with: id, and what to say of it.
fn too_thin(m: &ddc_model::Model) -> Result<Vec<(i64, String)>, String> {
    let mut out = vec![];
    for c in m.circuits(None).map_err(|e| e.to_string())? {
        let r = m.circuit_report(&c).map_err(|e| e.to_string())?;
        for i in &r.issues {
            if let CircuitIssue::Shared { section, .. } = i {
                let needs = section.map_or_else(
                    || "no section of the list holds it".to_string(),
                    |s| format!("{} mm2 would hold it", fmt::num(s)),
                );
                out.push((
                    r.id,
                    format!(
                        "circuit {} of comp:{}: {} mm2, {needs}",
                        r.name,
                        c.spec.panel,
                        fmt::num(r.cable)
                    ),
                ));
            }
        }
    }
    Ok(out)
}

/// Whether a cable current of the panel comes from the thermal model.
fn by_model(m: &ddc_model::Model, panel: i64) -> Result<bool, String> {
    let rules = m.cable_rules().map_err(|e| e.to_string())?;
    let std = m.elec_standard().map_err(|e| e.to_string())?;
    let cs = m.circuits(Some(panel)).map_err(|e| e.to_string())?;
    Ok(cs.iter().any(|c| {
        ddc_model::current_source(&rules, std, &c.spec) == ddc_model::CurrentSource::Model
    }))
}

fn schedule_json(s: &PanelSchedule) -> Vec<J> {
    s.rows
        .iter()
        .map(|r| {
            json!({
                "number": r.number, "name": r.name, "kind": r.kind.name(),
                "devices": r.devices, "load_w": fmt::num(r.load), "current_a": fmt::num(r.current),
                "breaker_a": fmt::num(r.breaker), "cable_mm2": fmt::num(r.cable),
                "length_m": fmt::num(r.length), "drop_pct": fmt::num(r.drop),
                "issues": r.issues.iter().map(CircuitIssue::key).collect::<Vec<_>>(),
                "rules_failed": r.rules.iter().filter(|f| !f.ok).map(|f| f.rule).collect::<Vec<_>>(),
                "rule_notes": r.rules.iter().filter_map(|f| f.note.clone()).collect::<Vec<_>>(),
                "x0_estimated": r.x0_estimated,
                "load_type": r.load_type, "conductor": r.conductor.name(),
                "rcd": r.rcd, "cable_type": r.cable_type,
            })
        })
        .collect()
}

/// The panel schedule as a table in the catalog's language: header and rows.
pub fn schedule_table(cat: &Catalog, s: &PanelSchedule) -> (Vec<String>, Vec<Vec<String>>) {
    let head = [
        "number", "name", "kind", "devices", "load", "current", "breaker", "cable", "length",
        "drop", "cos_phi", "laying", "ambient", "grouped", "issues",
    ]
    .iter()
    .map(|k| cat.t(&format!("mep.sched.{k}")))
    .collect();
    let mut rows: Vec<Vec<String>> = s
        .rows
        .iter()
        .map(|r| {
            let issues: Vec<String> = r
                .issues
                .iter()
                .map(|i| {
                    let args = i.args();
                    let a: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    cat.tf(i.key(), &a)
                })
                .chain(r.x0_estimated.then(|| cat.t("mep.sched.x0_estimated")))
                .chain(r.rules.iter().filter_map(|f| f.note.clone()))
                .collect();
            vec![
                r.number.to_string(),
                r.name.clone(),
                cat.t(&format!("mep.sched.kind.{}", r.kind.name())),
                r.devices.to_string(),
                format!("{:.0}", r.load),
                format!("{:.1}", r.current),
                format!("{:.0}", r.breaker),
                format!("{:.1}", r.cable),
                format!("{:.1}", r.length),
                format!("{:.2}", r.drop),
                format!("{}", r.cos_phi),
                r.laying.clone(),
                format!("{}", r.ambient_c),
                r.grouped.to_string(),
                issues.join("; "),
            ]
        })
        .collect();
    rows.push(vec![
        cat.t("mep.sched.total"),
        String::new(),
        String::new(),
        s.rows.iter().map(|r| r.devices).sum::<usize>().to_string(),
        format!("{:.0}", s.load),
        format!("{:.1}", s.current),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    ]);
    (head, rows)
}

fn panel_schedule(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let panel = comp_of(
        a["panel"]
            .as_str()
            .ok_or("panel must be a ref such as comp:5")?,
    )?;
    let s =
        c.ed.model
            .panel_schedule(panel)
            .map_err(|e| e.to_string())?;
    if s.rows.is_empty() {
        return Err(format!("comp:{panel} feeds no circuits"));
    }
    let lang = ddc_ui::Lang::from_code(a["lang"].as_str().unwrap_or(cx.lang));
    let (head, rows) = schedule_table(&Catalog::new(lang), &s);
    let mut out = Out::new(c.max_chars);
    out.put("panel", &json!(format!("comp:{panel}")));
    out.put("load_w", &json!(fmt::num(s.load)));
    out.put("current_a", &json!(fmt::num(s.current)));
    out.put(
        "phase_current_a",
        &json!(s.phases.iter().map(|p| fmt::num(*p)).collect::<Vec<_>>()),
    );
    out.list("circuits", &schedule_json(&s));
    if by_model(&c.ed.model, panel)? {
        out.put("cable_currents", &J::from(ddc_model::CABLE_MODEL_NOTE));
    }
    out.put("table", &json!({"head": head, "rows": rows}));
    if a["diagram"].as_bool() == Some(true) {
        let d = ddc_model::SingleLine::from_schedule(&s);
        out.put("connections", &json!(d.connections()));
        out.put("diagram_svg", &json!(d.to_svg()));
    }
    Ok(out.finish().into())
}

#[cfg(test)]
#[path = "mep_tools_tests.rs"]
mod tests;

/// A plastic pipe named by its outside diameter (110 mm soil pipe) is the DN of that size;
/// a size that is a DN itself stays.
fn pipe_dn_of_od(kind: ddc_geom::mep::SystemKind, size: f64) -> f64 {
    use ddc_geom::mep::{Domain, PipeMaterial};
    if kind.domains() != [Domain::Pipe] {
        return size;
    }
    let all: Vec<_> = PipeMaterial::ALL
        .into_iter()
        .flat_map(|m| m.sizes())
        .collect();
    if all.iter().any(|p| (f64::from(p.dn) - size).abs() < 0.5) {
        return size;
    }
    all.iter()
        .find(|p| (p.od * 1000.0 - size).abs() < 0.6)
        .map_or(size, |p| f64::from(p.dn))
}

#[cfg(test)]
mod od_tests {
    use super::pipe_dn_of_od;
    use ddc_geom::mep::SystemKind;

    #[test]
    fn a_110_mm_soil_pipe_is_dn100_and_a_duct_keeps_its_size() {
        // UQ drain_slope: size_mm 110 was refused, the nearest DN being 125
        let waste = SystemKind::Sanitary;
        assert_eq!(pipe_dn_of_od(waste, 110.0), 100.0);
        assert_eq!(pipe_dn_of_od(waste, 100.0), 100.0);
        assert_eq!(pipe_dn_of_od(SystemKind::SupplyAir, 110.0), 110.0);
    }
}
