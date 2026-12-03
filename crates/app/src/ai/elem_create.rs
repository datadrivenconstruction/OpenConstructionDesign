// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `create_elements` for the element kinds that have no plan item of their own: one step places
//! the element with the model's own call, and every other field goes through `elem::api::set`,
//! the same list `elem_set` writes. Lengths are metres, z from the level.

use super::create_more::type_alias;
use super::modify_cmds::add_op;
use super::modify_plan::ToolAct;
use super::plan::{resolve_ref, CompileCx, ElRef, PlanError, PlanOp};
use super::session::{Core, Done};
use super::tools_write::{f, level_of, p2, p3, pos, ring, rings, text_field};
use ddc_ai::CallCx;
use ddc_model::{
    BeamLayout, BeamSystemSpec, BraceSpec, Error, FootingSpec, FootingStep, Just, Model, RaftSpec,
    RailingHost, RailingSpec, RampSpec, SepSpec, StripFootingSpec, TrussChord, TrussSpec, TrussWeb,
    TypeScope, ZoneSpec,
};
use serde_json::{json, Map, Value as J};

/// (table, the fields that place it). Any other field is a parameter `elem_describe` lists.
const KINDS: &[(&str, &[&str])] = &[
    ("railing", &["path", "stair", "side"]),
    ("ramp", &["path", "top_level"]),
    ("iso_footing", &["at", "column", "size", "top_offset"]),
    ("strip_footing", &["a", "b", "wall", "width", "depth", "top_offset"]),
    ("raft", &["ring", "thickness", "top_offset"]),
    ("brace", &["a", "b", "type"]),
    ("truss", &["a", "b", "type", "web_type", "height", "panels", "web", "chord"]),
    ("beam_system", &["ring", "holes", "type", "z", "spacing"]),
    ("ref_plane", &["name", "a", "b"]),
    ("room_sep", &["a", "b"]),
    ("zone", &["name", "rooms"]),
];

/// Fields holding an element reference.
const REFS: [&str; 3] = ["stair", "column", "wall"];
const STEEL: &str = "IPE 200";
const CONCRETE: &str = "Concrete";

/// The table of a word `create_elements` takes here.
pub fn kind(word: &str) -> Option<&'static str> {
    KINDS.iter().map(|k| k.0).find(|t| *t == word.trim())
}

/// What `describe_category` answers for such a word.
pub fn fields(word: &str) -> Option<J> {
    let create: &[&str] = match kind(word)? {
        "railing" => &["path [[x,y,z],...], or stair ref and side left|right"],
        "ramp" => &["path [[x,y],...] from bottom to top", "top_level"],
        "iso_footing" => &["at [x,y]", "column ref (at is then the offset from it)", "size [width, length, height] (1.2, 1.2, 0.5)", "top_offset (0)"],
        "strip_footing" => &["a [x,y]", "b [x,y]", "or wall ref", "width (0.6)", "depth (0.4)", "top_offset (0)"],
        "raft" => &["ring [[x,y],...]", "thickness (0.4)", "top_offset (0)"],
        "brace" => &["a [x,y,z]", "b [x,y,z]", "type member type name"],
        "truss" => &["a [x,y,z]", "b [x,y,z]", "type chord member type name", "web_type", "height (1.5)", "panels (6)", "web pratt|howe|warren", "chord flat|pitched"],
        "beam_system" => &["ring [[x,y],...]", "holes", "type member type name", "z (0)", "spacing (1)"],
        "zone" => &["name", "rooms [room refs]"],
        "ref_plane" => &["name", "a [x,y]", "b [x,y]"],
        _ => &["a [x,y]", "b [x,y]"],
    };
    Some(json!({
        "create": create,
        "level": "level id or name, default the current level",
        "edit": ["elem_set: any parameter elem_describe lists", "move, copy, rotate, mirror, delete"],
        "note": "any other field is a parameter of the element, set after it is placed",
        "units": "numbers in metres, z above the level",
    }))
}

/// One plan item that creates the items of the call.
pub fn create(c: &mut Core, a: &J, table: &'static str, cx: &CallCx<'_>) -> Result<Done, String> {
    let list = a["items"].as_array().ok_or("items must be a list")?;
    if list.is_empty() {
        return Err("items is empty".to_string());
    }
    let mut items = vec![];
    for raw in list {
        let J::Object(mut o) = type_alias(raw) else { return Err("an item must be an object".into()) };
        let j = J::Object(o.clone());
        o.insert("level".into(), json!(level_of(c, &j, "level", c.view.level)?));
        if !j["top_level"].is_null() {
            o.insert("top_level".into(), json!(level_of(c, &j, "top_level", c.view.level)?));
        }
        items.push(o);
    }
    add_op(c, a, cx, PlanOp::Tool(ToolAct::ElemCreate { table, items }))
}

/// The items with every element reference replaced by the row id it names.
pub fn resolved(cx: &CompileCx<'_>, items: &[Map<String, J>]) -> Result<Vec<Map<String, J>>, PlanError> {
    let id = |v: &J, what: &str| -> Result<J, PlanError> {
        let s = v.as_str().ok_or_else(|| PlanError(format!("{what} must be a reference")))?;
        let k = resolve_ref(cx, &ElRef::parse(s)?)?;
        let want = if what == "column" { "col" } else { what };
        if k.table() != want {
            return Err(PlanError(format!("{s} is not a {what}")));
        }
        Ok(json!(k.id))
    };
    let mut out = items.to_vec();
    for o in &mut out {
        for k in REFS {
            if let Some(v) = o.get(k).filter(|v| !v.is_null()).cloned() {
                o.insert(k.into(), id(&v, k)?);
            }
        }
        if let Some(J::Array(v)) = o.get("rooms").cloned() {
            let ids = v.iter().map(|r| id(r, "room")).collect::<Result<Vec<_>, _>>()?;
            o.insert("rooms".into(), J::Array(ids));
        }
    }
    Ok(out)
}

/// Creates the items; their rows.
pub fn run(m: &mut Model, table: &'static str, items: &[Map<String, J>]) -> Result<Vec<(&'static str, i64)>, Error> {
    let own = KINDS.iter().find(|k| k.0 == table).map_or(&[][..], |k| k.1);
    let mut made = vec![];
    for o in items {
        let id = place(m, table, &J::Object(o.clone()))?;
        for (k, v) in o {
            if k == "level" || k == "member_type" || v.is_null() || own.contains(&k.as_str()) {
                continue;
            }
            let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            crate::elem::api::set(m, table, id, k, &text, &TypeScope::Auto)
                .map_err(|e| Error::Invalid(format!("{k}: {e}")))?;
        }
        made.push((table, id));
    }
    Ok(made)
}

/// A member type by name, `member_type:ID`, or the default one; a catalogue section is added.
fn member(m: &mut Model, o: &J, key: &str, default: &str) -> Result<i64, Error> {
    let name = o[key].as_str().map(str::trim).unwrap_or(default);
    if let Some(id) = name.strip_prefix("member_type:").and_then(|n| n.parse::<i64>().ok()) {
        return Ok(id);
    }
    Ok(crate::tools::column::ensure_member(m, name)?.0)
}

fn place(m: &mut Model, table: &str, o: &J) -> Result<i64, Error> {
    let bad = Error::Invalid;
    let level = o["level"].as_i64().ok_or_else(|| bad("no level".into()))?;
    let at2 = |k: &str| p2(&o[k], k).map_err(Error::Invalid);
    let at3 = |k: &str| p3(&o[k], k).map_err(Error::Invalid);
    let num = |k: &str, d: f64| f(o, k, d).map_err(Error::Invalid);
    let size = |k: &str, d: f64| pos(o, k, d).map_err(Error::Invalid);
    let outline = |k: &str| ring(&o[k], k).map_err(Error::Invalid);
    let material = CONCRETE.to_string();
    match table {
        "railing" => {
            let host = match o["stair"].as_i64() {
                Some(stair) => RailingHost::Stair {
                    stair,
                    side: match o["side"].as_str().unwrap_or("left") {
                        "left" => 0,
                        "right" => 1,
                        _ => return Err(bad("side is left or right".into())),
                    },
                },
                None => {
                    let list = o["path"].as_array().ok_or_else(|| bad("a railing needs path or stair".into()))?;
                    let pts = list.iter().map(|p| p3(p, "path")).collect::<Result<Vec<_>, _>>().map_err(bad)?;
                    RailingHost::Path(pts)
                }
            };
            m.add_railing(&RailingSpec::new(level, host))
        }
        "ramp" => m.add_ramp(&RampSpec::new(level, o["top_level"].as_i64(), outline("path")?)),
        "iso_footing" => {
            let column = o["column"].as_i64();
            let side = |i: usize, d: f64| match o["size"].get(i) {
                None => Ok(d),
                Some(v) => v.as_f64().filter(|x| *x > 0.0).ok_or_else(|| bad("size must be above zero".into())),
            };
            m.add_footing(&FootingSpec {
                level,
                column,
                at: if column.is_some() && o["at"].is_null() { (0.0, 0.0) } else { at2("at")? },
                rotation: 0.0,
                round: false,
                steps: vec![FootingStep { w: side(0, 1.2)?, l: side(1, 1.2)?, h: side(2, 0.5)? }],
                top_offset: num("top_offset", 0.0)?,
                material,
            })
        }
        "strip_footing" => {
            let wall = o["wall"].as_i64();
            let (a, b) = match wall {
                Some(w) => m.sql().query_row("SELECT ax,ay,bx,by FROM wall WHERE id=?1", [w], |r| {
                    Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
                })?,
                None => (at2("a")?, at2("b")?),
            };
            let bulge = match wall {
                Some(w) => m.wall_bulge(w)?,
                None => 0.0,
            };
            let spec = StripFootingSpec {
                level,
                wall,
                a,
                b,
                bulge,
                width: size("width", 0.6)?,
                depth: size("depth", 0.4)?,
                ecc: 0.0,
                top_offset: num("top_offset", 0.0)?,
                material,
            };
            m.add_strip_footings(&[spec])?.first().copied().ok_or_else(|| bad("no footing was made".into()))
        }
        "raft" => m.add_raft(&RaftSpec {
            level,
            ring: outline("ring")?,
            thickness: size("thickness", 0.4)?,
            edge_width: 0.0,
            edge_depth: 0.0,
            top_offset: num("top_offset", 0.0)?,
            material,
        }),
        "brace" => {
            let (a, b) = (at3("a")?, at3("b")?);
            let member_type = member(m, o, "type", STEEL)?;
            m.add_brace(&BraceSpec { level, member_type, a, b, start: None, end: None, rotation: 0.0 })
        }
        "truss" => {
            let (a, b) = (at3("a")?, at3("b")?);
            let word = |k: &str, d: &str, ok: &[&str]| {
                let w = o[k].as_str().unwrap_or(d).to_string();
                if ok.contains(&w.as_str()) { Ok(w) } else { Err(bad(format!("{k} is one of {}", ok.join(", ")))) }
            };
            let (web, chord) =
                (word("web", "pratt", &["pratt", "howe", "warren"])?, word("chord", "flat", &["flat", "pitched"])?);
            let panels = match &o["panels"] {
                J::Null => 6,
                v => v.as_u64().filter(|n| *n <= 1000).ok_or_else(|| bad("panels must be a whole number".into()))?,
            };
            let height = size("height", 1.5)?;
            let chord_type = member(m, o, "type", STEEL)?;
            let web_type = if o["web_type"].is_null() { chord_type } else { member(m, o, "web_type", STEEL)? };
            m.add_truss(&TrussSpec {
                level,
                web: TrussWeb::parse(&web),
                chord: TrussChord::parse(&chord),
                a,
                b,
                height,
                heel: 0.0,
                panels: panels as usize,
                chord_type,
                web_type,
            })
        }
        "beam_system" => {
            let (ring, holes) = (outline("ring")?, rings(&o["holes"]).map_err(bad)?);
            let (z, spacing) = (num("z", 0.0)?, size("spacing", 1.0)?);
            let member_type = member(m, o, "type", STEEL)?;
            m.add_beam_system(&BeamSystemSpec {
                level,
                member_type,
                ring,
                holes,
                start_edge: None,
                z,
                angle: 0.0,
                spacing,
                layout: BeamLayout::parse_with("spacing", 0),
                end_gap: 0.0,
                zjust: Just::Center,
            })
        }
        "ref_plane" => m.add_ref_plane(&text_field(o, "name"), at2("a")?, at2("b")?),
        "room_sep" => m.add_room_sep(&SepSpec { level, a: at2("a")?, b: at2("b")? }),
        "zone" => {
            let rooms = o["rooms"].as_array().map(|v| v.iter().filter_map(J::as_i64).collect()).unwrap_or_default();
            m.add_zone(&ZoneSpec { name: text_field(o, "name"), rooms })
        }
        other => Err(bad(format!("{other} cannot be created here"))),
    }
}
