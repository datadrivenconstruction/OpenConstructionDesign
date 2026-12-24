// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! IFC load cases and combinations -> model. A file this program wrote holds the exact rows in
//! property sets; another file gives cases and factored combinations from its load groups.
//! Its actions have no model element to act on: they are kept as source entities (see
//! `ifc::foreign`), values in SI, and written back on export. Nothing is dropped unsaid.

use std::collections::{HashMap, HashSet};

use ddc_model::{Error, Snapshots};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value as J};

use super::pset;
use crate::ifc::loads_common::{map_target, ACTIONS, CASE_SET, COMBO_SET, KINDS, MAP_KEY, VIEW};
use crate::ifc::reader::{refs_of, StepFile, Value};
use crate::words::said;

#[derive(Debug, Clone, PartialEq)]
pub struct PCase {
    pub guid: String,
    pub row: J,
    /// The project that wrote the file, when it says.
    pub origin: String,
    /// (key in the file, row)
    pub loads: Vec<(String, J)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PCombo {
    pub guid: String,
    /// `terms` of the row are (case name, factor).
    pub row: J,
    pub origin: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct PLoads {
    pub cases: Vec<PCase>,
    pub combos: Vec<PCombo>,
    /// GlobalIds the model holds as rows or rebuilds itself: not to be kept as source entities.
    pub(super) done: HashSet<String>,
    /// Ids of the load groups turned into rows.
    pub(super) groups: HashSet<u32>,
}

fn row_of(sets: &HashMap<String, String>, name: &str) -> Option<J> {
    sets.get(name).and_then(|s| serde_json::from_str::<J>(s).ok()).filter(J::is_object)
}

fn origin_of(sets: &HashMap<String, String>) -> String {
    sets.get("Origin").and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

fn category(action: &str, source: &str) -> &'static str {
    match source {
        "DEAD_LOAD_G" | "COMPLETION_G1" => "permanent",
        "SNOW_S" => "snow",
        "WIND_W" => "wind",
        "TEMPERATURE_T" => "temperature",
        "EARTHQUAKE_E" => "seismic",
        _ => match action {
            "PERMANENT_G" => "permanent",
            "EXTRAORDINARY_A" => "accidental",
            _ => "imposed_office",
        },
    }
}

/// A name of 1..=120 characters without controls, not yet in `used`.
fn name_of(given: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let clean: String = given.chars().filter(|c| !c.is_control()).take(110).collect();
    let base = if clean.trim().is_empty() { fallback.to_string() } else { clean.trim().to_string() };
    let mut name = base.clone();
    let mut n = 1;
    while !used.insert(name.clone()) {
        n += 1;
        name = format!("{base} ({n})");
    }
    name
}

pub(super) fn read(f: &StepFile, props: &HashMap<u32, Vec<u32>>, warnings: &mut Vec<String>) -> PLoads {
    let mut out = PLoads::default();
    let guid = |id: u32| f.str_at(id, 0).unwrap_or_default().to_string();
    let en = |id: u32, i: usize| f.args(id).get(i).and_then(Value::as_enum).unwrap_or_default().to_string();

    // group -> (member, factor)
    let mut members: HashMap<u32, Vec<(u32, Option<f64>)>> = HashMap::new();
    let (mut own_model, mut other_analysis) = (false, 0usize);
    for (id, ty) in f.iter() {
        match ty {
            "IFCRELASSIGNSTOGROUP" | "IFCRELASSIGNSTOGROUPBYFACTOR" => {
                let a = f.args(id);
                let Some(group) = a.get(6).and_then(Value::as_ref) else { continue };
                let factor = a.get(7).and_then(Value::as_f64);
                members.entry(group).or_default().extend(refs_of(a.get(4)).into_iter().map(|m| (m, factor)));
            }
            "IFCSTRUCTURALANALYSISMODEL" => own_model |= f.str_at(id, 2) == Some("Analytical model"),
            "IFCSTRUCTURALPOINTCONNECTION" | "IFCSTRUCTURALCURVEMEMBER" | "IFCSTRUCTURALSURFACEMEMBER" => {
                other_analysis += 1
            }
            _ => {}
        }
    }
    let mut case_names = HashSet::new();
    let mut combo_names = HashSet::new();
    // case entity -> name the model gets
    let mut named: HashMap<u32, String> = HashMap::new();
    let mut combos = vec![];
    let mut views = HashSet::new();
    for (id, ty) in f.iter() {
        let case_class = ty == "IFCSTRUCTURALLOADCASE";
        if !(case_class || ty == "IFCSTRUCTURALLOADGROUP") {
            continue;
        }
        let kind = en(id, 5);
        if let Some(sets) = pset(f, props, id, COMBO_SET) {
            combos.push((id, row_of(&sets, "Combo"), origin_of(&sets)));
            continue;
        }
        let sets = pset(f, props, id, CASE_SET);
        if let Some(sets) = sets {
            let Some(row) = row_of(&sets, "Case") else {
                warnings.push(said("io.w.ifcLoadSetUnread", &[("name", f.str_at(id, 2).unwrap_or_default())]));
                continue;
            };
            let name = row["name"].as_str().unwrap_or_default().to_string();
            case_names.insert(name.clone());
            named.insert(id, name);
            let mut keys: Vec<&String> = sets.keys().filter(|k| k.starts_with("Load:")).collect();
            keys.sort_by_key(|k| k[5..].parse::<i64>().unwrap_or(0));
            let mut loads = vec![];
            for k in keys {
                match row_of(&sets, k) {
                    Some(l) => loads.push((format!("{}/{}", guid(id), &k[5..]), l)),
                    None => warnings.push(said("io.w.ifcLoadSetUnread", &[("name", k)])),
                }
            }
            views.extend(members.get(&id).into_iter().flatten().filter(|(m, _)| f.str_at(*m, 4) == Some(VIEW)).map(|m| guid(m.0)));
            out.groups.insert(id);
            out.done.insert(guid(id));
            out.cases.push(PCase { guid: guid(id), row, origin: origin_of(&sets), loads });
        } else if case_class || kind == "LOAD_CASE" {
            let name = name_of(f.str_at(id, 2).unwrap_or_default(), &format!("Load case #{id}"), &mut case_names);
            let a = f.args(id);
            let self_weight = a
                .get(10)
                .and_then(Value::as_list)
                .is_some_and(|l| l.iter().any(|v| v.as_f64().is_some_and(|x| x != 0.0)));
            let mut note = vec![];
            if let Some(d) = f.str_at(id, 3).filter(|d| !d.is_empty()) {
                note.push(d.to_string());
            }
            if let Some(c) = a.get(8).and_then(Value::as_f64) {
                note.push(format!("coefficient {c}"));
            }
            if let Some(p) = f.str_at(id, 9).filter(|p| !p.is_empty()) {
                note.push(p.to_string());
            }
            named.insert(id, name.clone());
            out.groups.insert(id);
            out.done.insert(guid(id));
            out.cases.push(PCase {
                guid: guid(id),
                origin: String::new(),
                row: json!({"name": name, "category": category(&en(id, 6), &en(id, 7)), "self_weight": self_weight,
                            "note": note.join("; "), "locked": false, "src": "import"}),
                loads: vec![],
            });
        } else if kind == "LOAD_COMBINATION" {
            combos.push((id, None, String::new()));
        }
    }
    for (id, row, origin) in combos {
        let row = match row {
            Some(r) => r,
            None => {
                let title = f.str_at(id, 2).unwrap_or_default();
                let own = f.args(id).get(8).and_then(Value::as_f64).unwrap_or(1.0);
                let mut terms = vec![];
                let mut left = 0;
                for (m, factor) in members.get(&id).into_iter().flatten() {
                    match named.get(m) {
                        Some(n) => terms.push(json!([n, factor.unwrap_or(own)])),
                        None => left += 1,
                    }
                }
                if left > 0 {
                    warnings.push(said("io.w.ifcComboMembersLeft", &[("name", title), ("n", &left.to_string())]));
                }
                // without a factored case there is nothing to make a row of: stays a source entity
                if terms.is_empty() {
                    warnings.push(said("io.w.ifcComboKept", &[("name", title)]));
                    continue;
                }
                let state = f.str_at(id, 9).filter(|s| ddc_model::COMBO_STATES.contains(s)).unwrap_or("uls");
                let name = name_of(title, &format!("Combination #{id}"), &mut combo_names);
                json!({"name": name, "state": state, "generated": false, "rule": null, "locked": false,
                       "src": "import", "terms": terms})
            }
        };
        out.groups.insert(id);
        out.done.insert(guid(id));
        out.combos.push(PCombo { guid: guid(id), row, origin });
    }
    let other = f
        .iter()
        .filter(|(id, t)| ACTIONS.contains(t) && !views.contains(&guid(*id)))
        .count();
    if other > 0 {
        warnings.push(said("io.w.ifcLoadsKept", &[("n", &other.to_string())]));
    }
    if other_analysis > 0 && !own_model {
        warnings.push(said("io.w.ifcAnalysisSkipped", &[("n", &other_analysis.to_string())]));
    }
    out.done.extend(views);
    out
}

fn text_of<'a>(row: &'a J, k: &str) -> &'a str {
    row[k].as_str().unwrap_or_default()
}

fn flag(row: &J, k: &str) -> i64 {
    i64::from(row[k].as_bool().unwrap_or(false))
}

fn exists(db: &Connection, table: &str, id: i64) -> Result<bool, Error> {
    Ok(db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id=?1)"), [id], |r| r.get(0))?)
}

/// Writes the rows after the elements are linked. A row already there is the user's: it is
/// kept, and a deleted one is not brought back.
pub(super) fn commit(
    db: &Connection,
    snaps: &mut Snapshots,
    source: &str,
    pl: &PLoads,
    warnings: &mut Vec<String>,
) -> Result<(), Error> {
    if pl.cases.is_empty() && pl.combos.is_empty() {
        return Ok(());
    }
    let key = format!("{MAP_KEY}{source}");
    let old: Option<(i64, String)> = db
        .query_row("SELECT rowid, value FROM calc_settings WHERE key=?1", [&key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let mut map: serde_json::Map<String, J> = old
        .as_ref()
        .and_then(|o| serde_json::from_str(&o.1).ok())
        .unwrap_or_default();
    for t in ["load_case", "load", "load_combo", "load_combo_term", "calc_settings"] {
        snaps.watermark(db, t)?;
    }
    // a file written from this project or a copy of it (they share the uid) names rows by id,
    // so an id counts only when name or content agrees too
    let own: String = db
        .query_row("SELECT CAST(value AS TEXT) FROM meta WHERE key='project_uid'", [], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let written_here = |origin: &str| !own.is_empty() && origin == own;
    let (mut kept, mut gone): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let mut added: Vec<String> = vec![];
    let mut case_ids: HashMap<String, i64> = HashMap::new();
    for c in &pl.cases {
        let r = &c.row;
        let name = text_of(r, "name");
        let at = format!("case:{}", c.guid);
        let mapped = map.get(&at).and_then(J::as_i64);
        let mine = written_here(&c.origin);
        let mut have: Option<i64> = match mapped {
            Some(id) if exists(db, "load_case", id)? => Some(id),
            _ => db.query_row("SELECT id FROM load_case WHERE name=?1", [name], |r| r.get(0)).optional()?,
        };
        if let (true, None, None, Some(src)) = (mine, mapped, have, r["id"].as_i64()) {
            // renamed here: one of its loads is still exactly the file's
            for (_, l) in &c.loads {
                // the elements may have come in again from this file: the key as written
                let target = match l["was"].as_str() {
                    Some(t) => t.to_string(),
                    None => resolve(db, source, text_of(l, "target"), &mut vec![])?,
                };
                let still: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM load WHERE id=?1 AND lcase=?2 AND kind=?3 AND target=?4 AND dir=?5 AND value=?6)",
                    params![l["id"].as_i64(), src, text_of(l, "kind"), target, text_of(l, "dir"), l["value"].to_string()],
                    |r| r.get(0),
                )?;
                if still {
                    have = Some(src);
                    break;
                }
            }
        }
        let id = match (have, mapped.is_some()) {
            (Some(id), _) => {
                let same: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM load_case WHERE id=?1 AND name=?2 AND category=?3 AND self_weight=?4)",
                    params![id, name, text_of(r, "category"), flag(r, "self_weight")],
                    |r| r.get(0),
                )?;
                if !same {
                    kept.push(name.to_string());
                }
                id
            }
            (None, true) => {
                gone.push(name.to_string());
                gone.extend(c.loads.iter().map(|(_, l)| format!("{} ({})", l["id"], text_of(l, "target"))));
                continue;
            }
            (None, false) => {
                db.execute(
                    "INSERT INTO load_case(name, category, self_weight, note, locked, src) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![name, text_of(r, "category"), flag(r, "self_weight"), text_of(r, "note"), flag(r, "locked"), text_of(r, "src")],
                )?;
                if mine {
                    added.push(name.to_string());
                }
                db.last_insert_rowid()
            }
        };
        map.insert(at, json!(id));
        case_ids.insert(name.to_string(), id);
        for (file_key, l) in &c.loads {
            let at = format!("load:{file_key}");
            let target = resolve(db, source, text_of(l, "target"), warnings)?;
            let value = l["value"].to_string();
            let grp = l["grp"].as_str();
            let same: Option<i64> = db
                .query_row(
                    "SELECT id FROM load WHERE lcase=?1 AND kind=?2 AND target=?3 AND frame=?4 AND dir=?5 AND value=?6",
                    params![id, text_of(l, "kind"), target, text_of(l, "frame"), text_of(l, "dir"), value],
                    |r| r.get(0),
                )
                .optional()?;
            let label = format!("{} ({name}, {target})", l["id"]);
            if let Some(mapped) = map.get(&at).and_then(J::as_i64) {
                if !exists(db, "load", mapped)? {
                    gone.push(label);
                } else if same != Some(mapped) {
                    kept.push(label);
                }
                continue;
            }
            if let (true, None, Some(src)) = (mine, same, l["id"].as_i64()) {
                let was = l["was"].as_str().unwrap_or(&target);
                // the row the file was written from, as it was or edited since
                let unchanged: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM load WHERE id=?1 AND lcase=?2 AND kind=?3 AND target=?4 AND frame=?5 AND dir=?6 AND value=?7)",
                    params![src, id, text_of(l, "kind"), was, text_of(l, "frame"), text_of(l, "dir"), value],
                    |r| r.get(0),
                )?;
                if unchanged {
                    map.insert(at, json!(src));
                    continue;
                }
                let edited: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM load WHERE id=?1 AND lcase=?2 AND kind=?3 AND target=?4)",
                    params![src, id, text_of(l, "kind"), was],
                    |r| r.get(0),
                )?;
                if edited {
                    kept.push(label);
                    map.insert(at, json!(src));
                    continue;
                }
            }
            // two equal loads of the file stay two rows
            let taken = same.is_some_and(|s| map.iter().any(|(k, v)| k.starts_with("load:") && v.as_i64() == Some(s)));
            let row_id = match same {
                Some(s) if !taken => s,
                _ => {
                    if mine {
                        added.push(label.clone());
                    }
                    db.execute(
                        "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                        params![id, text_of(l, "kind"), target, text_of(l, "frame"), text_of(l, "dir"), value, grp,
                                flag(l, "locked"), text_of(l, "src"), l["why"].as_str()],
                    )?;
                    db.last_insert_rowid()
                }
            };
            map.insert(at, json!(row_id));
        }
    }
    for c in &pl.combos {
        let r = &c.row;
        let name = text_of(r, "name");
        let mut terms = vec![];
        for t in r["terms"].as_array().into_iter().flatten() {
            let (case, factor) = (t[0].as_str().unwrap_or_default(), t[1].as_f64());
            match (case_ids.get(case), factor) {
                (Some(&id), Some(f)) => terms.push((id, f)),
                _ => warnings.push(said("io.w.ifcComboTermLeft", &[("name", name), ("case", case)])),
            }
        }
        let at = format!("combo:{}", c.guid);
        let mapped = map.get(&at).and_then(J::as_i64);
        let mine = written_here(&c.origin);
        let mut have: Option<i64> = match mapped {
            Some(id) if exists(db, "load_combo", id)? => Some(id),
            _ => db.query_row("SELECT id FROM load_combo WHERE name=?1", [name], |r| r.get(0)).optional()?,
        };
        if let (true, None, None, Some(src)) = (mine, mapped, have, r["id"].as_i64()) {
            // renamed here: its terms are still exactly the file's
            let mut st = db.prepare("SELECT lcase, factor FROM load_combo_term WHERE combo=?1 ORDER BY lcase")?;
            let now = st
                .query_map([src], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            terms.sort_by_key(|t| t.0);
            if !now.is_empty() && now == terms {
                have = Some(src);
            }
        }
        let id = match (have, mapped.is_some()) {
            (Some(id), _) => {
                let mut st = db.prepare("SELECT lcase, factor FROM load_combo_term WHERE combo=?1 ORDER BY lcase")?;
                let now = st
                    .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                terms.sort_by_key(|t| t.0);
                if now != terms {
                    kept.push(name.to_string());
                }
                id
            }
            (None, true) => {
                gone.push(name.to_string());
                continue;
            }
            (None, false) => {
                db.execute(
                    "INSERT INTO load_combo(name, state, generated, rule, locked, src) VALUES (?1,?2,?3,?4,?5,?6)",
                    params![name, text_of(r, "state"), flag(r, "generated"), r["rule"].as_str(), flag(r, "locked"), text_of(r, "src")],
                )?;
                let id = db.last_insert_rowid();
                for (lc, f) in &terms {
                    db.execute("INSERT INTO load_combo_term(combo, lcase, factor) VALUES (?1,?2,?3)", params![id, lc, f])?;
                }
                if mine {
                    added.push(name.to_string());
                }
                id
            }
        };
        map.insert(at, json!(id));
    }
    let value = J::Object(map).to_string();
    match old {
        Some((rowid, was)) if was != value => {
            snaps.save(db, "calc_settings", "rowid", rowid)?;
            db.execute("UPDATE calc_settings SET value=?2 WHERE rowid=?1", params![rowid, value])?;
        }
        Some(_) => {}
        None => {
            db.execute("INSERT INTO calc_settings(key, value) VALUES (?1,?2)", params![key, value])?;
        }
    }
    if !kept.is_empty() {
        warnings.push(said("io.w.ifcLoadsYoursKept", &[("list", &kept.join(", "))]));
    }
    if !added.is_empty() {
        warnings.push(said("io.w.ifcLoadsAdded", &[("list", &added.join(", "))]));
    }
    if !gone.is_empty() {
        warnings.push(said("io.w.ifcLoadsStayDeleted", &[("list", &gone.join(", "))]));
    }
    Ok(())
}

/// `{GlobalId}` in the target's keys -> the row of that element here. One that is not here
/// stays as written: the load is kept and shows as having no target.
fn resolve(db: &Connection, source: &str, target: &str, warnings: &mut Vec<String>) -> Result<String, Error> {
    let mut lost = vec![];
    let mut failed = None;
    let out = map_target(target, &mut |kind, id| {
        let guid = id.strip_prefix('{')?.strip_suffix('}')?;
        let ext = KINDS.iter().find(|k| k.0 == kind)?.1;
        let row: Result<Option<i64>, _> = db
            .query_row("SELECT ref FROM ext_ref WHERE source=?1 AND guid=?2 AND kind=?3", params![source, guid, ext], |r| r.get(0))
            .optional();
        match row {
            Ok(Some(row)) => Some(row.to_string()),
            Ok(None) => {
                lost.push(format!("{kind} {guid}"));
                None
            }
            Err(e) => {
                failed = Some(e);
                None
            }
        }
    });
    if let Some(e) = failed {
        return Err(e.into());
    }
    for l in lost {
        warnings.push(said("io.w.ifcLoadTargetMissing", &[("name", &l)]));
    }
    Ok(out)
}

/// Factors of the file's force, length and derived load units to N, m and K.
pub(super) struct Units {
    force: f64,
    length: f64,
    linear: f64,
    planar: f64,
    torque: f64,
    moment: f64,
    temperature: f64,
}

fn factor(f: &StepFile, id: u32, depth: u8) -> f64 {
    let a = f.args(id);
    let prefix = |p: Option<&str>| match p {
        Some("GIGA") => 1e9,
        Some("MEGA") => 1e6,
        Some("KILO") => 1e3,
        Some("HECTO") => 1e2,
        Some("DECA") => 1e1,
        Some("DECI") => 1e-1,
        Some("CENTI") => 1e-2,
        Some("MILLI") => 1e-3,
        _ => 1.0,
    };
    if depth > 4 {
        return 1.0;
    }
    match f.type_of(id) {
        Some("IFCSIUNIT") => prefix(a.get(2).and_then(Value::as_enum)),
        Some(t) if t.starts_with("IFCCONVERSIONBASEDUNIT") => {
            let Some(m) = a.get(3).and_then(Value::as_ref) else { return 1.0 };
            let v = f.args(m).first().and_then(Value::as_f64).unwrap_or(1.0);
            v * f.args(m).get(1).and_then(Value::as_ref).map_or(1.0, |u| factor(f, u, depth + 1))
        }
        Some("IFCDERIVEDUNIT") => refs_of(a.first())
            .into_iter()
            .map(|e| {
                let el = f.args(e);
                let exp = el.get(1).and_then(Value::as_f64).unwrap_or(1.0);
                el.first().and_then(Value::as_ref).map_or(1.0, |u| factor(f, u, depth + 1).powf(exp))
            })
            .product(),
        _ => 1.0,
    }
}

pub(super) fn units(f: &StepFile, length: f64) -> Units {
    let mut declared: HashMap<String, f64> = HashMap::new();
    let assign = f.iter().find(|x| x.1 == "IFCUNITASSIGNMENT").map(|x| x.0);
    for u in assign.map(|a| refs_of(f.args(a).first())).unwrap_or_default() {
        let a = f.args(u);
        // the unit type is the second argument of SI, converted and derived units alike
        if let Some(t) = a.get(1).and_then(Value::as_enum) {
            declared.insert(t.to_string(), factor(f, u, 0));
        }
    }
    let of = |k: &str, d: f64| declared.get(k).copied().unwrap_or(d);
    let force = of("FORCEUNIT", 1.0);
    Units {
        force,
        length,
        linear: of("LINEARFORCEUNIT", force / length),
        planar: of("PLANARFORCEUNIT", force / (length * length)),
        torque: of("TORQUEUNIT", force * length),
        moment: of("LINEARMOMENTUNIT", force),
        temperature: of("THERMODYNAMICTEMPERATUREUNIT", 1.0),
    }
}

/// Converts the numbers of a load resource to SI in place; false for a class with no rule.
pub(super) fn to_si(class: &str, a: &mut [Value], u: &Units) -> bool {
    fn mul(v: &mut Value, k: f64) {
        if k == 1.0 {
            return;
        }
        match v {
            Value::Real(x) => *x *= k,
            Value::Int(i) => *v = Value::Real(*i as f64 * k),
            Value::List(l) | Value::Typed(_, l) => l.iter_mut().for_each(|v| mul(v, k)),
            _ => {}
        }
    }
    let mut range = |from: usize, k: f64| a.iter_mut().skip(from).take(3).for_each(|v| mul(v, k));
    match class {
        "IFCSTRUCTURALLOADSINGLEFORCE" => {
            range(1, u.force);
            range(4, u.torque);
        }
        "IFCSTRUCTURALLOADLINEARFORCE" => {
            range(1, u.linear);
            range(4, u.moment);
        }
        "IFCSTRUCTURALLOADPLANARFORCE" => range(1, u.planar),
        "IFCSTRUCTURALLOADTEMPERATURE" => range(1, u.temperature),
        "IFCSTRUCTURALLOADSINGLEDISPLACEMENT" => range(1, u.length),
        "IFCSTRUCTURALLOADCONFIGURATION" => {
            if let Some(v) = a.get_mut(2) {
                mul(v, u.length);
            }
        }
        _ => return false,
    }
    true
}
