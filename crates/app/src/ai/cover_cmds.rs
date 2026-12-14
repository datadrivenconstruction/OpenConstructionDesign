// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_zones` and `edit_keynotes`: what only the hand reached. Each is one plan item that runs
//! the model call the hand command runs (`tools/zone.rs`, the tag tool), so the tool and the hand
//! cannot drift apart. Elements are named by reference (`wall:5`), as the draft holds them.

use super::modify_cmds::{add_op, bad};
use super::modify_plan::{cat_of_table, ToolAct, ToolStep};
use super::plan::{CompileCx, PlanError, PlanOp};
use super::session::{Core, Done, Handler};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_model::{Model, TagHost, ZoneSpec, KEYNOTE_TABLES, ZONE_KINDS};
use serde_json::{json, Value as J};

type Made = super::modify_plan::Made;

pub const HANDLERS: &[(&str, Handler)] = &[("edit_zones", edit_zones), ("edit_keynotes", edit_keynotes)];

/// What a tool asks for; every id is fixed already, as the draft holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum CoverOp {
    ZoneAdd { name: String, rooms: Vec<i64>, kind: Option<String> },
    /// `kind`: `None` leaves it, `Some(None)` clears it.
    ZoneEdit { id: i64, name: Option<String>, rooms: Option<Vec<i64>>, kind: Option<Option<String>> },
    ZoneDelete { id: i64 },
    Keynote { code: String, text: Option<String> },
    KeynoteAssign { items: Vec<(String, i64)>, code: Option<String> },
    KeynoteTag { hosts: Vec<(i64, TagHost)>, leader: bool },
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
    let w = a[k].as_str().map(str::trim).ok_or_else(|| bad(k, &format!("needs one of {}", allowed.join(", "))))?;
    allowed
        .iter()
        .find(|x| **x == w)
        .copied()
        .ok_or_else(|| bad(k, &format!("{} is not one of {}", super::fmt::text(w), allowed.join(", "))))
}

fn exists(m: &Model, table: &str, id: i64) -> bool {
    m.sql()
        .query_row(&format!("SELECT count(*) FROM {table} WHERE id=?1"), [id], |r| r.get::<_, i64>(0))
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
        _ => return None,
    })
}

fn ref_of(table: &str, id: i64) -> String {
    format!("{}:{id}", cat_of_table(table))
}

/// One reference such as `wall:5` of an existing element: (table, id).
fn one_ref(c: &Core, s: &str, path: &str, allowed: &dyn Fn(&str) -> bool, what: &str) -> Result<(&'static str, i64), String> {
    let (cat, id) = super::qspatial::parse_ref(s.trim()).map_err(|e| bad(path, &e))?;
    let table = table_of(cat).filter(|t| allowed(t)).ok_or_else(|| {
        bad(path, &format!("{} is not a kind this tool takes; {what}", super::fmt::text(cat)))
    })?;
    if !exists(&c.ed.model, table, id) {
        return Err(not_found(format!("no element {cat}:{id}")));
    }
    Ok((table, id))
}

/// A list of references, 1 to `max`, of the kinds `allowed` accepts.
fn refs_arg(c: &Core, a: &J, k: &str, max: usize, allowed: &dyn Fn(&str) -> bool, what: &str) -> Result<Vec<(&'static str, i64)>, String> {
    let list = a[k]
        .as_array()
        .filter(|l| !l.is_empty() && l.len() <= max)
        .ok_or_else(|| bad(k, &format!("needs 1 to {max} references such as wall:5; {what}")))?;
    let mut out: Vec<(&'static str, i64)> = vec![];
    for (i, r) in list.iter().enumerate() {
        let path = format!("{k}[{i}]");
        let s = r.as_str().ok_or_else(|| bad(&path, "needs a reference such as wall:5"))?;
        let one = one_ref(c, s, &path, allowed, what)?;
        if !out.contains(&one) {
            out.push(one);
        }
    }
    Ok(out)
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
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn id_of(created: &[String], cat: &str) -> Option<i64> {
    created.iter().find_map(|r| r.strip_prefix(&format!("{cat}:")).and_then(|n| n.parse().ok()))
}

fn round(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

fn room_ids(c: &Core, a: &J, k: &str) -> Result<Vec<i64>, String> {
    let rooms = refs_arg(c, a, k, 500, &|t| t == "room", "a zone groups rooms, room:5")?;
    let mut ids: Vec<i64> = rooms.iter().map(|r| r.1).collect();
    ids.sort_unstable();
    Ok(ids)
}

fn zone_arg(c: &Core, a: &J) -> Result<i64, String> {
    let zones = c.ed.model.zones().map_err(|e| e.to_string())?;
    let s = a["zone"].as_str().map(str::trim).ok_or_else(|| bad("zone", "needs zone:ID or the zone's name"))?;
    let hit = match s.strip_prefix("zone:") {
        Some(n) => n.trim().parse::<i64>().ok().filter(|id| zones.iter().any(|z| z.0 == *id)),
        None => zones.iter().find(|z| z.1.name == s).map(|z| z.0),
    };
    hit.ok_or_else(|| {
        let names: Vec<String> = zones.iter().map(|z| format!("zone:{} {}", z.0, z.1.name)).collect();
        not_found(format!("no zone {}; the zones are: {}", super::fmt::text(s), if names.is_empty() { "none".into() } else { names.join(", ") }))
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
                None => format!("Zone {}", c.ed.model.next_zone_number("Zone").map_err(|e| e.to_string())?),
            };
            CoverOp::ZoneAdd { name, rooms, kind: kind.flatten() }
        }
        "update" => {
            let id = zone_arg(c, a)?;
            let rooms = if a["rooms"].is_null() { None } else { Some(room_ids(c, a, "rooms")?) };
            if name.is_none() && rooms.is_none() && kind.is_none() {
                return Err(bad("action", "update needs at least one of name, rooms, kind"));
            }
            if let Some(rs) = &rooms {
                for r in rs {
                    if let Some(z) = c.ed.model.zone_of_room(*r).map_err(|e| e.to_string())?.filter(|z| *z != id) {
                        return Err(CmdError::wire(ErrorCode::Conflict, format!("room:{r} is in zone:{z} already; a room belongs to one zone")));
                    }
                }
            }
            CoverOp::ZoneEdit { id, name, rooms, kind }
        }
        _ => CoverOp::ZoneDelete { id: zone_arg(c, a)? },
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
    let need_code = || code.clone().ok_or_else(|| bad("code", "needs the keynote code, such as 09.21"));
    let items = |c: &Core| -> Result<Vec<(String, i64)>, String> {
        let rows = refs_arg(c, a, "refs", 500, &|t| KEYNOTE_TABLES.contains(&t), &keynote_kinds())?;
        Ok(rows.into_iter().map(|(t, id)| (t.to_string(), id)).collect())
    };
    let op = match action {
        "define" => {
            let text = text_arg(a, "text", ddc_model::KEYNOTE_MAX_TEXT)?
                .ok_or_else(|| bad("text", "needs the note text, 1 to 300 characters"))?;
            CoverOp::Keynote { code: need_code()?, text: Some(text) }
        }
        "remove" => CoverOp::Keynote { code: need_code()?, text: None },
        "assign" => {
            let code = need_code()?;
            let items = items(c)?;
            let known = c.ed.model.keynotes().map_err(|e| e.to_string())?;
            if !known.iter().any(|k| k.0 == code) {
                let names: Vec<&str> = known.iter().map(|k| k.0.as_str()).collect();
                return Err(not_found(format!(
                    "no keynote {}; the table has: {} (edit_keynotes define adds one)",
                    super::fmt::text(&code),
                    if names.is_empty() { "none".into() } else { names.join(", ") }
                )));
            }
            if items.iter().all(|(t, id)| c.ed.model.keynote_of(t, *id).ok().flatten().as_deref() == Some(code.as_str())) {
                return Err(no_effect(format!("every element has keynote {code} already")));
            }
            CoverOp::KeynoteAssign { items, code: Some(code) }
        }
        "clear" => {
            let items = items(c)?;
            if items.iter().all(|(t, id)| c.ed.model.keynote_of(t, *id).ok().flatten().is_none()) {
                return Err(no_effect("none of the elements has a keynote".into()));
            }
            CoverOp::KeynoteAssign { items, code: None }
        }
        _ => {
            let items = items(c)?;
            let leader = flag(a, "leader", false)?;
            let mut hosts = vec![];
            for (t, id) in &items {
                let host = match t.as_str() {
                    "wall" => TagHost::Wall(*id),
                    "opening" => TagHost::Opening(*id),
                    "comp" => TagHost::Comp(*id),
                    other => return Err(bad("refs", &format!("{other} cannot be tagged; tags go on wall, door, window and comp"))),
                };
                if c.ed.model.keynote_of(t, *id).ok().flatten().is_none() {
                    return Err(bad("refs", &format!("{} has no keynote; assign one first", ref_of(t, *id))));
                }
                let level = level_of_host(&c.ed.model, t, *id).ok_or_else(|| not_found(format!("{} is on no level", ref_of(t, *id))))?;
                let tagged = c.ed.model.tags(level).unwrap_or_default().iter().any(|g| g.spec.host == host);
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
    Ok(put(put(done, "keynotes", J::from(keynote_table(&c.ed.model))), "elements", J::from(elements)))
}

// ---------- compile and run ----------

/// Marks the elements the item changes as its own.
fn declare(cx: &mut CompileCx<'_>, op: &CoverOp) {
    let mut add = |t: &str, id: i64| {
        cx.declared.insert((t.to_string(), id));
    };
    match op {
        CoverOp::ZoneEdit { id, .. } | CoverOp::ZoneDelete { id } => add("zone", *id),
        CoverOp::KeynoteAssign { items, .. } => items.iter().for_each(|c| add(&c.0, c.1)),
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

/// Runs the step's model call, the one the hand command calls; the rows it created.
pub fn run(m: &mut Model, op: &CoverOp) -> Result<Made, ddc_model::Error> {
    Ok(match op {
        CoverOp::ZoneAdd { name, rooms, kind } => {
            let id = m.add_zone(&ZoneSpec { name: name.clone(), rooms: rooms.clone() })?;
            if let Some(k) = kind {
                m.set_zone_kind(id, Some(k.as_str()))?;
            }
            rows("zone", [id])
        }
        CoverOp::ZoneEdit { id, name, rooms, kind } => {
            if name.is_some() || rooms.is_some() {
                let cur = m.zone(*id)?;
                m.update_zone(
                    *id,
                    &ZoneSpec { name: name.clone().unwrap_or(cur.name), rooms: rooms.clone().unwrap_or(cur.rooms) },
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
    })
}
