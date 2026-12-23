// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Tools for what only the hand reached: room separators and zones, locking a parameter and
//! marking assistant values verified, railings and ramps along a path, keynotes and phases.
//! Each is one plan item that runs the model call the hand command runs (`tools/room_sep.rs`,
//! `tools/zone.rs`, `shell/prop_rows.rs`, `value_src_ui.rs`, `tools/railing.rs`, `tools/ramp.rs`,
//! `annot_tags.rs`, `phase_ui.rs`), so the tool and the hand cannot drift apart. Lengths are
//! metres, slopes percent, angles degrees. Elements are named by reference (`wall:5`), as the
//! draft holds them.

use super::modify_cmds::{add_op, bad, finite, level_arg};
use super::modify_plan::{cat_of_table, ToolAct, ToolStep};
use super::plan::{CompileCx, PlanError, PlanOp};
use super::session::{Core, Done, Handler};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{
    Model, RailingHost, RailingSpec, RampSpec, SepSpec, TagHost, ZoneSpec, KEYNOTE_TABLES,
    PARAM_CATEGORIES, PHASED, ZONE_KINDS,
};
use serde_json::{json, Value as J};

type Made = super::modify_plan::Made;

pub const HANDLERS: &[(&str, Handler)] = &[
    ("add_room_separator", add_room_separator),
    ("edit_zones", edit_zones),
    ("verify_values", verify_values),
    ("add_railing", add_railing),
    ("add_ramp", add_ramp),
    ("edit_keynotes", edit_keynotes),
    ("edit_phases", edit_phases),
];

/// What a tool asks for; every id is fixed already, as the draft holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum CoverOp {
    RoomSep {
        level: i64,
        a: (f64, f64),
        b: (f64, f64),
    },
    ZoneAdd {
        name: String,
        rooms: Vec<i64>,
        kind: Option<String>,
    },
    /// `kind`: `None` leaves it, `Some(None)` clears it.
    ZoneEdit {
        id: i64,
        name: Option<String>,
        rooms: Option<Vec<i64>>,
        kind: Option<Option<String>>,
    },
    ZoneDelete {
        id: i64,
    },
    Lock {
        cells: Vec<(String, i64, String)>,
        on: bool,
    },
    Verify {
        cells: Vec<(String, i64, String)>,
        at: i64,
    },
    /// `both`: a stair railing on both edges (the spec's host names the stair).
    Railing {
        spec: RailingSpec,
        both: bool,
    },
    Ramp(RampSpec),
    Keynote {
        code: String,
        text: Option<String>,
    },
    KeynoteAssign {
        items: Vec<(String, i64)>,
        code: Option<String>,
    },
    KeynoteTag {
        hosts: Vec<(i64, TagHost)>,
        leader: bool,
    },
    PhaseAdd {
        name: String,
        after: Option<i64>,
    },
    PhaseRename {
        id: i64,
        name: String,
    },
    PhaseSet {
        items: Vec<(String, i64)>,
        created: Option<i64>,
        demolished: Option<Option<i64>>,
    },
}

// ---------- argument helpers ----------

fn no_effect(why: String) -> String {
    CmdError::wire(ErrorCode::NoEffect, why)
}

fn not_found(why: String) -> String {
    CmdError::wire(ErrorCode::NotFound, why)
}

fn flag(a: &J, k: &str, default: bool) -> Result<bool, String> {
    match &a[k] {
        J::Null => Ok(default),
        v => v.as_bool().ok_or_else(|| bad(k, "needs true or false")),
    }
}

/// An optional number in a range, with the unit named in the refusal.
fn ranged(a: &J, k: &str, unit: &str, lo: f64, hi: f64) -> Result<Option<f64>, String> {
    if a[k].is_null() {
        return Ok(None);
    }
    match finite(&a[k]) {
        Some(x) if x > lo && x <= hi => Ok(Some(x)),
        _ => Err(bad(
            k,
            &format!("needs a number above {lo} and at most {hi} in {unit}"),
        )),
    }
}

fn text_arg(a: &J, k: &str, max: usize) -> Result<Option<String>, String> {
    match &a[k] {
        J::Null => Ok(None),
        v => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() && s.chars().count() <= max => Ok(Some(s.to_string())),
            _ => Err(bad(k, &format!("needs text of 1 to {max} characters"))),
        },
    }
}

fn word<'a>(a: &'a J, k: &str, allowed: &[&'a str]) -> Result<&'a str, String> {
    let w = a[k]
        .as_str()
        .map(str::trim)
        .ok_or_else(|| bad(k, &format!("needs one of {}", allowed.join(", "))))?;
    allowed.iter().find(|x| **x == w).copied().ok_or_else(|| {
        bad(
            k,
            &format!(
                "{} is not one of {}",
                super::fmt::text(w),
                allowed.join(", ")
            ),
        )
    })
}

fn level_or_current(c: &Core, a: &J) -> Result<i64, String> {
    if a["level"].is_null() {
        Ok(c.ed.level)
    } else {
        level_arg(c, a, "level")
    }
}

fn xy(a: &J, k: &str) -> Result<(f64, f64), String> {
    let v: Option<Vec<f64>> = a[k].as_array().and_then(|x| x.iter().map(finite).collect());
    match v.as_deref() {
        Some([x, y]) => Ok((*x, *y)),
        _ => Err(bad(k, "needs [x, y] in metres")),
    }
}

/// Points `[x, y]` (or `[x, y, z]` with `z_ok`), 2 to 500.
fn points(a: &J, k: &str, z_ok: bool) -> Result<Vec<(f64, f64, f64)>, String> {
    let list = a[k].as_array().ok_or_else(|| {
        bad(
            k,
            "needs a list of points in metres, such as [[0, 0], [4, 0]]",
        )
    })?;
    if list.len() < 2 || list.len() > 500 {
        return Err(bad(
            k,
            &format!("needs 2 to 500 points, got {}", list.len()),
        ));
    }
    let mut out = Vec::with_capacity(list.len());
    for (i, p) in list.iter().enumerate() {
        let v: Option<Vec<f64>> = p.as_array().and_then(|x| x.iter().map(finite).collect());
        match v.as_deref() {
            Some([x, y]) => out.push((*x, *y, 0.0)),
            Some([x, y, z]) if z_ok => out.push((*x, *y, *z)),
            _ => {
                let why = if z_ok {
                    "needs [x, y] or [x, y, z] in metres"
                } else {
                    "needs [x, y] in metres"
                };
                return Err(bad(&format!("{k}[{i}]"), why));
            }
        }
    }
    Ok(out)
}

fn exists(m: &Model, table: &str, id: i64) -> bool {
    m.sql()
        .query_row(
            &format!("SELECT count(*) FROM {table} WHERE id=?1"),
            [id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        > 0
}

/// The table a reference word names.
fn table_of(cat: &str) -> Option<&'static str> {
    Some(match cat {
        "wall" => "wall",
        "door" | "window" | "opening" => "opening",
        "floor" | "slab" => "slab",
        "roof" => "roof",
        "ceiling" => "ceiling",
        "column" | "col" => "col",
        "beam" => "beam",
        "comp" | "component" => "comp",
        "room" => "room",
        "stair" => "stair",
        "railing" => "railing",
        "ramp" => "ramp",
        "zone" => "zone",
        "curtain" | "curtain_wall" => "curtain_wall",
        "shaft" => "shaft",
        "mep" | "mep_run" => "mep_run",
        _ => return None,
    })
}

fn ref_of(table: &str, id: i64) -> String {
    format!("{}:{id}", cat_of_table(table))
}

/// One reference such as `wall:5` of an existing element: (table, id).
fn one_ref(
    c: &Core,
    s: &str,
    path: &str,
    allowed: &dyn Fn(&str) -> bool,
    what: &str,
) -> Result<(&'static str, i64), String> {
    let (cat, id) = super::qspatial::parse_ref(s.trim()).map_err(|e| bad(path, &e))?;
    let table = table_of(cat).filter(|t| allowed(t)).ok_or_else(|| {
        bad(
            path,
            &format!(
                "{} is not a kind this tool takes; {what}",
                super::fmt::text(cat)
            ),
        )
    })?;
    if !exists(&c.ed.model, table, id) {
        return Err(not_found(format!("no element {cat}:{id}")));
    }
    Ok((table, id))
}

/// A list of references, 1 to `max`, of the kinds `allowed` accepts.
fn refs_arg(
    c: &Core,
    a: &J,
    k: &str,
    max: usize,
    allowed: &dyn Fn(&str) -> bool,
    what: &str,
) -> Result<Vec<(&'static str, i64)>, String> {
    let list = a[k]
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= max)
        .ok_or_else(|| {
            bad(
                k,
                &format!("needs 1 to {max} references such as wall:5; {what}"),
            )
        })?;
    let mut out: Vec<(&'static str, i64)> = vec![];
    for (i, r) in list.iter().enumerate() {
        let path = format!("{k}[{i}]");
        let s = r
            .as_str()
            .ok_or_else(|| bad(&path, "needs a reference such as wall:5"))?;
        let one = one_ref(c, s, &path, allowed, what)?;
        if !out.contains(&one) {
            out.push(one);
        }
    }
    Ok(out)
}

/// The tables whose rows carry project parameters.
fn has_params(t: &str) -> bool {
    PARAM_CATEGORIES.iter().any(|c| c.1 == t)
}

fn param_kinds() -> String {
    let mut names: Vec<&str> = PARAM_CATEGORIES.iter().map(|c| c.0).collect();
    names.dedup();
    format!("the kinds with parameters are: {}", names.join(", "))
}

/// The JSON answer with one more field at its end (the order of its keys stays).
fn put(mut done: Done, key: &str, value: J) -> Done {
    let t = done.reply.text.trim_end().to_string();
    if let Some(head) = t.strip_suffix('}') {
        done.reply.text = format!("{head},\"{key}\":{value}}}");
    }
    done
}

/// The refs the answer lists under `created`.
fn created_of(d: &Done) -> Vec<String> {
    serde_json::from_str::<J>(&d.reply.text)
        .ok()
        .and_then(|j| j["created"].as_array().cloned())
        .map(|l| {
            l.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn id_of(created: &[String], cat: &str) -> Option<i64> {
    created.iter().find_map(|r| {
        r.strip_prefix(&format!("{cat}:"))
            .and_then(|n| n.parse().ok())
    })
}

fn round(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

fn path_len(p: &[(f64, f64)]) -> f64 {
    p.windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum()
}

// ---------- room separators and zones ----------

/// `add_room_separator`: a segment that closes a room where there is no wall.
pub fn add_room_separator(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_or_current(c, a)?;
    let (from, to) = (xy(a, "from")?, xy(a, "to")?);
    let len = (from.0 - to.0).hypot(from.1 - to.1);
    if len < 0.01 {
        return Err(bad("to", "needs a point at least 0.01 m from `from`"));
    }
    let done = add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::Cover(CoverOp::RoomSep {
            level,
            a: from,
            b: to,
        })),
    )?;
    let made = created_of(&done);
    let seps: Vec<J> = c
        .ed
        .model
        .room_seps(level)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, s)| {
            json!({"ref": format!("room_sep:{id}"), "from": [s.a.0, s.a.1], "to": [s.b.0, s.b.1],
                   "length_m": round((s.a.0 - s.b.0).hypot(s.a.1 - s.b.1)), "new": made.contains(&format!("room_sep:{id}"))})
        })
        .collect();
    let rooms =
        c.ed.model
            .sql()
            .query_row("SELECT count(*) FROM room WHERE level=?1", [level], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0);
    Ok(put(
        put(done, "separators", J::from(seps)),
        "rooms_on_level",
        json!(rooms),
    ))
}

fn room_ids(c: &Core, a: &J, k: &str) -> Result<Vec<i64>, String> {
    let rooms = refs_arg(
        c,
        a,
        k,
        500,
        &|t| t == "room",
        "a zone groups rooms, room:5",
    )?;
    let mut ids: Vec<i64> = rooms.iter().map(|r| r.1).collect();
    ids.sort_unstable();
    Ok(ids)
}

fn zone_arg(c: &Core, a: &J) -> Result<i64, String> {
    let zones = c.ed.model.zones().map_err(|e| e.to_string())?;
    let s = a["zone"]
        .as_str()
        .map(str::trim)
        .ok_or_else(|| bad("zone", "needs zone:ID or the zone's name"))?;
    let hit = match s.strip_prefix("zone:") {
        Some(n) => n
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|id| zones.iter().any(|z| z.0 == *id)),
        None => zones.iter().find(|z| z.1.name == s).map(|z| z.0),
    };
    hit.ok_or_else(|| {
        let names: Vec<String> = zones
            .iter()
            .map(|z| format!("zone:{} {}", z.0, z.1.name))
            .collect();
        not_found(format!(
            "no zone {}; the zones are: {}",
            super::fmt::text(s),
            if names.is_empty() {
                "none".into()
            } else {
                names.join(", ")
            }
        ))
    })
}

fn zone_json(m: &Model, id: i64) -> J {
    match m.zone(id) {
        Ok(z) => json!({
            "ref": format!("zone:{id}"), "name": z.name,
            "kind": m.zone_kind(id).ok().flatten(),
            "rooms": z.rooms.iter().map(|r| format!("room:{r}")).collect::<Vec<_>>(),
            "area_m2": round(m.zone_area(id).unwrap_or(0.0)),
        }),
        Err(_) => json!({"ref": format!("zone:{id}"), "missing": true}),
    }
}

/// `edit_zones`: a zone of rooms: create it, change its name, rooms or kind, or delete it.
pub fn edit_zones(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let action = word(a, "action", &["create", "update", "delete"])?;
    let kind = match a["kind"].as_str() {
        None if a["kind"].is_null() => None,
        Some("none") => Some(None),
        _ => Some(Some({
            let mut allowed: Vec<&str> = ZONE_KINDS.to_vec();
            allowed.push("none");
            word(a, "kind", &allowed)?.to_string()
        })),
    };
    let name = text_arg(a, "name", 80)?;
    let op = match action {
        "create" => {
            let rooms = room_ids(c, a, "rooms")?;
            for r in &rooms {
                if let Some(z) = c.ed.model.zone_of_room(*r).map_err(|e| e.to_string())? {
                    let why = format!("room:{r} is in zone:{z} already; a room belongs to one zone, take it out with edit_zones update");
                    return Err(CmdError::wire(ErrorCode::Conflict, why));
                }
            }
            let name = match name {
                Some(n) => n,
                None => format!(
                    "Zone {}",
                    c.ed.model
                        .next_zone_number("Zone")
                        .map_err(|e| e.to_string())?
                ),
            };
            CoverOp::ZoneAdd {
                name,
                rooms,
                kind: kind.flatten(),
            }
        }
        "update" => {
            let id = zone_arg(c, a)?;
            let rooms = if a["rooms"].is_null() {
                None
            } else {
                Some(room_ids(c, a, "rooms")?)
            };
            if name.is_none() && rooms.is_none() && kind.is_none() {
                return Err(bad(
                    "action",
                    "update needs at least one of name, rooms, kind",
                ));
            }
            if let Some(rs) = &rooms {
                for r in rs {
                    if let Some(z) =
                        c.ed.model
                            .zone_of_room(*r)
                            .map_err(|e| e.to_string())?
                            .filter(|z| *z != id)
                    {
                        return Err(CmdError::wire(
                            ErrorCode::Conflict,
                            format!("room:{r} is in zone:{z} already; a room belongs to one zone"),
                        ));
                    }
                }
            }
            CoverOp::ZoneEdit {
                id,
                name,
                rooms,
                kind,
            }
        }
        _ => CoverOp::ZoneDelete {
            id: zone_arg(c, a)?,
        },
    };
    let touched = match &op {
        CoverOp::ZoneEdit { id, .. } | CoverOp::ZoneDelete { id } => Some(*id),
        _ => None,
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Cover(op)))?;
    let id = touched.or_else(|| id_of(&created_of(&done), "zone"));
    let zone = match (action, id) {
        ("delete", Some(id)) => json!({"ref": format!("zone:{id}"), "deleted": true}),
        (_, Some(id)) => zone_json(&c.ed.model, id),
        _ => J::Null,
    };
    Ok(put(done, "zone", zone))
}

// ---------- locks and verification ----------

fn cell_json(t: &str, id: i64, name: &str, locked: bool) -> J {
    json!({"ref": ref_of(t, id), "param": name, "locked": locked})
}

/// `set_value_source` with `refs` and `lock`: lock (or unlock) one parameter value on elements: no
/// AI edit, import or bulk edit writes a locked value, and the edit that would says so.
pub fn lock_param(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let rows = refs_arg(c, a, "refs", 200, &has_params, &param_kinds())?;
    let name = text_arg(a, "name", 80)?.ok_or_else(|| bad("name", "needs the parameter name"))?;
    let def =
        c.ed.model
            .param_by_name(&name)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                let known: Vec<String> =
                    c.ed.model
                        .params()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|d| d.spec.name)
                        .collect();
                not_found(format!(
                    "no parameter {}; the project parameters are: {}",
                    super::fmt::text(&name),
                    if known.is_empty() {
                        "none (add_param makes one)".into()
                    } else {
                        known.join(", ")
                    }
                ))
            })?;
    let on = flag(a, "lock", true)?;
    let name = def.spec.name;
    let todo: Vec<(String, i64, String)> = rows
        .iter()
        .filter(|(t, id)| c.ed.model.param_locked(t, *id, &name).unwrap_or(false) != on)
        .map(|(t, id)| (t.to_string(), *id, name.clone()))
        .collect();
    if todo.is_empty() {
        let state = if on { "locked" } else { "unlocked" };
        return Err(no_effect(format!(
            "{} of {} element(s) is {state} already",
            super::fmt::text(&name),
            rows.len()
        )));
    }
    let done = add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::Cover(CoverOp::Lock { cells: todo, on })),
    )?;
    let cells: Vec<J> = rows
        .iter()
        .map(|(t, id)| {
            cell_json(
                t,
                *id,
                &name,
                c.ed.model.param_locked(t, *id, &name).unwrap_or(false),
            )
        })
        .collect();
    Ok(put(done, "cells", J::from(cells)))
}

/// The unverified assistant values on `refs` and their types (or every one with `all`).
fn unverified(c: &Core, a: &J) -> Result<Vec<(String, i64, String)>, String> {
    let m = &c.ed.model;
    let mut cells: Vec<(String, i64, String)> = if a["refs"].is_null() {
        if !flag(a, "all", false)? {
            return Err(bad("refs", "needs references such as wall:5, or all: true for every unverified assistant value of the project"));
        }
        m.unverified_ai()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|x| x.0)
            .collect()
    } else {
        let rows = refs_arg(c, a, "refs", 200, &has_params, &param_kinds())?;
        let mut keys: Vec<(String, i64)> = vec![];
        for (t, id) in rows {
            keys.push((t.to_string(), id));
            if let Ok(Some((tt, tid))) = m.type_of(t, id) {
                keys.push((tt.to_string(), tid));
            }
        }
        m.value_srcs_of(&keys)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|(_, s)| s.needs_review())
            .map(|x| x.0)
            .collect()
    };
    if let Some(p) = text_arg(a, "param", 80)? {
        cells.retain(|x| x.2 == p);
    }
    Ok(cells)
}

/// `verify_values`: mark the values the assistant wrote as checked by a person.
pub fn verify_values(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let mut cells = unverified(c, a)?;
    if cells.is_empty() {
        let left = c.ed.model.unverified_ai().map_or(0, |v| v.len());
        return Err(no_effect(format!(
            "no unverified assistant value there; {left} left in the project"
        )));
    }
    if cells.len() > 5000 {
        cells.truncate(5000);
    }
    let at = ddc_model::value_src::now_s();
    let shown: Vec<J> = cells
        .iter()
        .take(50)
        .map(|x| json!({"ref": ref_of(&x.0, x.1), "param": x.2}))
        .collect();
    let n = cells.len();
    let done = add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::Cover(CoverOp::Verify { cells, at })),
    )?;
    let left = c.ed.model.unverified_ai().map_or(0, |v| v.len());
    Ok(put(
        put(put(done, "verified", json!(n)), "values", J::from(shown)),
        "unverified_left",
        json!(left),
    ))
}

// ---------- railings and ramps ----------

/// `add_railing`: along a path, or on a stair's edges.
pub fn add_railing(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let height = ranged(a, "height_m", "metres", 0.0, 3.0)?.unwrap_or(0.9);
    let (spec, both) = match (a["path"].is_null(), a["stair"].is_null()) {
        (false, true) => {
            let level = level_or_current(c, a)?;
            let path = points(a, "path", true)?;
            (RailingSpec::new(level, RailingHost::Path(path)), false)
        }
        (true, false) => {
            let s = a["stair"].as_str().ok_or_else(|| bad("stair", "needs a reference such as stair:3"))?;
            let (_, stair) = one_ref(c, s, "stair", &|t| t == "stair", "stair:ID of a stair")?;
            let level = c
                .ed
                .model
                .sql()
                .query_row("SELECT level FROM stair WHERE id=?1", [stair], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            let side = a["side"].as_str().unwrap_or("both");
            let (side_no, both) = match side {
                "left" => (0u8, false),
                "right" => (1u8, false),
                "both" => (0u8, true),
                other => return Err(bad("side", &format!("{} is not one of left, right, both", super::fmt::text(other)))),
            };
            (RailingSpec::new(level, RailingHost::Stair { stair, side: side_no }), both)
        }
        _ => return Err(bad("path", "give exactly one of path (points in metres) or stair (stair:ID, with side left, right or both)")),
    };
    let mut spec = spec;
    spec.height = height;
    let host = match &spec.host {
        RailingHost::Path(p) => json!({"path_points": p.len()}),
        RailingHost::Edge(h) => json!({"host": format!("{}:{}", h.kind, h.id)}),
        RailingHost::Stair { stair, .. } => {
            json!({"stair": format!("stair:{stair}"), "side": if both { "both" } else { a["side"].as_str().unwrap_or("left") }})
        }
    };
    let done = add_op(
        c,
        a,
        cx,
        PlanOp::Tool(ToolAct::Cover(CoverOp::Railing { spec, both })),
    )?;
    Ok(put(
        done,
        "railing",
        json!({"height_m": height, "host": host}),
    ))
}

/// `add_ramp`: a ramp along an axis, from the bottom to the top, with its slope in percent.
pub fn add_ramp(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let level = level_or_current(c, a)?;
    let path = points(a, "path", false)?;
    let axis: Vec<(f64, f64)> = path.iter().map(|p| (p.0, p.1)).collect();
    let (top_level, rise) = match (a["top_level"].is_null(), a["rise_m"].is_null()) {
        (false, true) => (Some(level_arg(c, a, "top_level")?), None),
        (true, false) => (None, ranged(a, "rise_m", "metres", 0.0, 100.0)?),
        _ => return Err(bad(
            "top_level",
            "give exactly one of top_level (a level, level:ID) or rise_m (metres above the bottom)",
        )),
    };
    let mut spec = RampSpec::new(level, top_level, axis.clone());
    spec.top_offset = rise.unwrap_or(0.0);
    if let Some(p) = ranged(a, "slope_pct", "percent", 0.0, 100.0)? {
        spec.slope = p / 100.0;
    }
    if let Some(w) = ranged(a, "width_m", "metres", 0.0, 20.0)? {
        spec.width = w;
    }
    if let Some(t) = ranged(a, "thickness_m", "metres", 0.0, 2.0)? {
        spec.thickness = t;
    }
    if let Some(l) = ranged(a, "landing_m", "metres", 0.0, 20.0)? {
        spec.landing = l;
    }
    if let Some(r) = ranged(a, "max_run_m", "metres", 0.0, 200.0)? {
        spec.max_run = r;
    }
    if !a["base_offset_m"].is_null() {
        spec.base_offset = finite(&a["base_offset_m"])
            .ok_or_else(|| bad("base_offset_m", "needs a number in metres"))?;
    }
    let (slope, width) = (spec.slope * 100.0, spec.width);
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Cover(CoverOp::Ramp(spec))))?;
    let problem =
        id_of(&created_of(&done), "ramp").and_then(|id| c.ed.model.ramp_problem(id).ok().flatten());
    let info = json!({"slope_pct": round(slope), "width_m": width, "axis_length_m": round(path_len(&axis)),
                      "builds": problem.is_none(), "problem": problem});
    Ok(put(done, "ramp", info))
}

// ---------- keynotes ----------

fn keynote_table(m: &Model) -> Vec<J> {
    m.keynotes()
        .unwrap_or_default()
        .into_iter()
        .map(|(code, text)| {
            let used = m.keynote_users(&code).map_or(0, |u| u.len());
            json!({"code": code, "text": text, "used_by": used})
        })
        .collect()
}

fn keynote_kinds() -> String {
    format!("keynotes go on: {}", KEYNOTE_TABLES.join(", "))
}

fn level_of_host(m: &Model, table: &str, id: i64) -> Option<i64> {
    let sql = match table {
        "wall" => "SELECT level FROM wall WHERE id=?1",
        "comp" => "SELECT level FROM comp WHERE id=?1",
        "opening" => "SELECT w.level FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1",
        _ => return None,
    };
    m.sql().query_row(sql, [id], |r| r.get::<_, i64>(0)).ok()
}

/// `edit_keynotes`: the keynote table (define, remove), the code on elements (assign, clear) and
/// its tag on the plan.
pub fn edit_keynotes(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let action = word(a, "action", &["define", "remove", "assign", "clear", "tag"])?;
    let code = text_arg(a, "code", ddc_model::KEYNOTE_MAX_CODE)?;
    let need_code = || {
        code.clone()
            .ok_or_else(|| bad("code", "needs the keynote code, such as 09.21"))
    };
    let items = |c: &Core| -> Result<Vec<(String, i64)>, String> {
        let rows = refs_arg(
            c,
            a,
            "refs",
            500,
            &|t| KEYNOTE_TABLES.contains(&t),
            &keynote_kinds(),
        )?;
        Ok(rows
            .into_iter()
            .map(|(t, id)| (t.to_string(), id))
            .collect())
    };
    let op = match action {
        "define" => {
            let text = text_arg(a, "text", ddc_model::KEYNOTE_MAX_TEXT)?
                .ok_or_else(|| bad("text", "needs the note text, 1 to 300 characters"))?;
            CoverOp::Keynote {
                code: need_code()?,
                text: Some(text),
            }
        }
        "remove" => CoverOp::Keynote {
            code: need_code()?,
            text: None,
        },
        "assign" => {
            let code = need_code()?;
            let items = items(c)?;
            let known = c.ed.model.keynotes().map_err(|e| e.to_string())?;
            if !known.iter().any(|k| k.0 == code) {
                let names: Vec<&str> = known.iter().map(|k| k.0.as_str()).collect();
                return Err(not_found(format!(
                    "no keynote {}; the table has: {} (edit_keynotes define adds one)",
                    super::fmt::text(&code),
                    if names.is_empty() {
                        "none".into()
                    } else {
                        names.join(", ")
                    }
                )));
            }
            if items.iter().all(|(t, id)| {
                c.ed.model.keynote_of(t, *id).ok().flatten().as_deref() == Some(code.as_str())
            }) {
                return Err(no_effect(format!(
                    "every element has keynote {code} already"
                )));
            }
            CoverOp::KeynoteAssign {
                items,
                code: Some(code),
            }
        }
        "clear" => {
            let items = items(c)?;
            if items
                .iter()
                .all(|(t, id)| c.ed.model.keynote_of(t, *id).ok().flatten().is_none())
            {
                return Err(no_effect("none of the elements has a keynote".into()));
            }
            CoverOp::KeynoteAssign { items, code: None }
        }
        _ => {
            let items = items(c)?;
            let leader = flag(a, "leader", false)?;
            let mut hosts = vec![];
            for (t, id) in &items {
                let host =
                    match t.as_str() {
                        "wall" => TagHost::Wall(*id),
                        "opening" => TagHost::Opening(*id),
                        "comp" => TagHost::Comp(*id),
                        other => return Err(bad(
                            "refs",
                            &format!(
                                "{other} cannot be tagged; tags go on wall, door, window and comp"
                            ),
                        )),
                    };
                if c.ed.model.keynote_of(t, *id).ok().flatten().is_none() {
                    return Err(bad(
                        "refs",
                        &format!("{} has no keynote; assign one first", ref_of(t, *id)),
                    ));
                }
                let level = level_of_host(&c.ed.model, t, *id)
                    .ok_or_else(|| not_found(format!("{} is on no level", ref_of(t, *id))))?;
                let tagged =
                    c.ed.model
                        .tags(level)
                        .unwrap_or_default()
                        .iter()
                        .any(|g| g.spec.host == host);
                if !tagged {
                    hosts.push((level, host));
                }
            }
            if hosts.is_empty() {
                return Err(no_effect("every element is tagged already".into()));
            }
            CoverOp::KeynoteTag { hosts, leader }
        }
    };
    let touched: Vec<(String, i64)> = match &op {
        CoverOp::KeynoteAssign { items, .. } => items.clone(),
        CoverOp::KeynoteTag { hosts, .. } => hosts
            .iter()
            .map(|(_, h)| match h {
                TagHost::Wall(i) => ("wall".to_string(), *i),
                TagHost::Opening(i) => ("opening".to_string(), *i),
                TagHost::Comp(i) => ("comp".to_string(), *i),
                TagHost::Room(i) => ("room".to_string(), *i),
            })
            .collect(),
        _ => vec![],
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Cover(op)))?;
    let elements: Vec<J> = touched
        .iter()
        .map(|(t, id)| json!({"ref": ref_of(t, *id), "keynote": c.ed.model.keynote_of(t, *id).ok().flatten()}))
        .collect();
    Ok(put(
        put(done, "keynotes", J::from(keynote_table(&c.ed.model))),
        "elements",
        J::from(elements),
    ))
}

// ---------- phases ----------

fn phase_arg(c: &Core, a: &J, k: &str) -> Result<i64, String> {
    let phases = c.ed.model.phases().map_err(|e| e.to_string())?;
    let s = a[k]
        .as_str()
        .map(str::trim)
        .ok_or_else(|| bad(k, "needs a phase name or phase:ID"))?;
    phases
        .iter()
        .find(|p| p.name == s || format!("phase:{}", p.id) == s)
        .map(|p| p.id)
        .ok_or_else(|| {
            let names: Vec<&str> = phases.iter().map(|p| p.name.as_str()).collect();
            not_found(format!(
                "no phase {}; the phases are: {}",
                super::fmt::text(s),
                names.join(", ")
            ))
        })
}

fn phases_json(m: &Model) -> Vec<J> {
    m.phases()
        .unwrap_or_default()
        .into_iter()
        .map(|p| json!({"ref": format!("phase:{}", p.id), "name": p.name}))
        .collect()
}

/// `edit_phases`: add or rename a phase, and set the phase in which elements are built and the one
/// in which they are demolished.
pub fn edit_phases(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let action = word(a, "action", &["add", "rename", "set"])?;
    let op = match action {
        "add" => {
            let name = text_arg(a, "name", 80)?
                .ok_or_else(|| bad("name", "needs the new phase's name"))?;
            let after = if a["after"].is_null() {
                None
            } else {
                Some(phase_arg(c, a, "after")?)
            };
            if c.ed
                .model
                .phases()
                .map_err(|e| e.to_string())?
                .iter()
                .any(|p| p.name == name)
            {
                return Err(CmdError::wire(
                    ErrorCode::Conflict,
                    format!("phase {} exists already", super::fmt::text(&name)),
                ));
            }
            CoverOp::PhaseAdd { name, after }
        }
        "rename" => {
            let id = phase_arg(c, a, "phase")?;
            let name = text_arg(a, "name", 80)?.ok_or_else(|| bad("name", "needs the new name"))?;
            CoverOp::PhaseRename { id, name }
        }
        _ => {
            let what = format!("the kinds with phases are: {}", PHASED.join(", "));
            let rows = refs_arg(c, a, "refs", 500, &|t| PHASED.contains(&t), &what)?;
            let created = if a["created"].is_null() {
                None
            } else {
                Some(phase_arg(c, a, "created")?)
            };
            let demolished = match a["demolished"].as_str() {
                None if a["demolished"].is_null() => None,
                Some("none") => Some(None),
                _ => Some(Some(phase_arg(c, a, "demolished")?)),
            };
            if created.is_none() && demolished.is_none() {
                return Err(bad("created", "give created (the phase of building), demolished (the phase of demolition, or none), or both"));
            }
            CoverOp::PhaseSet {
                items: rows
                    .into_iter()
                    .map(|(t, id)| (t.to_string(), id))
                    .collect(),
                created,
                demolished,
            }
        }
    };
    let touched: Vec<(String, i64)> = match &op {
        CoverOp::PhaseSet { items, .. } => items.clone(),
        _ => vec![],
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Cover(op)))?;
    let ix = c.ed.model.phase_index().ok();
    let elements: Vec<J> = touched
        .iter()
        .map(|(t, id)| {
            let e = c.ed.model.element_phase(t, *id).ok();
            let name = |p: i64| ix.as_ref().map(|i| i.name(p).to_string());
            json!({"ref": ref_of(t, *id),
                   "created": e.as_ref().and_then(|e| name(e.created)),
                   "demolished": e.as_ref().and_then(|e| e.demolished).and_then(name)})
        })
        .collect();
    Ok(put(
        put(done, "phases", J::from(phases_json(&c.ed.model))),
        "elements",
        J::from(elements),
    ))
}

// ---------- compile and run ----------

/// Marks the elements the item changes as its own.
pub fn declare(cx: &mut CompileCx<'_>, op: &CoverOp) {
    let mut add = |t: &str, id: i64| {
        cx.declared.insert((t.to_string(), id));
    };
    match op {
        CoverOp::ZoneEdit { id, .. } | CoverOp::ZoneDelete { id } => add("zone", *id),
        CoverOp::Lock { cells, .. } | CoverOp::Verify { cells, .. } => {
            cells.iter().for_each(|c| add(&c.0, c.1))
        }
        CoverOp::KeynoteAssign { items, .. } | CoverOp::PhaseSet { items, .. } => {
            items.iter().for_each(|c| add(&c.0, c.1))
        }
        _ => {}
    }
}

/// Resolves the request on the copy; a refusal of the model call leaves the item out.
pub fn resolve(cx: &mut CompileCx<'_>, op: &CoverOp) -> Result<ToolStep, PlanError> {
    declare(cx, op);
    Ok(ToolStep::Cover(op.clone()))
}

fn rows(table: &'static str, ids: impl IntoIterator<Item = i64>) -> Made {
    ids.into_iter().map(|i| (table, i)).collect()
}

fn borrowed(cells: &[(String, i64, String)]) -> Vec<(&str, i64, &str)> {
    cells
        .iter()
        .map(|c| (c.0.as_str(), c.1, c.2.as_str()))
        .collect()
}

/// Runs the step's model call, the one the hand command calls; the rows it created.
pub fn run(m: &mut Model, op: &CoverOp) -> Result<Made, ddc_model::Error> {
    Ok(match op {
        CoverOp::RoomSep { level, a, b } => rows(
            "room_sep",
            [m.add_room_sep(&SepSpec {
                level: *level,
                a: *a,
                b: *b,
            })?],
        ),
        CoverOp::ZoneAdd { name, rooms, kind } => {
            let id = m.add_zone(&ZoneSpec {
                name: name.clone(),
                rooms: rooms.clone(),
            })?;
            if let Some(k) = kind {
                m.set_zone_kind(id, Some(k.as_str()))?;
            }
            rows("zone", [id])
        }
        CoverOp::ZoneEdit {
            id,
            name,
            rooms,
            kind,
        } => {
            if name.is_some() || rooms.is_some() {
                let cur = m.zone(*id)?;
                m.update_zone(
                    *id,
                    &ZoneSpec {
                        name: name.clone().unwrap_or(cur.name),
                        rooms: rooms.clone().unwrap_or(cur.rooms),
                    },
                )?;
            }
            if let Some(k) = kind {
                m.set_zone_kind(*id, k.as_deref())?;
            }
            vec![]
        }
        CoverOp::ZoneDelete { id } => {
            m.delete_zone(*id)?;
            vec![]
        }
        CoverOp::Lock { cells, on } => {
            let it = borrowed(cells);
            if *on {
                m.set_param_lock(&it)?;
            } else {
                m.clear_param_lock(&it)?;
            }
            vec![]
        }
        CoverOp::Verify { cells, at } => {
            m.verify_values(&borrowed(cells), *at)?;
            vec![]
        }
        CoverOp::Railing { spec, both } => match (&spec.host, both) {
            (RailingHost::Stair { stair, .. }, true) => {
                rows("railing", m.add_stair_railings(*stair, spec)?)
            }
            _ => rows("railing", [m.add_railing(spec)?]),
        },
        CoverOp::Ramp(spec) => rows("ramp", [m.add_ramp(spec)?]),
        CoverOp::Keynote { code, text } => {
            m.set_keynote(code, text.as_deref())?;
            vec![]
        }
        CoverOp::KeynoteAssign { items, code } => {
            let it: Vec<(&str, i64)> = items.iter().map(|x| (x.0.as_str(), x.1)).collect();
            m.assign_keynote(&it, code.as_deref())?;
            vec![]
        }
        CoverOp::KeynoteTag { hosts, leader } => {
            let mut ids = vec![];
            for (level, host) in hosts {
                ids.push(m.tag_element(*level, *host, *leader)?);
            }
            rows("dim", ids)
        }
        CoverOp::PhaseAdd { name, after } => rows("phase", [m.add_phase(name, *after)?]),
        CoverOp::PhaseRename { id, name } => {
            m.rename_phase(*id, name)?;
            vec![]
        }
        CoverOp::PhaseSet {
            items,
            created,
            demolished,
        } => {
            let it: Vec<(&str, i64)> = items.iter().map(|x| (x.0.as_str(), x.1)).collect();
            m.set_element_phases(&it, *created, *demolished)?;
            vec![]
        }
    })
}
