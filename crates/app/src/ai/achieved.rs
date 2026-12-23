// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reads back what a write step left in the model, in the words of the call: every category
//! answers as a record keyed by its create arguments (`held`), and one comparison serves them
//! all. Lengths are metres or the project's own unit, one of the two for a whole item.

use super::achieved_fixed as fixed;
use super::plan::{ElRef, IdOrNew};
use super::{fmt, materials};
use crate::units::{Units, INCH};
use ddc_ai::refusal::{self, Refusal, RefusalCode};
use ddc_model::Model;
use serde_json::{json, Map, Value as J};
use std::collections::HashMap;

pub type Record = Map<String, J>;

/// Relative and absolute slack of a size; slack of a place, metres.
const SIZE_SLACK: f64 = 1e-6;
const PLACE_SLACK: f64 = 5e-3;
/// Differences a reply spells out.
const SPELLED: usize = 6;
/// Numbers that are no length, so no unit applies to them.
const PLAIN: [&str; 2] = ["dn", "structural"];

/// How to read the call: the project's unit and the elements its `cat:nK` references made.
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    pub units: Units,
    pub slots: Option<&'a HashMap<u32, i64>>,
}

/// Where a create argument lives in the element's row.
enum At {
    Value(&'static str),
    Point(&'static [&'static str]),
    /// A row of another table: element word, table, column.
    Ref(&'static str, &'static str, &'static str),
    /// Outline points: table, key column, extra condition.
    Ring(&'static str, &'static str, &'static str),
    /// How many rings above 0 a vertex table holds.
    Holes(&'static str, &'static str),
}
use At::{Holes, Point, Ref, Ring, Value};

const LEVEL: (&str, At) = ("level", Ref("level", "level", "level"));
const XY_A: (&str, At) = ("a", Point(&["ax", "ay"]));
const XY_B: (&str, At) = ("b", Point(&["bx", "by"]));
const WALL: &[(&str, At)] = &[
    LEVEL,
    XY_A,
    XY_B,
    ("height", Value("height")),
    ("base_offset", Value("base_offset")),
    ("type", Ref("wall_type", "wall_type", "wtype")),
];
const OPENING: &[(&str, At)] = &[
    ("wall", Ref("wall", "wall", "wall")),
    ("along", Value("along")),
    ("width", Value("width")),
    ("height", Value("height")),
    ("sill", Value("sill")),
];
const SLAB: &[(&str, At)] = &[
    LEVEL,
    ("offset", Value("offset")),
    ("type", Ref("slab_type", "slab_type", "stype")),
    ("outer", Ring("slab_vertex", "slab", "ring=0")),
    ("holes", Holes("slab_vertex", "slab")),
];
const ROOM: &[(&str, At)] = &[
    LEVEL,
    ("name", Value("name")),
    ("number", Value("number")),
    ("point", Point(&["px", "py"])),
    ("height", Value("height")),
];
const COLUMN: &[(&str, At)] = &[
    LEVEL,
    ("top_level", Ref("level", "level", "top_level")),
    ("at", Point(&["x", "y"])),
    ("base_offset", Value("base_offset")),
    ("top_offset", Value("top_offset")),
    ("type", Ref("member_type", "member_type", "mtype")),
];
const BEAM: &[(&str, At)] = &[
    LEVEL,
    ("a", Point(&["ax", "ay", "az"])),
    ("b", Point(&["bx", "by", "bz"])),
    ("type", Ref("member_type", "member_type", "mtype")),
];
const COMP: &[(&str, At)] = &[
    ("at", Point(&["x", "y", "z"])),
    ("type", Ref("comp_type", "comp_type", "ctype")),
    ("host", Ref("wall", "wall", "host_wall")),
    ("host", Ref("floor", "slab", "host_slab")),
    ("host", Ref("ceiling", "ceiling", "host_ceiling")),
];
const CEILING: &[(&str, At)] = &[
    LEVEL,
    ("height", Value("height")),
    ("type", Ref("slab_type", "slab_type", "stype")),
    ("outer", Ring("ceiling_vertex", "ceiling", "ring=0")),
    ("holes", Holes("ceiling_vertex", "ceiling")),
];
const ROOF: &[(&str, At)] = &[
    LEVEL,
    ("offset", Value("offset")),
    ("overhang", Value("overhang")),
    ("type", Ref("slab_type", "slab_type", "stype")),
];
const STAIR: &[(&str, At)] = &[
    LEVEL,
    ("top_level", Ref("level", "level", "top_level")),
    ("origin", Point(&["x", "y"])),
    ("width", Value("width")),
];
const MEP: &[(&str, At)] = &[
    LEVEL,
    ("system", Ref("mep_system", "mep_system", "system")),
    ("domain", Value("domain")),
    ("material", Value("material")),
    ("dn", Value("dn")),
];
const CURTAIN: &[(&str, At)] = &[
    LEVEL,
    XY_A,
    XY_B,
    ("name", Value("name")),
    ("base_offset", Value("base_offset")),
    ("height", Value("height")),
];
const SHAFT: &[(&str, At)] = &[
    LEVEL,
    ("top_level", Ref("level", "level", "top_level")),
    ("top_offset", Value("top_offset")),
    ("ring", Ring("shaft_vertex", "shaft", "1")),
];
const GRID: &[(&str, At)] = &[("name", Value("name")), XY_A, XY_B];
const CONNECTION: &[(&str, At)] = &[LEVEL, ("type", Value("kind"))];
const WALL_TYPE: &[(&str, At)] = &[("name", Value("name"))];
const MEMBER_TYPE: &[(&str, At)] = &[("name", Value("name")), ("material", Value("material"))];
const COMP_TYPE: &[(&str, At)] = &[
    ("name", Value("name")),
    ("family", Ref("family", "comp_family", "family")),
];

fn layout(cat: &str) -> Option<(&'static str, &'static [(&'static str, At)])> {
    Some(match cat {
        "wall" => ("wall", WALL),
        "door" | "window" => ("opening", OPENING),
        "floor" => ("slab", SLAB),
        "room" => ("room", ROOM),
        "column" => ("col", COLUMN),
        "beam" => ("beam", BEAM),
        "comp" => ("comp", COMP),
        "ceiling" => ("ceiling", CEILING),
        "roof" => ("roof", ROOF),
        "stair" => ("stair", STAIR),
        "mep" => ("mep_run", MEP),
        "curtain" => ("curtain_wall", CURTAIN),
        "shaft" => ("shaft", SHAFT),
        "grid" => ("grid", GRID),
        "steel_conn" => ("steel_conn", CONNECTION),
        "wall_type" => ("wall_type", WALL_TYPE),
        "slab_type" => ("slab_type", WALL_TYPE),
        "member_type" => ("member_type", MEMBER_TYPE),
        "comp_type" => ("comp_type", COMP_TYPE),
        _ => return None,
    })
}

/// Rows of a query as JSON values, column by column.
fn fetch(m: &Model, sql: &str, id: i64) -> Option<Vec<Vec<(String, J)>>> {
    use rusqlite::types::ValueRef as V;
    let mut st = m.sql().prepare(sql).ok()?;
    let cols: Vec<String> = st.column_names().map(str::to_string).collect();
    let rows = st
        .query_map([id], |r| {
            cols.iter()
                .enumerate()
                .map(|(i, c)| {
                    let v = match r.get_ref(i)? {
                        V::Integer(n) => json!(n),
                        V::Real(x) => json!(x),
                        V::Text(t) => json!(String::from_utf8_lossy(t)),
                        _ => J::Null,
                    };
                    Ok((c.clone(), v))
                })
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .ok()?;
    rows.collect::<rusqlite::Result<_>>().ok()
}

pub(super) fn one_row(m: &Model, table: &str, id: i64) -> Option<HashMap<String, J>> {
    let row = fetch(m, &format!("SELECT * FROM {table} WHERE id=?1"), id)?
        .into_iter()
        .next()?;
    Some(row.into_iter().collect())
}

fn cell(m: &Model, sql: &str, id: i64) -> Option<J> {
    fetch(m, sql, id)?
        .into_iter()
        .next()?
        .into_iter()
        .next()
        .map(|c| c.1)
}

/// What an element holds, under the names of its create arguments; `None`: not in the model.
pub fn held(m: &Model, cat: &str, id: i64) -> Option<Record> {
    let (table, fields) = layout(cat)?;
    let row = one_row(m, table, id)?;
    let mut out = Record::new();
    for (arg, at) in fields {
        let v = match at {
            Value(c) => row.get(*c).cloned(),
            Point(cols) => Some(J::Array(
                cols.iter()
                    .map(|c| row.get(*c).cloned().unwrap_or_default())
                    .collect(),
            )),
            Ref(word, t, c) => row.get(*c).and_then(J::as_i64).map(|r| {
                let name = cell(m, &format!("SELECT name FROM {t} WHERE id=?1"), r);
                json!({"ref": format!("{word}:{r}"), "name": name})
            }),
            Ring(t, key, cond) => {
                let rows = fetch(
                    m,
                    &format!("SELECT x, y FROM {t} WHERE {key}=?1 AND {cond} ORDER BY idx"),
                    id,
                );
                rows.map(|l| {
                    l.into_iter()
                        .map(|p| p.into_iter().map(|c| c.1).collect::<Vec<J>>())
                        .collect::<Vec<_>>()
                })
                .map(|l| json!({ "ring": l }))
            }
            Holes(t, key) => cell(
                m,
                &format!("SELECT count(DISTINCT ring) FROM {t} WHERE {key}=?1 AND ring>0"),
                id,
            )
            .map(|n| json!({ "holes": n })),
        };
        if let Some(v) = v.filter(|v| !v.is_null()) {
            out.insert((*arg).to_string(), v);
        }
    }
    match cat {
        "mep" => {
            let (w, h) = (row.get("w")?.clone(), row.get("h")?.clone());
            // a pipe is asked for by its nominal size, not by its outside diameter
            if row.get("domain")? != "pipe" {
                if row.get("shape")? == "round" {
                    out.insert("diameter".into(), w);
                } else {
                    out.insert("width".into(), w);
                    out.insert("height".into(), h);
                }
            }
            let pts = row
                .get("points")
                .and_then(J::as_str)
                .and_then(ddc_model::parse_points);
            if let Some((a, b)) = pts.as_ref().and_then(|p| Some((p.first()?, p.last()?))) {
                out.insert(
                    "points".into(),
                    json!({"ends": [[a.0, a.1, a.2], [b.0, b.1, b.2]]}),
                );
            }
        }
        "steel_conn" => {
            let list: Vec<&str> = row
                .get("members")?
                .as_str()?
                .split(';')
                .filter(|s| !s.is_empty())
                .collect();
            out.insert("members".into(), json!({ "refs": list }));
        }
        "wall_type" | "slab_type" => {
            let key = if cat == "wall_type" { "wtype" } else { "stype" };
            let sql =
                format!("SELECT material, thickness FROM {cat}_layer WHERE {key}=?1 ORDER BY pos");
            let rows = fetch(m, &sql, id)?;
            let layers: Vec<J> = rows
                .into_iter()
                .map(|r| J::Object(r.into_iter().collect()))
                .collect();
            if let [only] = layers.as_slice() {
                out.insert("material".into(), only["material"].clone());
                out.insert("thickness".into(), only["thickness"].clone());
            }
            out.insert("layers".into(), json!({ "layers": layers }));
        }
        _ => {}
    }
    Some(out)
}

fn floats(v: &J) -> Option<Vec<f64>> {
    v.as_array()?.iter().map(J::as_f64).collect()
}

fn near(a: f64, b: f64, slack: f64) -> bool {
    (a - b).abs() <= slack.max(b.abs() * SIZE_SLACK)
}

/// Two points, the shorter one filled with zeros (z is optional in a call).
fn same_place(a: &J, b: &J, k: f64) -> bool {
    let (Some(a), Some(b)) = (floats(a), floats(b)) else {
        return true;
    };
    let at = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
    (0..a.len().max(b.len())).all(|i| near(at(&a, i) * k, at(&b, i), PLACE_SLACK))
}

/// Box and area of an outline: they do not depend on its start, its turn or a point on an edge.
fn extent(v: &J, k: f64) -> Option<[f64; 5]> {
    let p: Vec<Vec<f64>> = v.as_array()?.iter().map(floats).collect::<Option<_>>()?;
    if p.len() < 3 || p.iter().any(|q| q.len() < 2) {
        return None;
    }
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN, 0.0];
    for (i, q) in p.iter().enumerate() {
        let (x, y) = (q[0] * k, q[1] * k);
        let n = &p[(i + 1) % p.len()];
        b = [
            b[0].min(x),
            b[1].min(y),
            b[2].max(x),
            b[3].max(y),
            b[4] + (x * n[1] - n[0] * y) * k / 2.0,
        ];
    }
    b[4] = b[4].abs();
    Some(b)
}

/// Whether a reference, an id or a name of the call means the held `{ref, name}`.
fn same_ref(asked: &J, held: &J, ask: Ask<'_>) -> bool {
    let held_ref = held["ref"].as_str().unwrap_or_default();
    let held_id = held_ref
        .split_once(':')
        .and_then(|r| r.1.parse::<i64>().ok());
    if let Some(n) = asked.as_i64() {
        return held_id == Some(n);
    }
    let Some(text) = asked.as_str().map(str::trim) else {
        return true;
    };
    if let Ok(r) = ElRef::parse(text) {
        return match (r.id, ask.slots) {
            (IdOrNew::Id(n), _) => held_id == Some(n),
            (IdOrNew::New(s), Some(slots)) => slots.get(&s).copied() == held_id,
            (IdOrNew::New(_), None) => true,
        };
    }
    let name = held["name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    name == text.to_lowercase() || held_id.is_some_and(|n| n.to_string() == text)
}

/// A connection joins the same members in any order.
fn same_members(asked: &J, held: &J, ask: Ask<'_>) -> bool {
    let (Some(a), Some(h)) = (asked.as_array(), held["refs"].as_array()) else {
        return true;
    };
    let word = |v: &J| -> Option<(String, i64)> {
        let r = ElRef::parse(v.as_str()?).ok()?;
        let id = match r.id {
            IdOrNew::Id(n) => n,
            IdOrNew::New(s) => *ask.slots?.get(&s)?,
        };
        Some((
            super::sets::norm_cat(&r.cat).unwrap_or(&r.cat).to_string(),
            id,
        ))
    };
    let (Some(mut a), Some(mut h)) = (
        a.iter().map(word).collect::<Option<Vec<_>>>(),
        h.iter().map(word).collect::<Option<Vec<_>>>(),
    ) else {
        return true;
    };
    a.sort();
    h.sort();
    a == h
}

/// A material word, as the project and the pipe catalogue read it.
fn same_material(asked: &str, held: &str, known: &[String]) -> bool {
    let pipe = materials::pipe_material(asked);
    let word = |s: &str| {
        materials::canon(known, &fmt::visible(s))
            .trim()
            .to_lowercase()
    };
    word(asked) == word(held) || (pipe.is_some() && pipe == materials::pipe_material(held))
}

fn same_layers(asked: &J, held: &J, k: f64, known: &[String]) -> bool {
    let (Some(a), Some(h)) = (asked.as_array(), held["layers"].as_array()) else {
        return true;
    };
    a.len() == h.len()
        && a.iter().zip(h).all(|(a, h)| {
            let size = a["thickness"].as_f64().zip(h["thickness"].as_f64());
            let mat = a["material"].as_str().zip(h["material"].as_str());
            size.is_none_or(|(a, h)| near(a * k, h, SIZE_SLACK))
                && mat.is_none_or(|(a, h)| same_material(a, h, known))
        })
}

/// Whether the model holds what one argument asked for, lengths taken times `k`.
fn same(key: &str, asked: &J, held: &J, k: f64, ask: Ask<'_>, known: &[String]) -> bool {
    if let Some(o) = held.as_object() {
        return if o.contains_key("ref") {
            same_ref(asked, held, ask)
        } else if o.contains_key("refs") {
            same_members(asked, held, ask)
        } else if o.contains_key("layers") {
            same_layers(asked, held, k, known)
        } else if let Some(n) = held["holes"].as_u64() {
            asked.as_array().is_none_or(|l| l.len() as u64 == n)
        } else if let Some(ends) = held["ends"].as_array() {
            let l = asked.as_array().map(Vec::as_slice).unwrap_or_default();
            l.first()
                .zip(l.last())
                .is_none_or(|(a, b)| same_place(a, &ends[0], k) && same_place(b, &ends[1], k))
        } else {
            extent(asked, k)
                .zip(extent(&held["ring"], 1.0))
                .is_none_or(|(a, h)| {
                    (0..4).all(|i| near(a[i], h[i], PLACE_SLACK))
                        && near(a[4], h[4], PLACE_SLACK * (1.0 + h[4]))
                })
        };
    }
    let k = if PLAIN.contains(&key) { 1.0 } else { k };
    match (asked, held) {
        (J::Number(_), J::Number(_)) => {
            let (a, h) = (
                asked.as_f64().unwrap_or_default(),
                held.as_f64().unwrap_or_default(),
            );
            near(a * k, h, SIZE_SLACK)
        }
        (J::String(a), J::String(h)) => {
            let clean = fmt::text(a);
            match key {
                // an empty name asks for none, and the editor gives one
                _ if clean.trim().is_empty() => true,
                "material" => same_material(a, h, known),
                "domain" => a.trim() == h || (a.trim() == "tray" && h == "cable_tray"),
                _ => clean.trim() == h.trim(),
            }
        }
        (J::Array(_), J::Array(_)) => same_place(asked, held, k),
        _ => true,
    }
}

/// Short text of a held value.
fn shown(v: &J) -> String {
    let long = match v {
        J::Object(o) if o.contains_key("ref") => match v["name"].as_str() {
            Some(n) => format!("{} {}", v["ref"].as_str().unwrap_or_default(), fmt::text(n)),
            None => v["ref"].as_str().unwrap_or_default().to_string(),
        },
        J::Object(o) => o.values().next().map(J::to_string).unwrap_or_default(),
        J::Number(_) => v.as_f64().map(|x| x.to_string()).unwrap_or_default(),
        other => other.to_string(),
    };
    fmt::clip(&long, 80)
}

/// Arguments of one item that the model holds otherwise: (argument, asked, held).
fn differing(
    item: &J,
    row: &Record,
    ask: Ask<'_>,
    known: &[String],
) -> Vec<(String, String, String)> {
    let Some(item) = item.as_object() else {
        return vec![];
    };
    let unit = match ask.units {
        Units::Metric => 0.001,
        Units::Imperial => INCH,
    };
    let at_scale = |k: f64| -> Vec<(String, String, String)> {
        let asked = item.iter().filter(|(_, v)| !v.is_null());
        asked
            .filter_map(|(key, a)| Some((key, a, row.get(key)?)))
            .filter(|(key, a, h)| !same(key, a, h, k, ask, known))
            .map(|(key, a, h)| (key.clone(), shown(a), shown(h)))
            .collect()
    };
    let metres = at_scale(1.0);
    if metres.is_empty() {
        return metres;
    }
    let own = at_scale(unit);
    if own.is_empty() {
        own
    } else {
        metres
    }
}

fn verdict(diffs: Vec<(String, String)>, made: usize, of: usize) -> Option<Refusal> {
    let field = diffs.first()?.0.clone();
    let mut said: Vec<String> = diffs
        .iter()
        .take(SPELLED)
        .map(|(f, d)| format!("{f}: {d}"))
        .collect();
    if let Some(n) = diffs.len().checked_sub(SPELLED).filter(|n| *n > 0) {
        said.push(format!("+{n} more"));
    }
    let r = refusal::of(RefusalCode::NoEffect);
    Some(
        r.arg("path", field)
            .arg("n", made.to_string())
            .arg("of", of.to_string())
            .detail(said.join("; ")),
    )
}

fn compare(
    items: &[J],
    rows: &[Option<Record>],
    ask: Ask<'_>,
    known: &[String],
) -> Option<Refusal> {
    let made = rows.iter().flatten().count();
    let mut diffs = vec![];
    if made != items.len() {
        diffs.push(("args.items".to_string(), fixed::count(items.len(), made)));
    }
    for (i, item) in items.iter().enumerate() {
        match rows.get(i).and_then(Option::as_ref) {
            None => diffs.push((format!("args.items[{i}]"), fixed::absent())),
            Some(row) => {
                let d = differing(item, row, ask, known).into_iter();
                diffs.extend(
                    d.map(|(key, a, h)| (format!("args.items[{i}].{key}"), fixed::differs(&a, &h))),
                );
            }
        }
    }
    verdict(diffs, made, items.len())
}

/// The items of a call against the records of their elements, in a metric project.
pub fn check_items(items: &[J], rows: &[Option<Record>]) -> Option<Refusal> {
    compare(
        items,
        rows,
        Ask {
            units: Units::Metric,
            slots: None,
        },
        &[],
    )
}

/// A create call (`cat`, `items`) against the elements it made, `ids[i]` for `items[i]`.
pub fn check_made(m: &Model, args: &J, ids: &[Option<i64>], ask: Ask<'_>) -> Option<Refusal> {
    let word = args["cat"].as_str()?;
    let cat = super::plan::type_table(word)
        .ok()
        .or_else(|| super::sets::norm_cat(word))?;
    layout(cat)?;
    let items: Vec<J> = args["items"]
        .as_array()?
        .iter()
        .map(|o| in_own_words(cat, o))
        .collect();
    let rows: Vec<Option<Record>> = ids
        .iter()
        .map(|id| id.and_then(|id| held(m, cat, id)))
        .collect();
    let known = if cat.ends_with("_type") {
        materials::names(m)
    } else {
        vec![]
    };
    compare(&items, &rows, ask, &known)
}

/// `check_made` in the interface's unit, references to new elements left unread.
pub fn check_create(m: &Model, args: &J, ids: &[Option<i64>]) -> Option<Refusal> {
    check_made(
        m,
        args,
        ids,
        Ask {
            units: crate::units::active_units(),
            slots: None,
        },
    )
}

/// An item under the argument names `held` uses.
fn in_own_words(cat: &str, o: &J) -> J {
    let mut o = match cat {
        "wall_type" | "slab_type" | "member_type" | "comp_type" => {
            let mut f = if o["fields"].is_object() {
                o["fields"].clone()
            } else {
                o.clone()
            };
            f["name"] = o["name"].clone();
            // `layers` decides when both are given
            if let (true, Some(m)) = (f["layers"].is_array(), f.as_object_mut()) {
                m.remove("material");
                m.remove("thickness");
            }
            return f;
        }
        _ => super::create_more::type_alias(o),
    };
    if cat == "steel_conn" && o["type"].is_null() && o["kind"].is_string() {
        o["type"] = o["kind"].clone();
    }
    if cat == "shaft" && o["ring"].is_null() && o["outer"].is_array() {
        o["ring"] = o["outer"].clone();
    }
    o
}

/// Sizes an edit set on named elements, against what they hold now.
pub fn check_set(
    m: &Model,
    elems: &[(String, i64)],
    set: &Record,
    ask: Ask<'_>,
) -> Option<Refusal> {
    let asked: Record = set
        .iter()
        .filter(|(k, v)| ["width", "height", "sill"].contains(&k.as_str()) && v.is_number())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if asked.is_empty() {
        return None;
    }
    let (asked, mut diffs, mut kept) = (J::Object(asked), vec![], 0);
    for (cat, id) in elems {
        let Some(row) = held(m, super::sets::norm_cat(cat).unwrap_or(cat), *id) else {
            continue;
        };
        let d = differing(&asked, &row, ask, &[]);
        kept += usize::from(d.is_empty());
        diffs.extend(d.into_iter().map(|(k, a, h)| {
            (
                format!("args.set.{k}"),
                format!("{cat}:{id}: {}", fixed::differs(&a, &h)),
            )
        }));
    }
    verdict(diffs, kept, elems.len())
}

/// The reply of a step that stands but differs from its call: what differs and what to send.
pub fn flag(reply: &str, r: &Refusal) -> String {
    let Some(head) = reply.trim_end().strip_suffix('}') else {
        return reply.to_string();
    };
    let lost = r.arg_of("n") != r.arg_of("of");
    let hint = if lost {
        "part is missing: create only that part; fix sizes with update_elements"
    } else {
        "correct these values with update_elements; places with move_elements, types with replace_type"
    };
    let more = [
        ("code", json!(r.code.as_str())),
        ("reason", json!(r.detail)),
        ("field", json!(r.arg_of("path"))),
        ("hint", json!(hint)),
        ("refused", json!({"code": r.code.as_str()})),
    ];
    let tail: String = more.iter().map(|(k, v)| format!(",\"{k}\":{v}")).collect();
    format!("{head},\"achieved\":false{tail}}}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(v: J) -> Option<Record> {
        v.as_object().cloned()
    }

    fn check(item: J, held: J, units: Units) -> Option<Refusal> {
        compare(&[item], &[row(held)], Ask { units, slots: None }, &[])
    }

    #[test]
    fn a_length_is_metres_or_the_projects_unit_for_the_whole_item() {
        use Units::{Imperial, Metric};
        assert_eq!(
            check(
                json!({"height": 2700, "width": 900}),
                json!({"height": 2.7, "width": 0.9}),
                Metric
            ),
            None
        );
        assert!(check(
            json!({"height": 2700, "width": 0.9}),
            json!({"height": 2.7, "width": 0.9}),
            Metric
        )
        .is_some());
        // feet in a metric project are no unit of it
        assert!(check(json!({"height": 10}), json!({"height": 3.048}), Metric).is_some());
        assert_eq!(
            check(json!({"height": 120}), json!({"height": 3.048}), Imperial),
            None
        );
        assert!(check(json!({"height": 3048}), json!({"height": 3.048}), Imperial).is_some());
    }

    #[test]
    fn a_place_is_compared_and_an_outline_by_its_shape() {
        let h = json!({"a": [0.0, 0.0], "b": [4.0, 0.0]});
        assert_eq!(
            check(json!({"a": [0, 0], "b": [4, 0]}), h.clone(), Units::Metric),
            None
        );
        let r = check(json!({"a": [0, 0], "b": [5, 0]}), h, Units::Metric).unwrap();
        assert_eq!(r.arg_of("path"), Some("args.items[0].b"));
        let ring = json!({"outer": {"ring": [[4.0, 3.0], [4.0, 0.0], [0.0, 0.0], [0.0, 3.0]]}});
        assert_eq!(
            check(
                json!({"outer": [[0, 0], [4, 0], [4, 3], [0, 3]]}),
                ring.clone(),
                Units::Metric
            ),
            None
        );
        assert!(check(
            json!({"outer": [[0, 0], [4, 0], [4, 3]]}),
            ring,
            Units::Metric
        )
        .is_some());
    }

    #[test]
    fn hosts_types_and_members_are_compared_by_element() {
        let h = json!({"wall": {"ref": "wall:7", "name": null}, "type": {"ref": "wall_type:2", "name": "Brick 250"}});
        for ok in [
            json!({"wall": "wall:7", "type": "brick 250"}),
            json!({"type": "wall_type:2"}),
            json!({"wall": "wall:n4"}),
        ] {
            assert_eq!(check(ok.clone(), h.clone(), Units::Metric), None, "{ok}");
        }
        let r = check(json!({"wall": "wall:8"}), h, Units::Metric).unwrap();
        assert!(r.detail.unwrap().contains("wall:7"));
        let c = json!({"members": {"refs": ["column:1", "beam:2"]}});
        assert_eq!(
            check(
                json!({"members": ["beam:2", "column:1"]}),
                c.clone(),
                Units::Metric
            ),
            None
        );
        assert!(check(
            json!({"members": ["beam:2", "column:3"]}),
            c.clone(),
            Units::Metric
        )
        .is_some());
        let slots = HashMap::from([(5, 3)]);
        let ask = Ask {
            units: Units::Metric,
            slots: Some(&slots),
        };
        assert!(compare(
            &[json!({"members": ["beam:2", "column:n5"]})],
            &[row(c)],
            ask,
            &[]
        )
        .is_some());
    }

    #[test]
    fn a_run_a_type_and_a_material_are_compared() {
        let h = json!({"dn": 25, "material": "copper", "points": {"ends": [[0.0, 0.0, 1.0], [3.0, 0.0, 1.0]]}});
        assert_eq!(
            check(
                json!({"dn": 25, "material": "Copper", "points": [[0, 0, 1], [1, 0, 1], [3, 0, 1]]}),
                h.clone(),
                Units::Metric
            ),
            None
        );
        for bad in [
            json!({"dn": 32}),
            json!({"material": "steel"}),
            json!({"points": [[0, 0, 1], [2, 0, 1]]}),
        ] {
            assert!(
                check(bad.clone(), h.clone(), Units::Metric).is_some(),
                "{bad}"
            );
        }
        let t = json!({"layers": {"layers": [{"material": "Brick", "thickness": 0.25}]}});
        assert_eq!(
            check(
                json!({"layers": [{"material": "brick", "thickness": 0.25}]}),
                t.clone(),
                Units::Metric
            ),
            None
        );
        assert!(check(
            json!({"layers": [{"material": "Brick", "thickness": 0.12}]}),
            t,
            Units::Metric
        )
        .is_some());
    }

    #[test]
    fn every_category_create_elements_takes_is_read_back() {
        for w in ddc_ai::catalog::CREATE_CATS {
            let cat = super::super::plan::type_table(w)
                .ok()
                .or_else(|| super::super::sets::norm_cat(w))
                .unwrap_or(w);
            let (table, fields) = layout(cat).unwrap_or_else(|| panic!("{w} is not read back"));
            let ed = crate::editor::Editor::new_in_memory().unwrap();
            let m = &ed.model;
            assert!(
                m.sql().prepare(&format!("SELECT * FROM {table}")).is_ok(),
                "{table}"
            );
            for (arg, at) in fields {
                let sql = match at {
                    Value(c) => format!("SELECT {c} FROM {table}"),
                    Point(c) => format!("SELECT {} FROM {table}", c.join(", ")),
                    Ref(_, t, c) => format!("SELECT e.{c}, t.name FROM {table} e, {t} t"),
                    Ring(t, key, cond) => format!("SELECT x, y, idx, {key} FROM {t} WHERE {cond}"),
                    Holes(t, key) => format!("SELECT ring, {key} FROM {t}"),
                };
                // a host has no name of its own: its record reads the reference alone
                let sql = if matches!(at, Ref("wall" | "floor" | "ceiling", ..)) {
                    sql.replace(", t.name", "")
                } else {
                    sql
                };
                assert!(m.sql().prepare(&sql).is_ok(), "{w}.{arg}: {sql}");
            }
        }
    }
}
