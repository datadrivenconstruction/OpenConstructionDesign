// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Read tools. They see only the scratch copy, and every reply goes through `fmt::Out`.

use super::card;
use ddc_ai::refusal::{self, RefusalCode};
use ddc_ai::registry::{CmdError, ErrorCode};
use super::fmt::{self, Out, Reply};
use super::plan::{self, ElRef, IdOrNew};
use super::rows::{self, element_materials};
use super::session::{Core, Done, FromWorker, Handler};
use super::sets::{norm_cat, parse_cursor, parse_set, ref_cat, table_of, Key};
use super::tools_write::target_of;
use crate::query::{self, Row};
use ddc_ai::catalog;
use ddc_ai::CallCx;
use ddc_gen::ParamKind;
use ddc_model::checks::{CheckScope, Finding, Fix, Severity};
use ddc_model::{ClashParams, ClashSide, ElKey, CLASH_CATS};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

const PAGE: usize = 50;
const MAX_FINDINGS: usize = ddc_ai::limits::FINDINGS.us();
const MAX_COLS: usize = ddc_ai::limits::SCHED_COLS.us();
/// How many rows a filter tests between looks at the cancel token.
const CANCEL_EVERY: usize = 4096;

// A slice: the count can never drift from the entries.
pub const HANDLERS: &[(&str, Handler)] = &[
    ("query_spatial", query_spatial),
    ("history_recent", super::history::history_recent),
    ("mark_checkpoint", mark_checkpoint),
    ("build_state", super::build_state::build_state),
    ("list_clashes", super::coord_tool::list),
    ("measure", super::measure_tool::measure),
    ("measure_list", super::measure_tool::measure_list),
    ("measure_eval", super::measure_tool::measure_eval),
    (catalog::SITE_CONTEXT, super::site_tool::site_context),
    (catalog::CONVERT_COORDINATES, super::site_tool::convert_coordinates),
    (catalog::SCOPE_GET, super::scope_tools::scope_get),
    ("get_reference", super::reference::get_reference),
    (catalog::ATTACHMENTS_LIST, super::attach::attachments_list),
    (catalog::ATTACHMENTS_READ, super::attach::attachments_read),
    ("create_schedule", super::sched_tool::create_schedule),
    ("export_dwg", export_dwg),
    ("query_relations", query_relations),
    ("query_topology", query_topology),
    ("get_card", get_card),
    ("model_summary", model_summary),
    ("get_context", get_context),
    ("list_levels", list_levels),
    ("list_loads", list_loads),
    ("list_materials", list_materials),
    ("list_types", list_types),
    ("list_params", list_params),
    ("describe_category", describe_category),
    ("query_elements", query_elements),
    ("page", page),
    (catalog::VIEW_SNAPSHOT, view_snapshot),
    (catalog::RENDER_PLAN, render_plan),
    (catalog::RENDER_3D, render_3d),
    (catalog::RENDER_SHEET, render_sheet),
    ("check_drawings", super::dset_tool::check_drawings),
    ("get_element", get_element),
    (ddc_ai::catalog::ELEM_DESCRIBE, super::elem_tools::elem_describe),
    ("quantities", quantities),
    ("schedule", schedule),
    ("export_schedule", export_schedule),
    ("run_checks", run_checks),
    ("clash", clash),
    ("check_layout", check_layout),
    ("plan_rooms", super::plan_rooms::plan_rooms),
    ("get_plan", get_plan),
    ("list_generators", list_generators),
    ("describe_generator", describe_generator),
    ("script_recipes", script_recipes),
    ("list_options", list_options),
    ("list_issues", list_issues),
    ("list_hidden", list_hidden),
    ("list_groups", list_groups),
    ("list_unused", list_unused),
    ("list_boundary_links", list_boundary_links),
    ("find_missing", find_missing),
    ("check_requirements", check_requirements),
    ("requirements_report", requirements_report),
    ("check_ids", super::ids_tool::check_ids),
    ("export_ids_report", super::ids_tool::export_ids_report),
];

/// "N of M lack X": the gaps as refs and a frozen set, which the fill targets as `{"set": id}`.
fn find_missing(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let w = str_arg(a, "category")?;
    let param = str_arg(a, "param")?;
    let cat = norm_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
    let pcat = super::tools_write::param_cat_word(cat);
    let m = c.ed.model.find_missing(&pcat, param).map_err(|e| e.to_string())?;
    let keys: Vec<Key> = m.ids.iter().map(|id| Key { cat, id: *id }).collect();
    let refs: Vec<J> = keys.iter().take(PAGE).map(|k| json!(k.text())).collect();
    let n = keys.len();
    let marks = c.marks_of(&keys);
    let set = c.sets.add_marked(keys, vec![], marks);
    let mut o = out(c);
    let what = format!("{n} of {} {cat} lack {}", m.total, fmt::text(param));
    o.put("summary", &json!(what));
    o.put("missing", &json!(n));
    o.put("total", &json!(m.total));
    o.put("set", &json!(format!("s{set}")));
    if n > 0 {
        let next = format!(
            "update_elements with target {{\"set\": \"s{set}\"}} drafts the fill; \
             the person reviews and verifies the values"
        );
        o.put("next", &json!(next));
    }
    o.list("refs", &refs);
    if n > PAGE {
        o.put("more", &json!(n - PAGE));
    }
    Ok(o.finish().into())
}

fn str_arg<'a>(a: &'a J, k: &str) -> Result<&'a str, String> {
    a[k].as_str().ok_or_else(|| format!("{k} must be text"))
}

pub(super) fn str_list(a: &J) -> Vec<String> {
    a.as_array()
        .map(|v| {
            v.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn out(c: &Core) -> Out {
    let mut o = Out::new(c.max_chars);
    if c.ed.model.old_figures() {
        o.put("note", &serde_json::json!(crate::file_pick::OLD_NOTE));
    }
    o
}

fn level_name(c: &Core, id: i64) -> String {
    c.ed.levels()
        .into_iter()
        .find(|l| l.0 == id)
        .map_or_else(|| id.to_string(), |l| l.1)
}

/// Selected ids listed by `get_context`; past this the reply carries counts and a set.
const SELECTION_SHOWN: usize = 50;
const BIG_SELECTION_HINT: &str = "The selection is large: only the first ids are listed. \
Call page with selection_set as set and selection_next as cursor to read the rest; \
selection_set is frozen at this call and works as the target of a write; \
use query_elements to narrow it down.";

/// Counts per category and how many ids were left out, only for a selection over the cap.
fn selection_summary(sel: &[Key]) -> Option<(J, usize)> {
    if sel.len() <= SELECTION_SHOWN {
        return None;
    }
    let mut by_cat: HashMap<String, usize> = HashMap::new();
    for k in sel {
        *by_cat.entry(k.cat.to_string()).or_default() += 1;
    }
    Some((fmt::facet(by_cat), sel.len() - SELECTION_SHOWN))
}

/// The `page` cursor right after the listed ids of a big selection.
fn selection_next(set: u32) -> String {
    format!("s{set}@{SELECTION_SHOWN}")
}

fn get_context(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    // units and phase: a change of them touches whatever is built on this answer
    c.reads.meta = true;
    let t = c.ed.model.model_totals().map_err(|e| e.to_string())?;
    let sel = c.selection_keys();
    let mut o = out(c);
    o.put("view", &json!(c.view.view));
    o.put("program", &json!({"name": "OpenConstructionDesign", "version": env!("CARGO_PKG_VERSION")}));
    o.put(
        "level",
        &json!({"id": c.view.level, "name": level_name(c, c.view.level)}),
    );
    o.put(
        "units",
        &json!(if c.view.units == crate::units::Units::Metric {
            "metric"
        } else {
            "imperial"
        }),
    );
    o.put("selected", &json!(sel.len()));
    // what the user can do at this step (keys and current values), data only
    o.put("now", &c.ed.ix.describe(&c.ed));
    let depth = c.ed.model.depth_settings().map_err(|e| e.to_string())?;
    o.put("depth", &crate::depth_ui::settings_json(&depth));
    let big = selection_summary(&sel);
    if let Some((by_cat, more)) = &big {
        // a big selection goes as counts and a frozen set: the ids stay out of the context
        let marks = c.marks_of(&sel);
        let set = c.sets.add_marked(sel.clone(), vec![], marks);
        o.put("selection_by_cat", by_cat);
        o.put("selection_set", &json!(format!("s{set}")));
        o.put("selection_next", &json!(selection_next(set)));
        o.put("selection_more", &json!(more));
        o.put("hint", &json!(BIG_SELECTION_HINT));
    }
    o.put(
        "selection",
        &J::from(sel.iter().take(SELECTION_SHOWN).map(Key::text).collect::<Vec<_>>()),
    );
    if let Some(b) = c.view.bounds {
        o.put("bounds", &json!({
            "min": [fmt::num(f64::from(b.min.x)), fmt::num(f64::from(b.min.y)), fmt::num(f64::from(b.min.z))],
            "max": [fmt::num(f64::from(b.max.x)), fmt::num(f64::from(b.max.y)), fmt::num(f64::from(b.max.z))],
        }));
    }
    let all = rows::rows(&c.ed);
    let off = c.ed.model.not_counted().unwrap_or_default();
    let count = |cat: &str| all.iter().filter(|r| r.cat == cat && !ddc_model::left_out(&off, cat, r.id())).count();
    o.put("totals", &json!({
        "walls": t.walls, "doors": t.doors, "windows": t.windows, "slabs": t.slabs, "rooms": t.rooms, "curtains": t.curtains,
        "solids": count("solid"), "masses": count("mass"),
        "wall_volume": fmt::num(t.wall_volume), "slab_area": fmt::num(t.slab_area), "room_area": fmt::num(t.room_area),
        "area_bases": "room_area = net sum of the room floors, walls outside; slab_area = gross slab plan area, walls inside; two bases, never subtract one from the other",
    }));
    // applied generated projects with the spec revise_project patches
    let projects: Vec<J> = super::project_plan::stored(&c.ed.model)
        .unwrap_or_default()
        .into_iter()
        .map(|(pid, head)| json!({"id": pid, "spec": head["input"]}))
        .collect();
    if !projects.is_empty() {
        o.list("projects", &projects);
    }
    Ok(o.finish().into())
}

fn list_levels(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let items: Vec<J> =
        c.ed.levels()
            .into_iter()
            .map(|l| json!({"id": l.0, "name": l.1, "elevation": fmt::num(l.2)}))
            .collect();
    let mut o = out(c);
    o.list("levels", &items);
    Ok(o.finish().into())
}


/// Two decimals, as the load cases window and the write card say it.
fn tonnes(force: f64) -> J {
    fmt::num((force / 9806.65 * 100.0).round() / 100.0)
}

/// Stored gravity loads element by element, with who set each and the tonnes per load case.
fn list_loads(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let wanted: Option<Vec<(String, i64)>> = a["elements"].as_array().map(|refs| {
        refs.iter()
            .filter_map(|r| {
                let (cat, id) = r.as_str()?.split_once(':')?;
                Some((table_of(cat).to_string(), id.parse().ok()?))
            })
            .collect()
    });
    let case = a["case"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let filters = super::modify_plan::load_filters(&c.ed);
    let rows = c.ed.model.load_rows_with(wanted.as_deref(), &filters).map_err(|e| e.to_string())?;
    let mut per_case: Vec<(String, f64)> = vec![];
    let mut items: Vec<J> = vec![];
    for r in rows.iter().filter(|r| case.is_none_or(|c| r.case.eq_ignore_ascii_case(c))) {
        match per_case.iter_mut().find(|c| c.0 == r.case) {
            Some(c) => c.1 += r.force,
            None => per_case.push((r.case.clone(), r.force)),
        }
        let cat = match r.table.as_str() {
            "slab" => "floor",
            "col" => "column",
            other => other,
        };
        let unit = match r.kind.as_str() {
            "area" => "kN/m2",
            "line" => "kN/m",
            _ => "kN",
        };
        let si = ["p", "q1", "f"].iter().find_map(|k| r.value[*k].as_f64()).unwrap_or(0.0);
        let who = match r.src.as_str() {
            "manual" => "person",
            "ai:assumption" => "assumption confirmed",
            other => other,
        };
        items.push(json!({"element": format!("{cat}:{}", r.element), "case": r.case, "category": r.category,
            "kind": r.kind, "value": fmt::num(si / 1000.0), "unit": unit, "who": who, "why": r.why,
            "tonnes": tonnes(r.force)}));
        if let (Some(q), Some(item)) = (&r.filter, items.last_mut()) {
            item["from_filter"] = json!(q);
        }
        // where on the element: metres from its start
        for (key, name) in [("x1", "from"), ("x2", "to"), ("x", "at")] {
            if let (Some(x), Some(item)) = (r.value[key].as_f64(), items.last_mut()) {
                item[name] = json!(fmt::num(x));
            }
        }
    }
    let totals: Vec<J> =
        per_case.iter().map(|c| json!({"case": c.0, "tonnes": tonnes(c.1)})).collect();
    let mut o = out(c);
    o.put("totals_downwards", &J::Array(totals));
    let unresolved: Vec<&String> = filters.iter().filter(|f| f.1.is_err()).map(|f| &f.0).collect();
    if !unresolved.is_empty() {
        o.put("unresolved_filter_loads", &json!(unresolved));
    }
    o.list("loads", &items);
    Ok(o.finish().into())
}

fn list_materials(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let items = super::materials::rows(&c.ed.model);
    let gaps = c.ed.model.material_gaps().map(|g| g.len()).unwrap_or(0);
    let mut o = out(c);
    o.put("total", &json!(items.len()));
    o.put("elements_without_look", &json!(gaps));
    // a long project list must not starve the library the assistant picks looks from
    let half = o.left() / 2;
    o.list_capped("materials", &items, half);
    o.list("library", &super::materials::library());
    Ok(o.finish().into())
}

fn types_of(c: &Core, table: &str) -> Vec<J> {
    if table == "comp_type" {
        return rows::sql_rows(
            &c.ed.model,
            "SELECT t.id, f.name, t.name FROM comp_type t JOIN comp_family f ON f.id=t.family ORDER BY f.name, t.name",
            |r| {
                let id: i64 = r.get(0)?;
                Ok(json!({"ref": format!("comp_type:{id}"), "family": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?}))
            },
        );
    }
    rows::sql_rows(
        &c.ed.model,
        &format!("SELECT id, name FROM {table} ORDER BY name"),
        |r| {
            let id: i64 = r.get(0)?;
            Ok(json!({"ref": format!("{table}:{id}"), "name": r.get::<_, String>(1)?}))
        },
    )
}

fn list_types(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let tables: Vec<&str> = match a["cat"].as_str() {
        None => vec!["wall_type", "slab_type", "member_type", "comp_type"],
        Some(w) => {
            match plan::type_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))? {
                "wall" => vec!["wall_type"],
                "floor" | "roof" | "ceiling" => vec!["slab_type"],
                "column" | "beam" => vec!["member_type"],
                "comp" | "door" | "window" | "opening" => vec!["comp_type"],
                _ => vec![],
            }
        }
    };
    let items: Vec<J> = tables.iter().flat_map(|t| types_of(c, t)).collect();
    let mut o = out(c);
    o.put("total", &json!(items.len()));
    let skip = a["offset"].as_u64().map_or(0, |n| n as usize).min(items.len());
    let left = &items[skip..];
    // the page leaves room for the line that names the next one
    let cap = o.left().saturating_sub(120);
    let n = o.list_capped("types", left, cap);
    if n < left.len() {
        o.put("next", &json!({"offset": skip + n}));
    }
    Ok(o.finish().into())
}

fn list_params(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let defs = match a["cat"].as_str() {
        None => c.ed.model.params(),
        Some(w) => {
            let cat = norm_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
            c.ed.model
                .params_for(&super::tools_write::param_cat_word(cat))
        }
    }
    .map_err(|e| e.to_string())?;
    let items: Vec<J> = defs
        .iter()
        .map(|d| json!({"name": d.spec.name, "ptype": d.spec.ptype.key(), "per_type": d.spec.per_type, "unit": d.spec.unit, "group": d.spec.group, "cats": d.spec.categories}))
        .collect();
    let mut o = out(c);
    o.put("total", &json!(items.len()));
    o.list("params", &items);
    Ok(o.finish().into())
}

/// Lazy schema of a category: the fields `create_elements` and `update_elements` understand.
pub(super) fn category_fields(cat: &str) -> Option<J> {
    let level = "level: level id, default the current level";
    let geometry = "numbers in metres, z above the level";
    Some(match cat {
        "wall" => json!({"create": ["a [x,y]", "b [x,y]", level, "height (default: up to the level above; a top on the next level is bound to it and follows its moves)", "base_offset (0)", "type wall_type ref or name"], "edit": ["type", "level", "height", "offset", "name", "lean (degrees toward the wall's left, straight flat-topped walls)", "top_scale (top/base thickness ratio)"]}),
        "door" | "window" => json!({"create": ["wall ref, may be wall:nK", "along: metres from the wall start to the nearer jamb", "centre: metres from the wall start to the middle of the opening, instead of along", "type: a library type name, gives the sizes left out", "width", "height", "sill", "hinge: which jamb the leaf hangs on", "opens_into: the room the leaf swings into"], "edit": ["width", "height", "sill"], "types": super::room_cmd::opening_types_json(cat), "note": "marks (D1, W1, ...) number the openings of one kind and size on the drawings"}),
        "floor" => json!({"create": ["outer [[x,y],...]", "holes", level, "offset", "type slab_type ref or name"], "edit": ["type", "level", "offset", "outer [[x,y],...] keeps the id and the holes", "holes", "slope [x, y, rise per m in x, rise per m in y]: 0.02 is 2 percent", "tapers [[gradient m per m, minimum thickness m, [[x,y] drains,..]],...] insulation wedge over the slab, one left out is deleted", "shape {mode varying or constant, vertices [[ring, index, dz],..], points [[x,y,dz],..], lines [[ax,ay,bx,by,dza,dzb],..]} or {drain [x,y,depth]}: elevations of the top in m, none clears"]}),
        "room" => json!({"create": ["point [x,y] inside the room", "name", "number", "height", "kind (office, living, corridor, stair, wc, technical, ...)", level], "edit": ["name", "mark", "height"]}),
        "column" => json!({"create": ["at [x,y]", "type member_type ref or name (a catalogue section such as HEB 300 is added; none: sized for the height)", level, "top_level (with no top_offset either: the level above)", "base_offset", "top_offset", "rotation in degrees, counter-clockwise", "structural", "top_at [x,y] top point of a slanted (V, raked) column"], "edit": ["parameters, type (name or id), own fields: level, top_level, base_offset, top_offset, x, y, rotation in degrees, top_at"]}),
        "beam" => json!({"create": ["a [x,y,z]", "b [x,y,z] (an end within 0.3 m of a column, beam or wall top lands on it; a beam already there is not placed twice)", "zjust bottom|center|top: the part of the depth on the line (none: top for a level beam at a storey's elevation, else center)", "type member_type ref or name (a catalogue section such as IPE 300 is added; none: sized for the span)", level], "edit": ["parameters, type (name or id), own fields: level, top_level (level the end b hangs from, or none; z_end is then measured from it), a, b, z_start, z_end, rotation in degrees, start_ext, end_ext, yjust side_a|center|side_b, zjust bottom|center|top, bulge, join_start, join_end"]}),
        "comp" => json!({"create": ["type comp_type ref or name (list_types shows both; a name two families share needs the ref)", "at [x,y,z]; with a wall host: [distance from the wall start, offset left of its centreline, height]", "rotation in degrees, counter-clockwise", "host wall/floor/ceiling ref", "values {\"joint:<name>\": \"45deg\"} opens a movable part", level], "edit": ["parameters (project and family parameters by name: elem_describe comp:ID lists them, a JSON number in a length is metres, a text takes the tool units), replace_type, own fields: level, at, rotation in degrees, mirror", "joint:<name>: 45deg for a hinge, 200mm for a slide"]}),
        "ceiling" => json!({"create": ["outer", "holes", "height above the level", "type slab_type ref or name", level], "edit": ["parameters, type (name or id), own fields: level, outer, holes, height"]}),
        "roof" => json!({"create": ["ring [[x,y],...]", "slope degrees for all edges, none for flat", "overhang", "offset", "type slab_type ref or name", "vault {a, b, profile [[u,z],...], depth, arcs}: the profile stands over a->b (u from a) and is swept depth m to the left of a->b; barrel: a->b across the span, profile [[0,0],[span,0]], arcs [-2*rise/span]", level], "edit": ["parameters, type (name or id), own fields: slope in degrees, slopes per edge, ring, overhang, offset, fascia, level", "form gable, hip, shed, mansard or gambrel: the roof form tools' slopes (30 deg; mansard 70 and 25 deg, gambrel 60 and 25 deg), numbers may follow (hip 35; mansard 70 25 1.5: slope, upper slope, break height m), then slope or slopes in degrees change them", "walls: wall <id>, ... whose tops follow the roof underside in one step, or none", "edges [[fascia or gutter, profile, height shift m, rakes yes or no, shift out m, shift up m], [soffit, drop m, thickness m], [skylight, x, y, width m, length m, curb m],...] sets the whole list, one left out is deleted"]}),
        "stair" => json!({"create": ["origin [x,y]", "angle in deg", "shape straight|l|u|spiral (l, u: left, first; u: gap; spiral: radius and core in m, turn in deg)", "width (1.2)", "max_riser (0.18)", "landing (1.2)", "top_offset (0)", level, "top_level"], "edit": ["parameters, own fields: material, level, top_level, origin, angle in deg, base_offset, top_offset, width, thickness, landing, max_riser, tread, stringer_w, stringer_h, stair_shape straight|l|u, stair_turn left|right (l and u only)"]}),
        "mep" => json!({"create": ["system mep_system ref", "points [[x,y,z],...] absolute", "domain pipe|duct|tray|conduit (default pipe)", "dn (pipe)", "material (pipe)", "width and height (duct, tray)", "diameter (round duct, conduit)", "insulation (thickness, m)", "slope (percent, falls along the points)", level], "edit": ["parameters, own fields: slope in percent, angle in deg of the end heading, elevation of the start, length, points, dn, material (none|steel|copper|pvc|pp), system id, width, height, link_start and link_end (run <id> the end meets, nearest, or open), insulation, rotation in deg turns the section about the run's axis (a round section: width and height are its diameter)"], "system": "mep_system: make one with create_elements cat mep_system; elem_describe mep_system:ID reads flow, speed and findings; describe_category mep_system tells more", "prefer": "route_mep, supply_fixtures and power_devices route whole networks: state the intent, never hand-place points"}),
        "curtain" => json!({"create": ["a [x,y]", "b [x,y]", "bulge (arc from a to b, as a wall's; 0 straight)", "height", "name", "spacing [u,v]", "mullion [w,d]", "spandrel (solid band height)", level], "edit": ["level", "name", "offset", "base_offset", "height", "grid_u", "grid_v (spacing of the grid lines)", "mullion_w", "mullion_d", "border_w", "border_d", "panels [[u,v,kind],...] cells counted from 0, kind glazed|solid|door|window|empty", "mullions [[u|v,line,segment or null,section],...] one line or segment, section [w,d] or a diameter or none or default (back to the wall's own)"]}),
        "imported" => json!({"create": [], "edit": ["parameters only"]}),
        "solid" | "mass" => json!({"create": ["run_script: Lua part{} and blocks"], "edit": ["run_script"], "note": "type is the material name"}),
        "shaft" => json!({"create": ["ring [[x,y],...] outline of the opening", level, "top_level", "base_offset (0)", "top_offset (0)"], "edit": ["ring", "level", "top_level", "base_offset", "top_offset"], "note": "cuts every slab, ceiling and roof between its levels"}),
        "grid" => json!({"create": ["name", "a [x,y]", "b [x,y]"], "edit": ["name", "a", "b", "move with the grid tools"], "prefer": "create_grids makes a whole set from count, spacing, angle and labels"}),
        "steel_conn" => json!({"create": ["type connection key or auto", "members column/beam refs", "params key=value;...", level], "edit": ["parameters only"], "prefer": "connect_members: members alone for every typed node among them (any material), or omit members for every free steel node; suggest_connections first, check_connections after"}),
        _ => return None,
    })
    .map(|mut v: J| {
        v["units"] = json!(geometry);
        v
    })
}

/// `name` is among the fields `describe_category` lists for editing this category.
pub(super) fn is_edit_field(cat: &str, name: &str) -> bool {
    let Some(f) = category_fields(cat) else { return false };
    let listed = f["edit"].as_array().into_iter().flatten().filter_map(J::as_str);
    listed.flat_map(field_names).any(|w| w == name)
}

/// The words an entry of an edit list starts a field with: notes in brackets are not fields.
fn field_names(entry: &str) -> Vec<String> {
    let mut depth = 0i32;
    let plain: String = entry
        .chars()
        .filter(|c| {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => return depth == 0,
            }
            false
        })
        .collect();
    plain
        .split([',', ':', ';'])
        .flat_map(|p| p.split(" and "))
        .filter_map(|p| p.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// Lazy schema of a type table (`wall_type`, ...): what the type tools accept.
fn type_fields(table: &str) -> J {
    // the element category create_type takes for this table (a type table word is not one)
    let cat = match table {
        "wall_type" => "wall",
        "slab_type" => "floor",
        "member_type" => "column",
        _ => "comp",
    };
    let how = format!("create_type with cat {cat} (name, fields), or create_elements with cat {table} and items [{{name, fields}}]; replace_type retypes a target; list_types lists them");
    let mut j = match table {
        "wall_type" => json!({"create": ["name", "fields: layers", "create_type also takes layers [{material, thickness, function?}], exterior first, instead of fields.layers"], "edit": ["edit_wall_type: add, remove or resize a layer", "copy_types_from another project"], "how": &how, "read": "get_element wall_type:N lists the layers"}),
        "slab_type" => json!({"create": ["name", "fields: thickness and material (one layer), or layers"], "edit": ["parameters"], "how": &how, "used_by": "floor, roof, ceiling"}),
        "member_type" => json!({"create": ["name", "fields: material, shape", super::section_text::FORMS], "edit": ["parameters"], "how": &how, "used_by": "column, beam"}),
        _ => json!({"create": ["name", "family"], "edit": ["parameters"], "how": &how, "used_by": "comp, door, window"}),
    };
    j["create_cat"] = json!(cat);
    j
}

fn describe_category(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let w = str_arg(a, "cat")?;
    if w.trim() == super::mep_net_tools::WORD {
        let mut o = out(c);
        o.put("cat", &json!(w.trim()));
        o.put_own("fields", &super::mep_net_tools::fields());
        return Ok(o.finish().into());
    }
    if let Ok(table) = plan::type_table(w) {
        let mut o = out(c);
        o.put("cat", &json!(table));
        o.put_own("fields", &type_fields(table));
        return Ok(o.finish().into());
    }
    if let Some(fields) = super::elem_create::fields(w) {
        let mut o = out(c);
        o.put("cat", &json!(w.trim()));
        o.put_own("fields", &fields);
        return Ok(o.finish().into());
    }
    if matches!(w.trim().to_lowercase().as_str(), "level" | "levels" | "storey" | "story") {
        let mut o = out(c);
        o.put("cat", &json!("level"));
        o.put("fields", &json!({"list": "list_levels", "create": "create_level {title, name, elevation}",
            "edit": "edit_level {level, name, elevation}, or update_elements on level:N with set {name, elevation}", "delete": "delete_level"}));
        return Ok(o.finish().into());
    }
    let cat = norm_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
    let fields = category_fields(cat).ok_or_else(|| format!("{cat} cannot be created"))?;
    let mut o = out(c);
    o.put("cat", &json!(cat));
    o.put_own("fields", &fields);
    Ok(o.finish().into())
}

pub(crate) fn row_value(r: &Row, field: &str, level: &dyn Fn(i64) -> String) -> J {
    match field {
        "ref" => json!(rows::key_of(r).text()),
        "cat" | "category" => json!(r.cat),
        "type" => json!(r.ty),
        "lvl" | "level" => json!(level(r.level)),
        "name" => json!(r.name),
        "mark" => json!(r.mark),
        "id" => json!(r.id()),
        _ => {
            let k = query::canon(field);
            if let Some(n) = r.nums.iter().find(|n| n.0 == k) {
                return fmt::num(n.1);
            }
            let low = field.to_lowercase();
            r.props
                .iter()
                .find(|p| p.0 == low || p.0 == k)
                .map_or(J::Null, |p| json!(p.1))
        }
    }
}

/// One cell of a query or page row: the row's own values, and where it stands (`bbox`, `outline`).
fn cell(m: &ddc_model::Model, r: &Row, field: &str, level: &dyn Fn(i64) -> String) -> J {
    match field {
        "bbox" => super::read_geom::bbox(m, r.cat, r.id()).unwrap_or(J::Null),
        "outline" => super::read_geom::outline(m, r.cat, r.id()).unwrap_or(J::Null),
        "axis" => super::read_geom::axis(m, r.cat, r.id()).unwrap_or(J::Null),
        "wall" | "along" if matches!(r.cat, "door" | "window" | "opening") => m
            .sql()
            .query_row("SELECT wall, along FROM opening WHERE id=?1", rusqlite::params![r.id()], |q| Ok((q.get::<_, i64>(0)?, q.get::<_, f64>(1)?)))
            .map_or(J::Null, |(w, along)| if field == "wall" { json!(format!("wall:{w}")) } else { fmt::num(along) }),
        _ => match row_value(r, field, level) {
            J::Null if r.cat == "comp" => family_cell(m, r.id(), field).unwrap_or(J::Null),
            v => v,
        },
    }
}

/// A component's value of a family parameter: a row carries only what the project stores.
fn family_cell(m: &ddc_model::Model, id: i64, field: &str) -> Option<J> {
    let f = m.family(crate::fam_params_ui::family_of(m, id)?).ok()?;
    let k = query::canon(field);
    let low = field.to_lowercase();
    let same = |s: &str| s.to_lowercase() == low || query::canon(s) == k;
    let name = &f.params.iter().find(|p| same(&p.name) || same(&f.label(&p.name)))?.name;
    let s = m.component(id).ok()?;
    let res = f.resolve(&m.comp_type_values(s.ctype).ok()?, &s.values).ok()?;
    res.num(name).map(fmt::num).or_else(|| res.texts.get(name).map(|t| json!(t)))
}

fn columns(fields: &[String]) -> Vec<String> {
    let mut cols: Vec<String> = ["ref", "type", "lvl"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for f in fields {
        if !cols.contains(f) && cols.len() < MAX_COLS {
            cols.push(f.clone());
        }
    }
    cols
}

/// The asked columns no element of this model has, each with the nearest name: their cells are
/// null for that reason, not because the value is empty.
fn unknown_fields(ed: &crate::editor::Editor, fields: &[String]) -> Option<String> {
    const OWN: [&str; 14] = ["wall", "along", "ref", "cat", "category", "type", "lvl", "level", "name", "mark", "id", "bbox", "outline", "axis"];
    let known = plan::filter_key_names(ed);
    let mut all: Vec<&str> = OWN.to_vec();
    all.extend(known.iter().map(String::as_str));
    let bad: Vec<String> = fields
        .iter()
        .filter(|f| !all.contains(&f.to_lowercase().as_str()) && !all.contains(&query::canon(f).as_str()))
        .map(|f| match ddc_ai::schema::closest_name(f, &all) {
            Some(n) => format!("{} (did you mean {n}?)", fmt::clip(f, 40)),
            None => fmt::clip(f, 40),
        })
        .collect();
    (!bad.is_empty()).then(|| format!("no element has {}; fields: {}", bad.join(", "), fmt::clip(&all.join(", "), 300)))
}

fn level_lookup(c: &Core) -> HashMap<i64, String> {
    c.ed.levels().into_iter().map(|l| (l.0, l.1)).collect()
}

/// The rows a test accepts; Cancel stops the walk over a big model.
fn matching<'a>(
    all: &'a [Row],
    cx: &CallCx<'_>,
    test: impl Fn(&Row) -> bool,
) -> Result<Vec<&'a Row>, String> {
    let mut hits = vec![];
    for (i, r) in all.iter().enumerate() {
        if i % CANCEL_EVERY == 0 && cx.cancel.is_cancelled() {
            return Err("cancelled".to_string());
        }
        if test(r) {
            hits.push(r);
        }
    }
    Ok(hits)
}

fn query_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let filter = str_arg(a, "filter")?;
    let bad = |e: String| CmdError::wire(ErrorCode::InvalidArgs, format!("filter {}: {e}", fmt::text(filter)));
    query::check_tool_numbers(filter).map_err(bad)?;
    let q = query::parse(filter).map_err(|e| bad(e.to_string()))?;
    if !q.set.is_empty() {
        return Err(bad("a filter cannot assign values".to_string()));
    }
    let q = query::Query { expr: query::ref_terms(q.expr, filter), ..q };
    plan::check_filter_keys(&c.ed, &q.expr)?;
    let limit = a["limit"].as_u64().map_or(PAGE, |n| (n as usize).min(200));
    let offset = a["offset"].as_u64().map_or(0, |n| n as usize);
    let fields = str_list(&a["fields"]);
    let levels = level_lookup(c);
    let level = |id: i64| levels.get(&id).cloned().unwrap_or_else(|| id.to_string());
    // a colouring may be by a stored property of any hit
    let all = if fields.iter().any(|f| rows::computed(f)) {
        rows::listed_for(&c.ed, Some(rows::FACADE))
    } else if a["color"].as_str().is_some() {
        rows::listed_for(&c.ed, Some(filter))
    } else {
        rows::listed_to_test(&c.ed, filter, &q.expr)
    };
    let env = query::Env::tool(&c.ed);
    query::unknown_names(&q.expr, &env)?;
    let f = query::Filter::new(&q.expr, &env);
    let hits: Vec<&Row> = matching(&all, cx, |r| f.test(r))?;
    let unasked = super::plan::unasked_keys(&c.ed, filter);
    // counted by borrowed keys: a String per hit is most of the time of a large answer
    let (mut on_level, mut of_type, mut of_cat): (HashMap<i64, usize>, HashMap<&str, usize>, HashMap<&str, usize>) =
        Default::default();
    for r in &hits {
        *on_level.entry(r.level).or_default() += 1;
        *of_type.entry(r.ty.as_str()).or_default() += 1;
        *of_cat.entry(r.cat).or_default() += 1;
    }
    let owned = |m: HashMap<&str, usize>| m.into_iter().map(|(k, n)| (k.to_string(), n)).collect::<HashMap<String, usize>>();
    let (by_type, by_cat) = (owned(of_type), owned(of_cat));
    let mut by_level: HashMap<String, usize> = HashMap::new();
    for (l, n) in on_level {
        *by_level.entry(level(l)).or_default() += n;
    }
    let mut facets = json!({"cat": fmt::facet(by_cat.clone()), "level": fmt::facet(by_level), "type": fmt::facet(by_type)});
    if let Some(o) = family_twins(&all, &hits, &by_cat) {
        facets["components_of_category"] = o;
    }
    let keys: Vec<Key> = hits.iter().map(|r| rows::key_of(r)).collect();
    let total = keys.len();
    let found: Vec<(&str, i64)> = keys.iter().map(|k| (k.cat, k.id)).collect();
    if let Some(why) = query::ambiguous_id(filter, &found) {
        facets["ambiguous"] = json!(why);
    }
    if let Some(unknown) = unknown_fields(&c.ed, &fields) {
        facets["unknown_fields"] = json!(unknown);
    }
    let mut read_as = vec![];
    query::bare_lengths(&q.expr, c.ed.tool.units, &mut read_as);
    if !read_as.is_empty() {
        facets["read_as"] = json!(read_as);
    }
    c.reads.filter(c.ed.model.sql(), &q.expr, &keys);
    super::view_tools::query_card(c, &all, filter, &q.expr, &keys);
    let show = a["show"].as_str();
    let color = a["color"].as_str().map(str::trim).filter(|s| !s.is_empty());
    let view = match (show, color) {
        (None, None) => None,
        _ => Some(super::view_tools::show_hits(c, &all, &keys, show, color)?),
    };
    let marks = c.marks_of(&keys);
    let set = c.sets.add_marked(keys, fields.clone(), marks);
    c.sets.note_unasked(set, unasked);
    // every room has the type "Room": without its name and number the rows say nothing
    let shown = match fields.is_empty() && !hits.is_empty() && hits.iter().all(|r| r.cat == "room") {
        true => vec!["mark".to_string(), "name".to_string()],
        false => fields,
    };
    let cols = columns(&shown);
    let model = &c.ed.model;
    // only the page is completed: a row the filter saw in full has its properties already
    let page: Vec<&Row> = hits.iter().skip(offset).take(limit).copied().collect();
    let page = if rows::is_light(&all) { rows::with_stored(model, &page) } else { page.into_iter().cloned().collect() };
    let rows_iter = page.iter().map(|r| {
        cols.iter()
            .map(|k| cell(model, r, k, &level))
            .collect::<Vec<J>>()
    });
    Ok(fmt::page(
        c.max_chars,
        set,
        total,
        view.as_ref(),
        Some(&facets),
        &cols,
        rows_iter,
        offset,
        limit,
    )
    .into())
}

fn bad_cursor(s: &str) -> String {
    format!("bad cursor: {}; give the cursor text a page result returned, such as s3@50 (set, @, offset)", fmt::text(s))
}

/// Components outside the hits whose family declares a category the hits have (a lift landing
/// door to doors): counted apart, so a door total and the IFC door count can be told apart.
fn family_twins(all: &[Row], hits: &[&Row], by_cat: &HashMap<String, usize>) -> Option<J> {
    let took: std::collections::HashSet<i64> = hits.iter().filter(|r| r.cat == "comp").map(|r| r.id()).collect();
    let mut out = serde_json::Map::new();
    for cat in by_cat.keys().filter(|c| *c != "comp") {
        let twins: Vec<&Row> = all
            .iter()
            .filter(|r| r.cat == "comp" && !took.contains(&r.id()))
            .filter(|r| r.props.iter().any(|p| p.0 == rows::FAMILY_CATEGORY && p.1 == *cat))
            .collect();
        if twins.is_empty() {
            continue;
        }
        let mut families: Vec<String> =
            twins.iter().map(|r| fmt::text(r.ty.split(':').next().unwrap_or(&r.ty).trim())).collect();
        families.sort();
        families.dedup();
        families.truncate(10);
        out.insert(
            cat.clone(),
            json!({"count": twins.len(), "families": families,
                "filter": format!("category=comp {}={cat}", rows::FAMILY_CATEGORY),
                "note": format!("components whose family is a {cat}, such as a lift landing door: not in this count; an IFC export counts those its family exports as Ifc{} with the {cat}s", ifc_word(cat))}),
        );
    }
    (!out.is_empty()).then_some(J::Object(out))
}

/// Columns, beams and masses of the target as quantities for the estimate: volume and surface from the
/// member tables, the length of a beam, the storey and the type name of its row.
fn member_qtys(c: &Core, want: &std::collections::HashSet<(String, i64)>) -> Vec<ddc_io::takeoff::MemberQty> {
    let all = rows::listed(&c.ed);
    let levels = level_lookup(c);
    let row: HashMap<(&'static str, i64), &Row> =
        all.iter().filter(|r| r.cat == "column" || r.cat == "beam" || r.cat == "mass").map(|r| ((rows::key_of(r).table(), r.id()), r)).collect();
    rows::element_materials(&c.ed.model)
        .into_iter()
        .filter(|q| (q.table == "col" || q.table == "beam" || q.table == "mass") && want.contains(&(q.table.to_string(), q.id)))
        .map(|q| {
            let r = row.get(&(q.table, q.id));
            ddc_io::takeoff::MemberQty {
                element_key: format!("{}:{}", q.table, q.id),
                element_type: match q.table {
                    "col" => "Column",
                    "mass" => "Mass",
                    _ => "Beam",
                }
                .into(),
                storey: r.and_then(|r| levels.get(&r.level).cloned()),
                type_name: r.map(|r| r.ty.clone()).unwrap_or_default(),
                material: q.label(),
                length_m: r.and_then(|r| r.nums.iter().find(|n| n.0 == "length").map(|n| n.1)),
                surface_m2: q.area,
                volume_m3: q.volume,
            }
        })
        .collect()
}

/// Materials named in a cost reply; the rest are counted.
const COST_MATERIALS: usize = 30;

/// `quantities` grouped by cost: the offline estimate of the export (layer quantity times the
/// material's rate). A material without a usable rate is listed with its quantities, and a total
/// with nothing priced is `null` with the reason, never a 0 that reads as free.
fn cost_estimate(c: &mut Core, wanted: &std::collections::HashSet<(&'static str, i64)>) -> Result<Done, String> {
    let want: std::collections::HashSet<(String, i64)> = wanted.iter().map(|w| (w.0.to_string(), w.1)).collect();
    let layers: Vec<ddc_io::takeoff::LayerRow> = ddc_io::takeoff::collect_layers_ro(&c.ed.model)?
        .into_iter()
        .filter(|(k, _)| want.contains(k))
        .map(|x| x.1)
        .collect();
    let members = member_qtys(c, &want);
    let est = ddc_io::takeoff::estimate_with(&c.ed.model, &layers, &members)?;
    let missing: Vec<J> = est
        .gaps
        .iter()
        .map(|g| json!({"material": fmt::text(&g.material), "layers": g.layers, "area_m2": fmt::qty(g.area_m2), "volume_m3": fmt::qty(g.volume_m3)}))
        .collect();
    let mut by: BTreeMap<String, (f64, f64, String)> = BTreeMap::new();
    for l in &est.lines {
        let e = by.entry(l.layer.material.clone()).or_insert((0.0, 0.0, l.unit.clone()));
        e.0 += l.cost;
        e.1 += l.qty;
    }
    let priced: Vec<J> = by
        .iter()
        .map(|(m, x)| {
            let mut row = json!({"material": fmt::text(m), "cost": fmt::num(x.0), "qty": fmt::num(x.1), "unit": x.2});
            if let Ok(Some(source)) = c.ed.model.material_rate_source(m) {
                row["rate_source"] = json!(fmt::text(&source));
            }
            if x.2 == "kg" {
                if let Ok((key, _)) = c.ed.model.density_origin(m) {
                    row["density_from"] = json!(key.trim_start_matches("materials.mat.value_"));
                }
            }
            row
        })
        .collect();
    let mut o = Out::new(c.max_chars);
    let status = match (est.lines.is_empty(), est.unpriced.is_empty()) {
        (_, _) if layers.is_empty() && members.is_empty() => "nothing_to_price",
        (true, _) => "no_rates",
        (false, false) => "partial",
        (false, true) => "priced",
    };
    o.put("status", &json!(status));
    o.put("total", &if est.lines.is_empty() { J::Null } else { json!(fmt::num(est.total)) });
    if status != "priced" {
        let why = match status {
            "nothing_to_price" => "no element of the target has material layers (walls, floors, roofs, ceilings) or is a column or beam: there is nothing to price".to_string(),
            "no_rates" => format!(
                "no material of the target has a rate, so there is no cost to give: the total is unknown, not 0. {} material(s) need a rate (a price per m2, m3, m, pcs or kg), set with set_material (rate, rate_unit) or by a linked ERP",
                est.unpriced.len()
            ),
            _ => format!(
                "the total covers only the priced layers: {} material(s) have no usable rate and count for nothing; say so with the total",
                est.unpriced.len()
            ),
        };
        o.put("why", &json!(why));
    }
    o.put("layers", &json!(layers.len() + members.len()));
    o.put("priced_layers", &json!(est.lines.len()));
    let room = o.left() / 3;
    let (shown, rest) = missing.split_at(missing.len().min(COST_MATERIALS));
    if o.list_capped("without_rate", shown, room) < shown.len() || !rest.is_empty() {
        o.put("without_rate_total", &json!(missing.len()));
    }
    let (shown, rest) = priced.split_at(priced.len().min(COST_MATERIALS));
    if o.list_capped("by_material", shown, room) < shown.len() || !rest.is_empty() {
        o.put("by_material_total", &json!(priced.len()));
    }
    o.put("note", &json!("an offline estimate of layer quantities times material rates, as the estimate export writes it; the ERP stays the source of prices"));
    Ok(o.finish().into())
}

fn ifc_word(cat: &str) -> String {
    let mut c = cat.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn page(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let cur = str_arg(a, "cursor")?;
    let (id, at) = parse_cursor(cur).ok_or_else(|| bad_cursor(cur))?;
    if parse_set(str_arg(a, "set")?) != Some(id) {
        return Err("cursor belongs to another set".to_string());
    }
    let set = c
        .sets
        .get(id)
        .ok_or_else(|| CmdError::wire(ErrorCode::NotFound, format!("no set s{id}")))?
        .clone();
    let levels = level_lookup(c);
    let level = |id: i64| levels.get(&id).cloned().unwrap_or_else(|| id.to_string());
    let all: Rc<Vec<Row>> = rows::listed_light(&c.ed);
    let by_key: HashMap<(&'static str, i64), &Row> = all
        .iter()
        .map(|r| ((rows::key_of(r).table(), r.id()), r))
        .collect();
    let cols = columns(&set.fields);
    let total = set.keys.len();
    // the stored properties of the page's elements only
    let asked: Vec<&Key> = set.keys.iter().skip(at).take(PAGE).collect();
    let found: Vec<&Row> = asked.iter().filter_map(|k| by_key.get(&(k.table(), k.id)).copied()).collect();
    let mut filled = rows::with_stored(&c.ed.model, &found).into_iter();
    let page: Vec<(&Key, Option<Row>)> = asked
        .into_iter()
        .map(|k| (k, by_key.contains_key(&(k.table(), k.id)).then(|| filled.next()).flatten()))
        .collect();
    let rows_iter = page.iter().map(|(k, r)| match r {
        Some(r) => cols
            .iter()
            .map(|f| cell(&c.ed.model, r, f, &level))
            .collect::<Vec<J>>(),
        None => vec![json!(k.text()), json!("gone")],
    });
    Ok(fmt::page(c.max_chars, id, total, None, None, &cols, rows_iter, at, PAGE).into())
}

/// Images are read-only, but they leave the editor: the person's consent for this address or agent
/// decides. The refusal names the consent and where the person turns it on, so an agent can tell them.
pub(super) const SNAPSHOTS_OFF: &str = "not_allowed: images of the model are off by the \
    person's consent (egress.snapshots); the person allows 'Snapshots of the current plan or \
    3D view' in the AI assistant connection settings; until then go on without the image: \
    query_elements and render_plan answer with facts";

fn snapshots_gate(c: &Core) -> Result<(), String> {
    if c.allow_snapshots.load(std::sync::atomic::Ordering::Relaxed) {
        Ok(())
    } else {
        c.picture_skipped(false);
        let r = refusal::of(RefusalCode::SnapshotsOff)
            .fix(refusal::open_settings())
            .detail(SNAPSHOTS_OFF.trim_start_matches("not_allowed: "));
        Err(refusal::wire(&r))
    }
}

fn view_snapshot(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    snapshots_gate(c)?;
    super::snapshot::request(c, a)
}

fn audit_render(c: &Core, what: &str, img: &ddc_ai::ImageData, withheld: bool) {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    img.bytes.hash(&mut h);
    c.audit(
        what,
        None,
        Some(format!(
            "{}x{} {} bytes {:016x}",
            img.width,
            img.height,
            img.bytes.len(),
            h.finish()
        )),
        if withheld { "metrics_only" } else { "ok" },
    );
}

fn render_plan(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use super::{render_off, render_req as rq, verify_view as vv};
    let acc = vv::access(c)?;
    let req = rq::parse_plan(a, &c.ed.levels())?;
    let mut placed = vec![];
    if a["underlay"].as_bool().unwrap_or(false) {
        placed = c.placed.clone();
        // the draft's own picture, so that the plan can be looked at over it before Apply
        placed.extend(c.plan.items.iter().filter(|i| i.checked).filter_map(|i| match &i.op {
            super::plan::PlanOp::Tool(super::modify_plan::ToolAct::Picture(p)) => Some(p.clone()),
            _ => None,
        }));
    }
    let r = render_off::plan_with(&c.ed, c.view.units, &req, &placed)?;
    let (images, facts) = vv::deliver(acc, r.out.image.clone())?;
    audit_render(c, "render_plan", images.first().unwrap_or(&r.out.image), images.is_empty());
    let mut o = out(c);
    o.put("view", &facts);
    o.put("model", &vv::model_facts(c));
    o.put("level", &json!(level_name(c, req.level)));
    o.put("width", &json!(r.out.image.width));
    o.put("height", &json!(r.out.image.height));
    o.put("scale", &rq::scale_json(&r.size));
    o.put("region_m", &json!(r.region.map(|x| (x * 100.0).round() / 100.0)));
    o.put("legend_scope", &json!("walls crossing the region"));
    o.put("legend", &rq::legend_json(&r.out.legend, r.out.cut));
    Ok(Done {
        reply: o.finish(),
        images,
    })
}

fn render_sheet(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use super::{render_off, render_req as rq, verify_view as vv};
    let acc = vv::access(c)?;
    let sheets: Vec<(i64, String, String)> = c
        .ed
        .model
        .sheets()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(id, d)| (id, d.number, d.name))
        .collect();
    let req = rq::parse_sheet(a, &sheets)?;
    let img = render_off::sheet(&c.ed, c.view.units, &req)?;
    let (images, facts) = vv::deliver(acc, img.clone())?;
    audit_render(c, "render_sheet", images.first().unwrap_or(&img), images.is_empty());
    let named = sheets.iter().find(|s| s.0 == req.sheet);
    let mut o = out(c);
    o.put("view", &facts);
    o.put("sheet", &json!(named.map(|s| format!("{} {}", s.1, s.2))));
    o.put("width", &json!(img.width));
    o.put("height", &json!(img.height));
    Ok(Done {
        reply: o.finish(),
        images,
    })
}

fn render_3d(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use super::{render_off, render_req as rq, verify_view as vv};
    let acc = vv::access(c)?;
    let req = rq::parse_3d(a)?;
    let r = render_off::view3d(&c.ed, c.view.units, &req)?;
    let (images, facts) = vv::deliver(acc, r.out.image.clone())?;
    audit_render(c, "render_3d", images.first().unwrap_or(&r.out.image), images.is_empty());
    let mut o = out(c);
    o.put("view", &facts);
    o.put("model", &vv::model_facts(c));
    o.put("width", &json!(r.out.image.width));
    o.put("height", &json!(r.out.image.height));
    if let Some(p) = req.picture {
        o.put("background", &json!(if p.clear { "transparent" } else { "white" }));
        return Ok(Done { reply: o.finish(), images });
    }
    o.put("max_px", &json!(req.max_px));
    o.put("legend_scope", &json!(r.legend_scope));
    o.put("legend", &rq::legend_json(&r.out.legend, r.out.cut));
    Ok(Done {
        reply: o.finish(),
        images,
    })
}

/// Card of an element without a query row (shaft, grid, steel connection, a type): the columns
/// of its table, so the model reads what it created. `table` is always a fixed model table.
fn raw_card(c: &mut Core, text: &str, cat: &str, table: &str, id: i64) -> Result<Done, String> {
    let found = (!table.is_empty())
        .then(|| {
            rows::sql_rows(
                &c.ed.model,
                &format!("SELECT * FROM {table} WHERE id={id}"),
                |r| {
                    let names: Vec<String> =
                        r.as_ref().column_names().map(|n| n.to_string()).collect();
                    let mut m = serde_json::Map::new();
                    for (i, n) in names.into_iter().enumerate() {
                        use rusqlite::types::ValueRef as V;
                        let v = match r.get_ref(i)? {
                            V::Null => J::Null,
                            V::Integer(x) => json!(x),
                            V::Real(x) => fmt::num(x),
                            V::Text(t) => json!(String::from_utf8_lossy(t)),
                            V::Blob(b) => json!(format!("{} bytes", b.len())),
                        };
                        m.insert(n, v);
                    }
                    Ok(m)
                },
            )
            .into_iter()
            .next()
        })
        .flatten();
    let Some(cols) = found else {
        return Err(CmdError::wire(ErrorCode::NotFound, format!("no element {text}")));
    };
    let mut o = out(c);
    o.put("ref", &json!(format!("{cat}:{id}")));
    o.put("cat", &json!(cat));
    o.put("table", &json!(table));
    o.put_own("columns", &J::Object(cols));
    if let Some(v) = super::elem_tools::boolean_facts(&c.ed.model, table, id) {
        o.put("boolean", &v);
    }
    if let Ok(Some((_, guid))) = c.ed.model.ext_guid(table, id) {
        o.put(rows::GLOBAL_ID, &json!(guid));
    }
    if table == "wall_type" {
        if let Ok(layers) = c.ed.model.wall_type_layers_full(id) {
            let l: Vec<J> = layers
                .iter()
                .map(|x| json!({"material": x.material, "thickness": fmt::num(x.thickness)}))
                .collect();
            o.list("layers", &l);
        }
    }
    Ok(o.finish().into())
}

fn get_element(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let text = str_arg(a, "ref")?;
    if let Some((word, n)) = text.split_once(':') {
        if let (Ok(table), Ok(id)) = (plan::type_table(word), n.trim().parse::<i64>()) {
            return raw_card(c, text.trim(), table, table, id);
        }
    }
    let r = ElRef::parse(text).map_err(|e| e.0)?;
    let cat = ref_cat(&r.cat).ok_or_else(|| format!("unknown category: {}", fmt::text(&r.cat)))?;
    let id = match r.id {
        IdOrNew::Id(i) => i,
        IdOrNew::New(n) => *c
            .plan
            .slots
            .get(&n)
            .ok_or_else(|| format!("no new element n{n}"))?,
    };
    let table = table_of(cat);
    let all = rows::rows(&c.ed);
    let Some(row) = all
        .iter()
        .find(|x| x.id() == id && rows::key_of(x).table() == table)
    else {
        return raw_card(c, &r.text(), cat, table, id);
    };
    c.reads.keys(c.ed.model.sql(), &[rows::key_of(row)]);
    let mut o = out(c);
    o.put("ref", &json!(rows::key_of(row).text()));
    o.put("cat", &json!(row.cat));
    o.put(
        "level",
        &json!({"id": row.level, "name": level_name(c, row.level)}),
    );
    o.put("type", &json!(row.ty));
    o.put("name", &json!(row.name));
    o.put("mark", &json!(row.mark));
    if let Some(g) = row.props.iter().find(|p| p.0 == rows::GLOBAL_ID) {
        o.put(rows::GLOBAL_ID, &json!(g.1));
    }
    let nums: serde_json::Map<String, J> = row
        .nums
        .iter()
        .map(|n| (n.0.to_string(), fmt::num(n.1)))
        .collect();
    o.put("nums", &J::Object(nums));
    if let Some(v) = super::elem_tools::boolean_facts(&c.ed.model, table, id) {
        o.put("boolean", &v);
    }
    // where it stands, metres: lets a model check its own work without a picture
    if let Some(b) = super::read_geom::bbox(&c.ed.model, row.cat, id) {
        o.put("bbox", &b);
    }
    if let Some(l) = super::read_geom::outline(&c.ed.model, row.cat, id) {
        o.put("outline", &l);
    }
    if let Some(a) = super::read_geom::axis(&c.ed.model, row.cat, id) {
        o.put("axis", &a);
    }
    if table == "wall" {
        if let Some(top) = wall_top(c, id) {
            o.put("top", &top);
        }
    }
    let props: Vec<J> = row
        .props
        .iter()
        .filter(|p| p.0 != rows::GLOBAL_ID)
        .map(|p| json!([p.0, p.1]))
        .collect();
    o.list("params", &props);
    Ok(o.finish().into())
}

/// The level a wall's top is bound to and the offset above it; none for an unconnected height.
fn wall_top(c: &Core, wall: i64) -> Option<J> {
    let rules = c.ed.model.constraints_of(wall).ok()?;
    let (_, s) = rules.iter().find(|(_, s)| s.kind == ddc_model::ConstraintKind::TopToLevel)?;
    let l = *s.walls.get(1)?;
    Some(json!({
        "level": {"id": l, "name": level_name(c, l)},
        "offset": fmt::num(s.value.unwrap_or(0.0)),
    }))
}

/// A wall or door counts as in a room when it stands this close to the room outline, in metres.
const ROOM_TOL: f64 = 0.3;

/// The row of a reference; an unknown one gets a reason the model can act on.
fn locate(c: &Core, text: &str) -> Result<(Rc<Vec<Row>>, usize), String> {
    let r = ElRef::parse(text).map_err(|e| e.0)?;
    let cat = ref_cat(&r.cat).ok_or_else(|| format!("unknown category: {}", fmt::text(&r.cat)))?;
    let id = match r.id {
        IdOrNew::Id(i) => i,
        IdOrNew::New(n) => *c
            .plan
            .slots
            .get(&n)
            .ok_or_else(|| format!("no new element n{n}"))?,
    };
    let table = table_of(cat);
    let all = rows::listed(&c.ed);
    match all
        .iter()
        .position(|x| x.id() == id && rows::key_of(x).table() == table)
    {
        Some(i) => Ok((all, i)),
        None => {
            let same = all
                .iter()
                .filter(|x| rows::key_of(x).table() == table)
                .count();
            let why = format!(
                "no element {} ({same} of category {cat} exist; find references with \
                 query_elements)",
                fmt::text(&r.text())
            );
            Err(CmdError::wire(ErrorCode::NotFound, why))
        }
    }
}

fn host_of(conn: &rusqlite::Connection, key: &Key) -> Option<card::Host> {
    match key.cat {
        "door" | "window" | "opening" => conn
            .query_row(
                "SELECT wall, along FROM opening WHERE id=?1",
                rusqlite::params![key.id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)),
            )
            .ok()
            .map(|(w, a)| card::Host {
                key: format!("wall:{w}"),
                along: Some(a),
            }),
        "comp" => conn
            .query_row(
                "SELECT host_wall, host_slab, host_ceiling, host_roof FROM comp WHERE id=?1",
                rusqlite::params![key.id],
                |r| {
                    Ok((
                        r.get::<_, Option<i64>>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .ok()
            .and_then(|(w, s, k, o)| {
                w.map(|i| ("wall", i))
                    .or(s.map(|i| ("floor", i)))
                    .or(k.map(|i| ("ceiling", i)))
                    .or(o.map(|i| ("roof", i)))
            })
            .map(|(cat, i)| card::Host {
                key: format!("{cat}:{i}"),
                along: None,
            }),
        _ => None,
    }
}

/// Plan position and level of an element that can stand in a room.
fn plan_point(conn: &rusqlite::Connection, key: &Key) -> Option<(f64, f64, i64)> {
    match key.cat {
        "wall" => conn
            .query_row(
                "SELECT (ax+bx)/2.0, (ay+by)/2.0, level FROM wall WHERE id=?1",
                rusqlite::params![key.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok(),
        "door" | "window" | "opening" => {
            let (a, b, along, level): (ddc_geom::V2, ddc_geom::V2, f64, i64) = conn
                .query_row(
                    "SELECT w.ax, w.ay, w.bx, w.by, o.along, w.level, o.width, COALESCE(w.bulge, 0) FROM opening o \
                     JOIN wall w ON w.id=o.wall WHERE o.id=?1",
                    rusqlite::params![key.id],
                    |r| {
                        let (a, b) = (ddc_geom::v2(r.get(0)?, r.get(1)?), ddc_geom::v2(r.get(2)?, r.get(3)?));
                        let along = r.get(4)?;
                        let (a, b) = ddc_geom::arc::opening_axis(a, b, r.get(7)?, along, r.get(6)?);
                        Ok((a, b, along, r.get(5)?))
                    },
                )
                .ok()?;
            let (ax, ay, bx, by) = (a.x, a.y, b.x, b.y);
            let len = (bx - ax).hypot(by - ay);
            let t = if len > 0.0 {
                along.clamp(0.0, len) / len
            } else {
                0.0
            };
            Some((ax + (bx - ax) * t, ay + (by - ay) * t, level))
        }
        "comp" => conn
            .query_row(
                "SELECT x, y, level FROM comp WHERE id=?1",
                rusqlite::params![key.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok(),
        _ => None,
    }
}

/// `number name` of the rooms around the element, in room id order.
fn rooms_of(conn: &rusqlite::Connection, key: &Key) -> Vec<String> {
    let Some((x, y, level)) = plan_point(conn, key) else {
        return vec![];
    };
    let Ok(mut st) = conn.prepare(
        "SELECT r.number, r.name, q.rings FROM room r JOIN room_qty q ON q.room=r.id \
         WHERE r.level=?1 ORDER BY r.id",
    ) else {
        return vec![];
    };
    let Ok(it) = st.query_map(rusqlite::params![level], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) else {
        return vec![];
    };
    let found: Vec<String> = it
        .flatten()
        .filter(|(_, _, rings)| {
            serde_json::from_str::<Vec<Vec<(f64, f64)>>>(rings)
                .is_ok_and(|g| card::near_region(&g, (x, y), ROOM_TOL))
        })
        .map(|(n, name, _)| format!("{n} {name}").trim().to_string())
        .collect();
    found
}

fn card_input(c: &Core, row: &Row) -> card::CardIn {
    let key = rows::key_of(row);
    let el = key.el();
    let conn = c.ed.model.sql();
    card::CardIn {
        key: key.text(),
        ty: row.ty.clone(),
        name: row.name.clone(),
        mark: row.mark.clone(),
        level: level_name(c, row.level),
        nums: row.nums.iter().map(|n| (n.0.to_string(), n.1)).collect(),
        // the card is one line: the GlobalId is get_element's
        props: row.props.iter().filter(|p| p.0 != rows::GLOBAL_ID).cloned().collect(),
        host: host_of(conn, &key),
        rooms: rooms_of(conn, &key),
        ai_items: c.plan.declared.values().filter(|s| s.contains(&el)).count(),
    }
}

/// One line about one element, at most `card::CARD_MAX` characters.
fn get_card(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let (all, i) = locate(c, str_arg(a, "ref")?)?;
    Ok(card::card_reply(&card_input(c, &all[i])).into())
}

fn model_summary(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let tokens = a["budget"]
        .as_u64()
        .map_or(card::SUMMARY_TOKENS, |n| n.min(1_000_000) as usize);
    let max = card::budget_chars(tokens, c.max_chars);
    let all = rows::rows(&c.ed);
    let mut per_level: HashMap<i64, usize> = HashMap::new();
    let mut cats: BTreeMap<String, usize> = BTreeMap::new();
    let mut types: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut rooms = vec![];
    let off = c.ed.model.not_counted().unwrap_or_default();
    for r in all.iter().filter(|r| !ddc_model::left_out(&off, rows::key_of(r).table(), r.id())) {
        *per_level.entry(r.level).or_default() += 1;
        *cats.entry(r.cat.to_string()).or_default() += 1;
        if r.cat == "room" {
            let area = r.nums.iter().find(|n| n.0 == "area").map_or(0.0, |n| n.1);
            let label = format!("{} {}", r.mark, r.name).trim().to_string();
            rooms.push((rows::key_of(r).text(), label, area));
        } else if !r.ty.is_empty() {
            *types
                .entry((r.cat.to_string(), r.ty.clone()))
                .or_default() += 1;
        }
    }
    let inp = card::SummaryIn {
        levels: c
            .ed
            .levels()
            .into_iter()
            .map(|l| (l.0, l.1, l.2, per_level.get(&l.0).copied().unwrap_or(0)))
            .collect(),
        cats: cats.into_iter().collect(),
        types: types.into_iter().map(|((k, t), n)| (k, t, n)).collect(),
        rooms,
        north_deg: c.ed.model.true_north_deg(),
        bounds: c.view.bounds.map(|b| {
            [
                f64::from(b.min.x),
                f64::from(b.min.y),
                f64::from(b.min.z),
                f64::from(b.max.x),
                f64::from(b.max.y),
                f64::from(b.max.z),
            ]
        }),
    };
    let mut done: Done = card::summary(&inp, max).into();
    crate::modal_run::refresh_filters(&c.ed);
    if let Some(v) = super::review_reply::stored(&c.ed.model) {
        done.reply.text = super::review_reply::with_field(&done.reply.text, &v);
    }
    Ok(done)
}

#[derive(Default)]
struct Sum {
    count: usize,
    volume: f64,
    area: f64,
    /// Walls, beams, MEP runs, railings: the row's `length` field.
    length: f64,
    /// Layer volume times the density every weight takes (unknown: adds nothing).
    kg: f64,
    /// Some of `kg` by a density guessed from the name of the material.
    kg_guessed: bool,
    /// Volume of the concrete layers only: screed, insulation and finishes of the same type are
    /// not in it.
    concrete: f64,
}

/// Where poured concrete is expected: a material here that is not counted as concrete is named.
const STRUCTURE: [&str; 8] = ["wall", "slab", "col", "beam", "iso_footing", "strip_footing", "raft", "stair"];

fn by_volume(sums: BTreeMap<String, f64>) -> Vec<J> {
    let mut v: Vec<(String, f64)> = sums.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.into_iter().map(|(m, x)| json!({"material": m, "volume": fmt::qty(x)})).collect()
}

fn quantities(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    // Both arguments are optional in the schema: no target is the whole model, a bare text is a
    // filter, and no `group_by` groups by category.
    let target = match &a["target"] {
        J::Null => None,
        J::String(f) => Some(super::plan::Targets::Filter(f.clone())),
        t => Some(target_of(c, t)?),
    };
    let mut keys: Vec<Key> = match &target {
        None => rows::rows(&c.ed).iter().map(rows::key_of).collect(),
        Some(t) => c.resolve_target(t).map_err(|e| e.0)?,
    };
    let named = keys.len();
    let off = c.ed.model.not_counted().unwrap_or_default();
    keys.retain(|k| !ddc_model::left_out(&off, k.table(), k.id));
    let in_options = named - keys.len();
    let unasked = target.map(|t| super::plan::unasked_of(&c.ed, &c.sets, &t)).unwrap_or_default();
    let group_by = match a["group_by"].as_str() {
        None => "cat",
        Some("category") => "cat",
        Some(g) => g,
    };
    let wanted: std::collections::HashSet<(&'static str, i64)> =
        keys.iter().map(|k| (k.table(), k.id)).collect();
    if group_by == "cost" {
        return cost_estimate(c, &wanted);
    }
    let mats: Vec<rows::ElemMaterial> = element_materials(&c.ed.model)
        .into_iter()
        .filter(|q| wanted.contains(&(q.table, q.id)))
        .collect();
    let mut rho: HashMap<String, (f64, bool)> = HashMap::new();
    let mut kg_of = |q: &rows::ElemMaterial| {
        let (d, guessed) = *rho.entry(q.material.clone()).or_insert_with(|| {
            c.ed.model.mass_density(&q.material).ok().flatten().map_or((0.0, false), |d| (d.kg_m3, d.guessed))
        });
        (q.volume * d, guessed && q.volume > 0.0)
    };
    let kgs: Vec<(f64, bool)> = mats.iter().map(&mut kg_of).collect();
    let poured = c.ed.model.concrete_of(mats.iter().map(|q| q.material.as_str())).map_err(|e| e.to_string())?;
    let cons: Vec<f64> = mats.iter().map(|q| if poured.contains(&q.material) { q.volume } else { 0.0 }).collect();
    let mut groups: BTreeMap<String, Sum> = BTreeMap::new();
    let mut measured: std::collections::HashSet<(&'static str, i64)> =
        std::collections::HashSet::new();
    if group_by == "material" {
        for ((q, kg), con) in mats.iter().zip(&kgs).zip(&cons) {
            let g = groups.entry(q.label()).or_default();
            g.volume += q.volume;
            g.kg += kg.0;
            g.kg_guessed |= kg.1;
            g.concrete += con;
            g.area += q.area;
            if measured.insert((q.table, q.id)) {
                g.count += 1;
            }
        }
    } else {
        let levels = level_lookup(c);
        let mut by_el: HashMap<(&'static str, i64), (f64, f64)> = HashMap::new();
        let mut kg_el: HashMap<(&'static str, i64), (f64, bool)> = HashMap::new();
        let mut con_el: HashMap<(&'static str, i64), f64> = HashMap::new();
        for ((q, kg), con) in mats.iter().zip(&kgs).zip(&cons) {
            let sum = kg_el.entry((q.table, q.id)).or_default();
            sum.0 += kg.0;
            sum.1 |= kg.1;
            *con_el.entry((q.table, q.id)).or_default() += con;
            let e = by_el.entry((q.table, q.id)).or_default();
            e.0 += q.volume;
            // every layer of an element reports the same face or plan area: take it once
            e.1 = e.1.max(q.area);
        }
        // the use of a room is its `RoomKind` property; other elements keep their category
        let uses: HashMap<i64, String> = if group_by == "use" {
            c.ed.model
                .sql()
                .prepare("SELECT ref, value FROM prop WHERE kind='room' AND key=?1")
                .and_then(|mut st| {
                    st.query_map([super::gen_import::ROOM_KIND], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                        .collect::<Result<Vec<_>, _>>()
                })
                .unwrap_or_default()
                .into_iter()
                .map(|(id, k)| (id, k.trim().to_lowercase()))
                .collect()
        } else {
            HashMap::new()
        };
        let all = rows::listed(&c.ed);
        for r in all
            .iter()
            .filter(|r| wanted.contains(&(rows::key_of(r).table(), r.id())))
        {
            let name = match group_by {
                "use" if rows::key_of(r).table() == "room" => {
                    uses.get(&r.id()).filter(|k| !k.is_empty()).cloned().unwrap_or_else(|| "unset".to_string())
                }
                "level" => levels
                    .get(&r.level)
                    .cloned()
                    .unwrap_or_else(|| r.level.to_string()),
                "type" => r.ty.clone(),
                "phase" => r.props.iter().find(|p| p.0 == "phase_status").map_or_else(|| "unset".to_string(), |p| p.1.clone()),
                _ => r.cat.to_string(),
            };
            let g = groups.entry(name).or_default();
            g.count += 1;
            g.length += r.nums.iter().find(|n| n.0 == "length").map_or(0.0, |n| n.1);
            let own = |k: &str| r.nums.iter().find(|n| n.0 == k).map(|n| n.1);
            // elements without material layers (openings, curtain walls) carry their own numbers
            let q = by_el
                .get(&(rows::key_of(r).table(), r.id()))
                .copied()
                .or_else(|| {
                    let (v, a) = (own("volume"), own("area"));
                    (v.is_some() || a.is_some()).then(|| (v.unwrap_or(0.0), a.unwrap_or(0.0)))
                });
            if let Some(q) = q {
                g.volume += q.0;
                g.area += q.1;
                let kg = kg_el.get(&(rows::key_of(r).table(), r.id())).copied().unwrap_or_default();
                g.kg += kg.0;
                g.kg_guessed |= kg.1;
                g.concrete += con_el.get(&(rows::key_of(r).table(), r.id())).copied().unwrap_or(0.0);
                measured.insert((rows::key_of(r).table(), r.id()));
            }
        }
    }
    let mut items: Vec<(String, Sum)> = groups.into_iter().collect();
    items.sort_by(|x, y| {
        y.1.volume
            .total_cmp(&x.1.volume)
            .then_with(|| x.0.cmp(&y.0))
    });
    let list: Vec<J> = items
        .iter()
        .map(|(k, s)| {
            let mut j = json!({"key": k, "count": s.count, "volume": fmt::qty(s.volume), "area": fmt::qty(s.area)});
            // only where something has a length: keeps door and room groups as short as before
            if s.length > 0.0 {
                j["length"] = fmt::num(s.length);
            }
            if s.kg > 0.0 {
                j["weight_kg"] = fmt::num(s.kg.round());
                if s.kg_guessed {
                    j["weight_by"] = json!("density guessed from the material name");
                }
            }
            // net of screed, insulation and finishes: what the concrete order is measured by
            if s.concrete > 0.0 {
                j["concrete_volume"] = fmt::qty(s.concrete);
            }
            j
        })
        .collect();
    let total = keys.len();
    let marks = c.marks_of(&keys);
    let set = c.sets.add_marked(keys, vec![], marks);
    c.sets.note_unasked(set, unasked);
    let mut o = out(c);
    o.put("set", &json!(format!("s{set}")));
    o.put("total", &json!(total));
    if wanted.iter().any(|w| w.0 == "wall") {
        o.put("area_basis", &json!("wall area is net: one face, openings deducted"));
    }
    o.put("group_by", &json!(group_by));
    o.put("not_measured", &json!(total - measured.len()));
    let (mut counted, mut left): (BTreeMap<String, f64>, BTreeMap<String, f64>) = Default::default();
    for q in mats.iter().filter(|q| q.volume > 0.0) {
        if poured.contains(&q.material) {
            *counted.entry(q.material.clone()).or_default() += q.volume;
        } else if STRUCTURE.contains(&q.table) {
            let name = if q.material.trim().is_empty() { "(no material)" } else { &q.material };
            *left.entry(name.to_string()).or_default() += q.volume;
        }
    }
    if !counted.is_empty() || !left.is_empty() {
        o.put("concrete_volume", &fmt::qty(counted.values().sum::<f64>()));
        o.list_capped("concrete_counted", &by_volume(counted), 1500);
        if !left.is_empty() {
            o.list_capped("concrete_not_counted", &by_volume(left), 1500);
            o.put("concrete_note", &json!("when you give a concrete amount, also name the materials in concrete_not_counted: one of them may be concrete under another name"));
        }
    }
    if in_options > 0 {
        o.put("left_out_in_options", &json!(in_options));
        o.put("left_out_why", &json!("elements of design options that are not the primary one of their set are never counted"));
    }
    o.list("groups", &list);
    Ok(o.finish().into())
}

fn schedule_rows<'a>(
    c: &Core,
    all: &'a [Row],
    a: &J,
    cx: &CallCx<'_>,
) -> Result<(Vec<&'a Row>, usize), String> {
    let w = str_arg(a, "cat")?;
    let cat = norm_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
    let env = query::Env::tool(&c.ed);
    let filter = match a["filter"].as_str() {
        Some(t) => {
            query::check_tool_numbers(t)?;
            let q = query::parse(t)?;
            plan::check_filter_keys(&c.ed, &q.expr)?;
            Some(q)
        }
        None => None,
    };
    let off = c.ed.model.not_counted().unwrap_or_default();
    let of_cat = |r: &Row| r.cat == cat || (cat == "opening" && (r.cat == "door" || r.cat == "window"));
    let f = filter.as_ref().map(|q| query::Filter::new(&q.expr, &env));
    let scope = super::sched_tool::scope_arg(&c.ed, a)?;
    // the matches of every level are counted on the way past
    let every = std::cell::Cell::new(0);
    let wanted = |r: &Row| {
        if !(of_cat(r) && f.as_ref().is_none_or(|f| f.test(r))) || ddc_model::left_out(&off, rows::key_of(r).table(), r.id()) {
            return false;
        }
        every.set(every.get() + 1);
        match &scope {
            crate::schedule::Scope::Building => true,
            crate::schedule::Scope::Levels(ids) => ids.contains(&r.level),
        }
    };
    let hits = matching(all, cx, wanted)?;
    // only an empty answer is doubted: `key!=x` and `a or b` match elements that lack a key
    if let Some(q) = filter.as_ref().filter(|_| every.get() == 0) {
        keys_of_category(all, of_cat, w, &q.expr)?;
    }
    Ok((hits, every.get()))
}

/// A key that no element of the asked category holds would answer 0 as if nothing matched.
fn keys_of_category(all: &[Row], of_cat: impl Fn(&Row) -> bool, word: &str, e: &query::Expr) -> Result<(), String> {
    let mine: Vec<&Row> = all.iter().filter(|r| of_cat(r)).collect();
    let Some(first) = mine.first() else { return Ok(()) };
    let walls = matches!(first.cat, "wall" | "door" | "window" | "opening");
    let mut asked = vec![];
    query::compared_keys(e, &mut asked);
    let missing: Vec<String> = asked
        .into_iter()
        .filter(|k| {
            let k = k.as_str();
            // an unmarked element, and the computed places of walls and openings, may rightly be absent
            let optional = matches!(k, "category" | "level" | "mark" | rows::ROOM)
                || (walls && matches!(k, rows::IS_EXTERNAL | rows::INTERIOR | rows::FACADE | rows::ORIENTATION));
            !optional && !mine.iter().any(|r| query::carries(r, k))
        })
        .map(|k| fmt::text(&k))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "unknown filter column: no element of category {} has a value for {}, so the filter would match nothing",
        fmt::text(word),
        missing.join(", ")
    ))
}

/// An empty room schedule while closed wall regions hold no room: the regions per level and
/// the tool that places them. Read tools change nothing; `place_rooms` is a plan item.
pub(super) fn unplaced_rooms_hint(c: &Core, cat: &str) -> Option<J> {
    if super::ui::consent::schedule_cat(cat) != Some(crate::schedule::Cat::Rooms) {
        return None;
    }
    let base = crate::tr("tool.room.name", &[]);
    let per: Vec<J> = c
        .ed
        .levels()
        .into_iter()
        .filter_map(|l| {
            let (specs, _) = crate::tools::room::plan_all(&c.ed.model, l.0, c.ed.height, "", &base).ok()?;
            (!specs.is_empty()).then(|| json!({"level": l.1, "level_id": l.0, "regions": specs.len()}))
        })
        .collect();
    (!per.is_empty()).then(|| {
        json!({"closed_wall_regions": per,
            "next": "no room is placed there: propose place_rooms for each level (the person confirms), then read the schedule again"})
    })
}

fn no_rooms_reply(c: &mut Core, cat: &str) -> Option<Done> {
    let h = unplaced_rooms_hint(c, cat)?;
    let mut o = out(c);
    o.put("total", &json!(0));
    o.put("hint", &h);
    Some(o.finish().into())
}

fn schedule(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let all = rows::rows_for(&c.ed, a["filter"].as_str());
    let (hits, in_model) = schedule_rows(c, &all, a, cx)?;
    let filtered = a["filter"].is_string();
    if hits.is_empty() {
        if let Some(d) = no_rooms_reply(c, a["cat"].as_str().unwrap_or_default()) {
            return Ok(d);
        }
    }
    let levels = level_lookup(c);
    let level = |id: i64| levels.get(&id).cloned().unwrap_or_else(|| id.to_string());
    let mut fields = str_list(&a["columns"]);
    if fields.is_empty() {
        fields = vec!["name".to_string(), "mark".to_string()];
        for r in hits.iter().take(200) {
            for n in &r.nums {
                if !fields.iter().any(|f| f == n.0) {
                    fields.push(n.0.to_string());
                }
            }
        }
    }
    if let Some(g) = a["group"].as_str() {
        let mut groups: BTreeMap<String, (usize, BTreeMap<String, f64>)> = BTreeMap::new();
        for r in &hits {
            let name = match cell(&c.ed.model, r, g, &level) {
                J::String(s) => s,
                other => other.to_string(),
            };
            let e = groups.entry(name).or_default();
            e.0 += 1;
            for f in fields.iter().filter(|f| crate::schedule::rules::field_sums(f)) {
                if let Some(x) = cell(&c.ed.model, r, f, &level).as_f64() {
                    *e.1.entry(f.clone()).or_default() += x;
                }
            }
        }
        let list: Vec<J> = groups
            .iter()
            .map(|(k, (n, sums))| {
                let s: serde_json::Map<String, J> = sums
                    .iter()
                    .map(|(f, x)| (f.clone(), fmt::num(*x)))
                    .collect();
                json!({"key": k, "count": n, "sum": s})
            })
            .collect();
        let mut o = out(c);
        o.put("total", &json!(hits.len()));
        let scope = super::sched_tool::scope_arg(&c.ed, a)?;
        o.put("scope", &super::sched_tool::scope_reply(&c.ed, &scope, hits.len(), filtered, || in_model));
        o.put("group", &json!(g));
        o.list("groups", &list);
        return Ok(o.finish().into());
    }
    let keys: Vec<Key> = hits.iter().map(|r| rows::key_of(r)).collect();
    let total = keys.len();
    let marks = c.marks_of(&keys);
    let set = c.sets.add_marked(keys, fields.clone(), marks);
    let cols = columns(&fields);
    let model = &c.ed.model;
    let rows_iter = hits.iter().map(|r| {
        cols.iter()
            .map(|k| cell(model, r, k, &level))
            .collect::<Vec<J>>()
    });
    let scope = super::sched_tool::scope_arg(&c.ed, a)?;
    let scope = super::sched_tool::scope_reply(&c.ed, &scope, total, filtered, || in_model);
    Ok(fmt::page_scoped(c.max_chars, set, total, None, None, Some(&scope), &cols, rows_iter, 0, PAGE).into())
}

/// The person confirms the file on the card (and picks it, unless `path` names one inside the
/// project's folder): nothing is written here.
fn export_schedule(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let columns = str_list(&a["columns"]);
    let cat = a["cat"].as_str().unwrap_or_default().to_string();
    let path = super::sched_tool::export_path(a)?;
    let links = a["links"].as_bool() == Some(true);
    let laid_out = links || ["group_by", "classification", "sort", "filters", "highlight", "subtotals"].iter().any(|k| !a[*k].is_null());
    let mut group = a["group"].as_str().map(str::to_string);
    let mut opts = super::sched_tool::ExportOpts {
        preset: None,
        path,
        title: fmt::text(a["title"].as_str().unwrap_or(&cat)),
        scope: super::sched_tool::scope_arg(&c.ed, a)?,
        links,
    };
    if links && opts.scope != crate::schedule::Scope::Building {
        return Err("a linked model has its own levels: give `links` without `levels`".to_string());
    }
    let (mut colours, mut linked) = (vec![], None);
    let (total, in_model, filtered);
    if laid_out {
        if !a["filter"].is_null() || group.is_some() {
            return Err("with group_by, classification, sort, filters, highlight, links or subtotals use `filters` per column and `group_by`, not `filter` or `group`".to_string());
        }
        let which = super::ui::consent::schedule_cat(&cat)
            .ok_or_else(|| super::ui::consent::no_schedule(&cat))?;
        // one table of every level gives both counts
        let (mut en, mut ru) = crate::schedule::build_pair(&c.ed, which, &crate::schedule::Scope::Building);
        if links {
            // the column that names the model can be shown, filtered and grouped by
            en = crate::schedule::linked::named(&en, "", ddc_ui::i18n::Lang::En);
            ru = crate::schedule::linked::named(&ru, "", ddc_ui::i18n::Lang::Ru);
        }
        let mut preset = super::sched_tool::preset_of(&en, &ru, a)?;
        preset.scope = opts.scope.clone();
        // recipe columns exist only where a listed component has a recipe, and `lay` skips an unknown one
        if which == crate::schedule::Cat::Components && opts.scope != crate::schedule::Scope::Building {
            let (en, ru) = crate::schedule::build_pair(&c.ed, which, &opts.scope);
            super::sched_tool::preset_of(&en, &ru, a)?;
        }
        let ord = preset.lay(&en, c.ed.tool.units).ord;
        let units = c.ed.tool.units;
        in_model = ord.len();
        total = match &opts.scope {
            _ if links => {
                let key = crate::schedule::linked::KEY.to_string();
                if !preset.columns.is_empty() && !preset.columns.contains(&key) {
                    preset.columns.push(key);
                }
                let def = super::sched_tool::linked_def(&preset, &en, &opts.title);
                let m = crate::schedule::multi::build_beside(&c.ed, &def, ddc_ui::i18n::Lang::En, c.project_file().as_deref());
                let ord = crate::schedule::multi::lay(&m, units).ord;
                colours = super::sched_tool::colours_reply(&m.table, &ord, &preset.format, units);
                linked = Some(linked_reply(&c.ed, &m, &ord));
                ord.len()
            }
            // a zone over two levels is one row, filed under the lower one
            crate::schedule::Scope::Levels(_) if which == crate::schedule::Cat::Zones => {
                let named = crate::schedule::build_pair(&c.ed, which, &opts.scope).0;
                preset.lay(&named, c.ed.tool.units).ord.len()
            }
            crate::schedule::Scope::Levels(ids) if which.of_level() => ord
                .iter()
                .filter(|&&i| en.levels.get(&en.rows[i as usize].id).is_some_and(|l| ids.contains(l)))
                .count(),
            _ => in_model,
        };
        if !links && !preset.format.is_empty() {
            let listed = crate::schedule::build_pair(&c.ed, which, &opts.scope).0;
            colours = super::sched_tool::colours_reply(&listed, &preset.lay(&listed, units).ord, &preset.format, units);
        }
        filtered = !preset.filters.is_empty();
        group = None;
        opts.preset = Some(preset);
    } else {
        let all = rows::rows_for(&c.ed, a["filter"].as_str());
        let (hits, every) = schedule_rows(c, &all, a, cx)?;
        (total, in_model) = (hits.len(), every);
        filtered = a["filter"].is_string();
        super::ui::consent::check_export(&c.ed, &cat, &columns, group.as_deref(), &opts.scope)?;
    }
    if total == 0 {
        if let Some(d) = no_rooms_reply(c, &cat) {
            return Ok(d);
        }
    }
    let scope = super::sched_tool::scope_reply(&c.ed, &opts.scope, total, filtered, || in_model);
    if linked.is_none() {
        let n = c.ed.model.links().map_or(0, |l| l.len());
        linked = (n > 0).then(|| json!({"note": format!("the rows of the {n} linked models are not in this file: links true adds them")}));
    }
    c.send(FromWorker::ExportOffer {
        cat,
        filter: a["filter"].as_str().map(str::to_string),
        columns,
        group,
        opts: Box::new(opts),
    });
    let mut o = out(c);
    o.put("status", &json!("offered"));
    o.put("total", &json!(total));
    o.put("scope", &scope);
    if !colours.is_empty() {
        o.put("colours", &json!(colours));
    }
    if let Some(l) = linked {
        o.put("linked_models", &l);
    }
    Ok(o.finish().into())
}

/// Rows of each linked model among `ord`, and what the file lacks.
fn linked_reply(ed: &crate::editor::Editor, m: &crate::schedule::multi::Multi, ord: &[u32]) -> J {
    let links = ed.model.links().unwrap_or_default();
    if links.is_empty() {
        return json!({"listed": [], "note": "the project has no linked model"});
    }
    let rows = |id: i64| ord.iter().filter(|&&i| m.links[m.origin[i as usize].0] == Some(id)).count();
    let read = links.iter().filter(|l| m.links.contains(&Some(l.id)));
    let listed: Vec<J> = read.map(|l| json!({"model": fmt::text(&l.name), "rows": rows(l.id)})).collect();
    let mut o = json!({"listed": listed});
    if !m.lost.is_empty() {
        o["left_out"] = json!(m.lost.iter().map(|t| fmt::text(t)).collect::<Vec<_>>());
    }
    o
}

/// The person confirms the DWG file on the card; the card runs File > Export for these sheets.
/// Nothing is written here.
fn export_dwg(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let path = super::sched_tool::export_path_ext(a, "dwg")?;
    let all = c.ed.model.sheets().map_err(|e| e.to_string())?;
    if all.is_empty() {
        return Err("the project has no sheet to export: make a drawing set first (create_drawing_set)".to_string());
    }
    let mut numbers: Vec<String> = vec![];
    for w in str_list(&a["sheets"]) {
        let Some((_, d)) = all.iter().find(|(_, d)| d.number.trim().eq_ignore_ascii_case(w.trim())) else {
            let have: Vec<&str> = all.iter().take(20).map(|(_, d)| d.number.as_str()).collect();
            return Err(format!("no sheet {}; sheets: {}", fmt::text(&w), have.join(", ")));
        };
        if !numbers.contains(&d.number) {
            numbers.push(d.number.clone());
        }
    }
    let n = if numbers.is_empty() { all.len() } else { numbers.len() };
    c.send(FromWorker::DwgOffer { numbers, n, path });
    let mut o = out(c);
    o.put("status", &json!("offered"));
    o.put("sheets", &json!(n));
    Ok(o.finish().into())
}

fn el_text(k: &ElKey) -> String {
    format!("{}:{}", k.0, k.1)
}

pub(super) fn scope_of(c: &Core, a: &J) -> Result<CheckScope, String> {
    if let Some(l) = a["level"].as_i64() {
        return Ok(CheckScope::Level(l));
    }
    if a["refs"].is_array() {
        let mut els = vec![];
        for s in str_list(&a["refs"]) {
            let r = ElRef::parse(&s).map_err(|e| e.0)?;
            let cat = norm_cat(&r.cat)
                .ok_or_else(|| format!("unknown category: {}", fmt::text(&r.cat)))?;
            let id = match r.id {
                IdOrNew::Id(i) => i,
                IdOrNew::New(n) => *c
                    .plan
                    .slots
                    .get(&n)
                    .ok_or_else(|| format!("no new element n{n}"))?,
            };
            els.push((table_of(cat).to_string(), id));
        }
        return Ok(CheckScope::Elements(els));
    }
    Ok(CheckScope::All)
}

fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

/// Every rule over `scope`; one failing rule does not hide the others.
fn rules_over(
    c: &Core,
    ids: &[String],
    scope: &CheckScope,
    cx: &CallCx<'_>,
) -> Result<(Vec<Finding>, Vec<&'static str>, Vec<J>, Vec<&'static str>), String> {
    let all = plan::all_rules(&c.rules);
    if let Some(bad) = ids
        .iter()
        .find(|i| !all.iter().any(|r| r.id() == i.as_str()))
    {
        return Err(format!("unknown rule {}", fmt::text(bad)));
    }
    let mut found: Vec<Finding> = vec![];
    let (mut ran, mut failed, mut not_run) = (vec![], vec![], vec![]);
    for r in &all {
        if cx.cancel.is_cancelled() {
            return Err("cancelled".to_string());
        }
        if !(ids.is_empty() || ids.iter().any(|i| i == r.id())) {
            not_run.push(r.id());
            continue;
        }
        match r.run(&c.ed.model, scope, &mut found) {
            Ok(()) => ran.push(r.id()),
            Err(e) => failed.push(json!({"rule": r.id(), "error": fmt::text(&e.to_string())})),
        }
    }
    Ok((found, ran, failed, not_run))
}

/// Notes the findings that stand now under a name, for `run_checks` with `since`.
fn mark_checkpoint(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let name = fmt::text(a["name"].as_str().unwrap_or_default());
    if name.trim().is_empty() || name.starts_with("c:") {
        return Err(CmdError::wire(ErrorCode::InvalidArgs, "args.name is a name, not empty and not c:<number>"));
    }
    let (found, _, failed, _) = rules_over(c, &[], &CheckScope::All, cx)?;
    let head = c.ed.model.change_head();
    let print = super::checkpoints::print_of(&found);
    let n = print.len();
    c.checkpoints.mark(&name, head, print);
    let mut o = out(c);
    o.put("token", &json!(super::checkpoints::token_text(head)));
    o.put("name", &json!(name));
    o.put("findings", &json!(n));
    o.put("rules_failed", &json!(failed));
    Ok(o.finish().into())
}

/// "checked N elements against rules [..]: X pass, Y findings"; a rule passes when it ran and
/// raised nothing. Info findings count in Y like in `total`.
fn checks_summary(scope: &CheckScope, ran: &[&str], found: &[Finding]) -> String {
    let what = match scope {
        CheckScope::Elements(l) => format!("{} elements", l.len()),
        CheckScope::Level(l) => format!("level {l}"),
        _ => "the whole model".to_string(),
    };
    let pass = ran.iter().filter(|r| !found.iter().any(|f| f.rule == **r)).count();
    let [errors, warnings, notes] = ddc_model::checks::totals(found);
    format!(
        "checked {what} against rules [{}]: {pass} pass, {} findings ({} error, {} warning, {} info)",
        ran.join(", "),
        errors + warnings + notes,
        errors,
        warnings,
        notes,
    )
}

/// What a person needs to cite a finding: rule id, its title and source when the project defines
/// them, the English message and the `table#id` elements.
fn finding_cite(f: &Finding, defs: &[ddc_model::checks::RuleDef], cat: &ddc_ui::Catalog) -> J {
    let text = super::ui::logic::finding_text(cat, f);
    let els: Vec<String> = f.elements.iter().take(20).map(|e| format!("{}#{}", e.0, e.1)).collect();
    let def = defs.iter().find(|d| d.id == f.rule);
    let title = def.map(|d| d.title.as_str()).unwrap_or_default();
    let clause = def.and_then(|d| d.source_text.as_deref()).unwrap_or_default();
    let mut cite = format!("{}: {text}", f.rule);
    if !els.is_empty() {
        cite = format!("{cite} [{}]", els.join(", "));
    }
    json!({"title": title, "clause": clause, "text": text, "cite": cite})
}

/// The moving parts a clash answer does not cover, with the reason for each; `None` when none.
fn motion_note(c: &Core, scope: &CheckScope) -> Result<Option<J>, String> {
    let mut unchecked = c.ed.model.swing_unchecked().map_err(|e| e.to_string())?;
    if let CheckScope::Elements(keys) = scope {
        unchecked.retain(|u| keys.iter().any(|k| k.0 == "comp" && k.1 == u.comp));
    }
    let parts: Vec<J> = unchecked
        .iter()
        .take(MAX_FINDINGS)
        .map(|u| {
            let why = if u.unbounded { "its formula gives no bound on the travel" } else { "only the drawn position is compared; call clash with motion true" };
            json!({"part": el_text(&("comp".to_string(), u.comp)), "reason": why})
        })
        .collect();
    Ok((!unchecked.is_empty()).then(|| json!({"count": unchecked.len(), "parts": parts})))
}

fn run_checks(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let started = web_time::Instant::now();
    let ids = str_list(&a["rules"]);
    let since = match a["since"].as_str() {
        Some(s) => Some(c.checkpoints.since(&c.ed.model, s)?),
        None => None,
    };
    let scope = match &since {
        Some(s) => CheckScope::Elements(s.changed.clone()),
        None => scope_of(c, &a["scope"])?,
    };
    let (mut found, ran, failed, not_run) = rules_over(c, &ids, &scope, cx)?;
    let head = c.ed.model.change_head();
    let mut resolved: Vec<String> = vec![];
    let mut baseline = None;
    if let Some(sn) = &since {
        let now = super::checkpoints::print_of(&found);
        if let Some(base) = &sn.baseline {
            // a finding of the mark is cleared when the changes touched its elements and it is gone;
            // a rule this run did not execute cannot clear anything (the mark holds every rule)
            let touched: std::collections::HashSet<&ElKey> = sn.changed.iter().collect();
            resolved = base
                .iter()
                .filter(|(k, els)| {
                    let rule = k.split('|').next().unwrap_or_default();
                    ran.iter().any(|r| *r == rule) && !now.contains_key(*k) && els.iter().any(|e| touched.contains(e))
                })
                .map(|(k, _)| fmt::text(k))
                .collect();
            resolved.sort();
            found.retain(|f| !base.contains_key(&super::checkpoints::fingerprint(f)));
        }
        baseline = Some(if sn.baseline.is_some() { "ledger" } else { "scope_only" });
    } else if ids.is_empty() && scope == CheckScope::All {
        c.checkpoints.record(head, super::checkpoints::print_of(&found));
    }
    let defs = c.ed.model.project_rules().map_err(|e| e.to_string())?;
    let company: Vec<String> = defs.iter().map(|r| r.id.clone()).collect();
    if let Some(least) = a["severity"].as_str() {
        let want = |s: &str| s == "error" || (least == "warning" && s != "info") || least == "info";
        found.retain_mut(|f| {
            if f.msg_key != "ai.check.more" {
                return want(severity(f.severity));
            }
            // the line counts what a cap left out: of the asked severities only
            let [e, w, n] = ddc_model::checks::left_out(std::slice::from_ref(f));
            let count = [(e, "error"), (w, "warning"), (n, "info")];
            let count: usize = count.iter().filter(|c| want(c.1)).map(|c| c.0).sum();
            let of = |want: bool, v: usize| if want { v } else { 0 };
            f.args = vec![
                ("count", count.to_string()),
                ("errors", of(want("error"), e).to_string()),
                ("warnings", of(want("warning"), w).to_string()),
            ];
            count > 0
        });
    }
    found.sort_by_key(|f| f.severity);
    let by_kind = by_cause(&mut found);
    let total = true_total(&found);
    let summary = checks_summary(&scope, &ran, &found);
    let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
    // before the page is cut: the line may be on another page
    let cut_clashes = found.iter().any(|f| f.rule == "clashes" && f.msg_key == "ai.check.more");
    let listed = found.len();
    let skip = a["offset"].as_u64().map_or(0, |n| n as usize).min(listed);
    found.drain(..skip);
    found.truncate(MAX_FINDINGS);
    let mut list = Vec::with_capacity(found.len());
    for f in found {
        let id = c.remember_finding(&f);
        let args: serde_json::Map<String, J> = f
            .args
            .iter()
            .map(|x| (x.0.to_string(), json!(x.1)))
            .collect();
        let els: Vec<String> = f.elements.iter().take(20).map(el_text).collect();
        let cite = finding_cite(&f, &defs, &cat);
        list.push(json!({
            "ref": id,
            "rule": f.rule,
            "title": cite["title"],
            "clause": cite["clause"],
            "severity": severity(f.severity),
            "msg": f.msg_key,
            "text": cite["text"],
            "cite": cite["cite"],
            "args": args,
            "elements": els,
            "fixable": !matches!(f.fix, Fix::None),
        }));
    }
    let mut o = out(c);
    o.put("summary", &json!(summary));
    o.put("total", &json!(total));
    if !by_kind.is_empty() {
        o.put("clashes_by_kind", &json!(by_kind));
        if cut_clashes {
            o.put("clashes_by_kind_note", &json!("counts the listed clashes only; total has them all"));
        }
    }
    o.put("rules_ran", &json!(ran));
    o.put("rules_not_run", &json!(not_run));
    o.put("rules_failed", &json!(failed));
    // said apart from the findings: the list is cut to a page and Info goes last
    if ran.iter().any(|r| *r == "clashes") {
        if let Some(note) = motion_note(c, &scope)? {
            o.put_own("motion_not_checked", &note);
        }
    }
    o.put("company_rules", &json!(company));
    o.put("basis", &json!("Model checks only: passing means these rules found nothing. It is not proof of code compliance."));
    o.put("token", &json!(super::checkpoints::token_text(head)));
    if let (Some(sn), Some(b)) = (&since, baseline) {
        o.put("since", &json!(super::checkpoints::token_text(sn.head)));
        o.put("baseline", &json!(b));
        o.put("scope_size", &json!(sn.changed.len()));
        o.put("elapsed_ms", &json!(started.elapsed().as_secs_f64() * 1e3));
        resolved.truncate(MAX_FINDINGS);
        o.put("resolved", &json!(resolved));
    }
    // the page leaves room for the lines that say what follows it
    let cap = o.left().saturating_sub(250);
    let n = o.list_capped("findings", &list, cap);
    if total > n {
        let more = if skip + n < listed { "next.offset gives the next page" } else { "the rest is only counted" };
        o.put("shown", &json!(format!("showing {n} of {total} from offset {skip}; {more}; rules or scope narrow")));
    }
    if n > 0 && skip + n < listed {
        o.put("next", &json!({"offset": skip + n}));
    }
    Ok(o.finish().into())
}

/// Puts the clashes of one cause beside each other (rule, pair of kinds, then the element met),
/// and counts them by pair of kinds, the commonest first.
fn by_cause(found: &mut [ddc_model::checks::Finding]) -> Vec<J> {
    let kinds = |f: &ddc_model::checks::Finding| -> Option<String> {
        let get = |n: &str| f.args.iter().find(|a| a.0 == n).map(|a| a.1.clone());
        (f.msg_key == "ai.check.clash").then(|| Some(format!("{} x {}", get("a")?, get("b")?)))?
    };
    let mut rules: Vec<&str> = vec![];
    let mut count: std::collections::BTreeMap<String, usize> = Default::default();
    for f in found.iter() {
        if !rules.contains(&f.rule) {
            rules.push(f.rule);
        }
        if let Some(k) = kinds(f) {
            *count.entry(k).or_default() += 1;
        }
    }
    found.sort_by_cached_key(|f| {
        let k = kinds(f);
        let met = k.as_ref().and_then(|_| f.elements.get(1).cloned());
        (f.severity, rules.iter().position(|r| *r == f.rule), k, met)
    });
    let mut count: Vec<(String, usize)> = count.into_iter().collect();
    count.sort_by(|a, b| b.1.cmp(&a.1));
    count.into_iter().map(|(k, n)| json!({"kinds": k, "n": n})).collect()
}

/// Findings a rule found, counting those its cap left out (an `ai.check.more` line carries them).
fn true_total(found: &[ddc_model::checks::Finding]) -> usize {
    found
        .iter()
        .map(|f| match f.msg_key {
            "ai.check.more" => f.args.iter().find(|a| a.0 == "count").and_then(|a| a.1.parse().ok()).unwrap_or(0),
            _ => 1,
        })
        .sum()
}

const REQ_BASIS: &str = "Information requirements only: passing means the listed values are \
    present and well-formed. It is not proof of code compliance.";
const REQ_LIMIT: u64 = ddc_ai::limits::REQ_LIST.n();

/// The stored requirements on the tool's scope, narrowed to `cat` when given.
fn req_report(c: &Core, a: &J) -> Result<ddc_model::checks::ReqReport, String> {
    let scope = scope_of(c, &a["scope"])?;
    let mut rep = ddc_model::checks::requirements_report(&c.ed.model, &scope)
        .map_err(|e| e.to_string())?;
    if let Some(w) = a["cat"].as_str() {
        let want = ddc_model::checks::canon_cat(w)
            .ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
        rep.cats.retain(|x| x.cat == want);
    }
    Ok(rep)
}

fn req_line(l: &ddc_model::checks::ReqLine) -> J {
    json!({
        "rule": l.rule_id,
        "source": l.origin,
        "param": l.param,
        "required": l.required,
        "kind": l.rule.kind(),
        "allowed": l.rule.text(),
        "phase": l.phase,
        "type": l.scope.type_name,
        "ran": l.ran,
        "checked": l.checked,
        "missing": l.missing(),
        "invalid": l.invalid(),
    })
}

fn no_requirements(c: &Core) -> Result<Option<Done>, String> {
    if !c.ed.model.requirements().map_err(|e| e.to_string())?.is_empty() {
        return Ok(None);
    }
    let mut o = out(c);
    o.put("status", &json!("no_requirements"));
    o.put("hint", &json!("Load a requirements workbook first (load_requirements)."));
    Ok(Some(o.finish().into()))
}

fn check_requirements(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(d) = no_requirements(c)? {
        return Ok(d);
    }
    let rep = req_report(c, a)?;
    let scope = scope_of(c, &a["scope"])?;
    let ids: Vec<&str> = rep
        .cats
        .iter()
        .flat_map(|x| x.lines.iter().map(|l| l.rule_id.as_str()))
        .collect();
    let arg = |f: &Finding, k: &str| {
        f.args.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default()
    };
    let mut found: Vec<Finding> =
        ddc_model::checks::requirement_findings(&c.ed.model, &scope)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|f| ids.contains(&arg(f, "rule").as_str()))
            .collect();
    let total = found.len();
    found.truncate(MAX_FINDINGS);
    let mut list = Vec::with_capacity(found.len());
    for f in found {
        let id = c.remember_finding(&f);
        let els: Vec<String> = f.elements.iter().take(20).map(el_text).collect();
        list.push(json!({
            "ref": id,
            "rule": arg(&f, "rule"),
            "param": arg(&f, "param"),
            "value": arg(&f, "value"),
            "problem": if f.msg_key.ends_with("missing") { "missing" } else { "invalid" },
            "elements": els,
            "fixable": !matches!(f.fix, Fix::None),
        }));
    }
    let cats: Vec<J> = rep
        .cats
        .iter()
        .map(|x| {
            json!({
                "cat": x.cat,
                "compliant": format!("{} of {}", x.compliant, x.total),
                "failing": x.total - x.compliant,
                "lines": x.lines.iter().map(req_line).collect::<Vec<_>>(),
            })
        })
        .collect();
    let (fixable, manual) = rep.fixable_split();
    let mut o = out(c);
    o.put("compliant", &json!(format!("{} of {}", rep.compliant(), rep.total())));
    o.put("categories", &json!(cats));
    o.put("fixable", &json!(fixable));
    o.put("manual", &json!(manual));
    o.put("findings_total", &json!(total));
    o.put("basis", &json!(REQ_BASIS));
    o.list("findings", &list);
    Ok(o.finish().into())
}

fn requirements_report(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(d) = no_requirements(c)? {
        return Ok(d);
    }
    let rep = req_report(c, a)?;
    let limit = a["limit"].as_u64().unwrap_or(REQ_LIMIT).min(200) as usize;
    let cats: Vec<J> = rep
        .cats
        .iter()
        .map(|x| {
            let lines: Vec<J> = x
                .lines
                .iter()
                .map(|l| {
                    let mut j = req_line(l);
                    let failing: Vec<J> = l
                        .hits
                        .iter()
                        .take(limit)
                        .map(|h| {
                            json!({
                                "element": el_text(&h.el),
                                "value": h.value,
                                "problem": if h.missing { "missing" } else { "invalid" },
                                "fixable": h.fixable,
                            })
                        })
                        .collect();
                    j["failing"] = json!(failing);
                    j["more"] = json!(l.hits.len().saturating_sub(limit));
                    j
                })
                .collect();
            json!({
                "cat": x.cat,
                "compliant": format!("{} of {}", x.compliant, x.total),
                "lines": lines,
            })
        })
        .collect();
    let export = a["export"].as_bool().unwrap_or(false) && !rep.cats.is_empty();
    if export {
        c.send(FromWorker::Req(super::session::ReqOffer::Export));
    }
    let mut o = out(c);
    o.put("requirements", &json!(rep.requirements()));
    o.put("compliant", &json!(format!("{} of {}", rep.compliant(), rep.total())));
    o.put("categories", &json!(cats));
    if export {
        o.put("export", &json!("offered: the person chooses the file; the saved model is used"));
    }
    o.put("basis", &json!(REQ_BASIS));
    Ok(o.finish().into())
}

/// The words models use for clash groups: the create names (`floor`, `cable_tray`), plurals,
/// and `mep` for every run category.
pub(super) fn clash_cats(words: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words {
        let w = w.trim().to_ascii_lowercase();
        let one = match w.as_str() {
            "mep" | "mep_run" | "mep_runs" | "runs" => vec!["duct", "pipe", "tray", "conduit"],
            "floor" | "floors" | "slabs" => vec!["slab"],
            "cable_tray" | "cable_trays" | "trays" => vec!["tray"],
            "columns" | "col" => vec!["column"],
            "braces" | "bracing" => vec!["brace"],
            "footings" | "strip_footing" | "strip_footings" | "raft" | "rafts" | "pile" | "piles" => vec!["footing"],
            "stairs" => vec!["stair"],
            "railings" => vec!["railing"],
            "roofs" => vec!["roof"],
            "ceilings" => vec!["ceiling"],
            "component" | "components" | "family" | "families" => vec!["comp"],
            "ducts" | "pipes" | "conduits" | "walls" | "beams" => vec![w.trim_end_matches('s')],
            _ => vec![w.as_str()],
        };
        for c in one {
            if !out.iter().any(|x| x == c) {
                out.push(c.to_string());
            }
        }
    }
    out
}

pub(super) fn clash_side(a: &J) -> Result<ClashSide, String> {
    // the model category of floors is slab
    let cats = clash_cats(str_list(&a["cats"]));
    if let Some(bad) = cats.iter().find(|x| !CLASH_CATS.contains(&x.as_str())) {
        return Err(format!(
            "unknown clash category {}; use {}, floor",
            fmt::text(bad),
            CLASH_CATS.join(", ")
        ));
    }
    let only = if a["refs"].is_array() {
        let mut v = vec![];
        for s in str_list(&a["refs"]) {
            let (cat, id) = s
                .split_once(':')
                .ok_or_else(|| format!("bad reference: {}", fmt::text(&s)))?;
            v.push((
                cat.to_string(),
                id.parse::<i64>()
                    .map_err(|_| format!("bad reference: {}", fmt::text(&s)))?,
            ));
        }
        Some(v)
    } else {
        None
    };
    Ok(ClashSide {
        cats,
        level: a["level"].as_i64(),
        only,
    })
}

/// The references of a side as the check names them. One that is not in the model or not in the
/// side's categories would select nothing and read as "no clashes".
pub(super) fn clash_refs(m: &ddc_model::Model, mut side: ClashSide) -> Result<ClashSide, String> {
    for k in side.only.iter_mut().flatten() {
        let said = fmt::text(&el_text(k));
        let cat = match k.0.trim().to_ascii_lowercase().as_str() {
            "floor" => "slab".to_string(),
            "cable_tray" => "tray".to_string(),
            "component" | "family" => "comp".to_string(),
            c => c.to_string(),
        };
        *k = m.clash_key_of(&(cat, k.1)).map_err(|_| format!("no element {said}"))?;
        let cat = ddc_model::clash_cat_of(&k.0);
        if !CLASH_CATS.contains(&cat) {
            return Err(format!("{said} cannot be checked for clashes; use {}", CLASH_CATS.join(", ")));
        }
        if !m.clash_has(k).map_err(|e| e.to_string())? {
            return Err(format!("no element {said}"));
        }
        if !side.cats.iter().any(|c| c == cat) {
            return Err(format!("{said} is a {cat}, which is not in cats of its side"));
        }
    }
    Ok(side)
}

fn clash(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if super::coord_tool::wanted(a) {
        return super::coord_tool::clash(c, a, cx);
    }
    let params = ClashParams {
        a: clash_refs(&c.ed.model, clash_side(&a["a"])?)?,
        b: clash_refs(&c.ed.model, clash_side(&a["b"])?)?,
        tolerance: a["tolerance"].as_f64().unwrap_or(0.0),
        ..ClashParams::default()
    };
    let prog = super::tool_progress::current(&c.tools_now);
    let phase = |key: &str| {
        if let Some(p) = &prog {
            p.set_detail(&format!("clash|{key}"));
        }
    };
    phase("job.stage.meshes");
    let heard = prog.clone();
    let count: ddc_model::TickFn = std::sync::Arc::new(move |_, done, total| {
        if let Some(p) = &heard {
            p.set_total(total);
            p.set(done);
        }
    });
    let input = ddc_model::with_ticks(count, || c.ed.model.clash_input(&params)).map_err(|e| e.to_string())?;
    phase("clash.running");
    let mut hits = input.run(&|done, total| {
        if let Some(p) = &prog {
            p.set_total(total as u64);
            p.set(done as u64);
        }
        !cx.cancel.is_cancelled() && !ddc_geom::cancel::requested()
    });
    if cx.cancel.is_cancelled() || ddc_geom::cancel::requested() {
        return Err("cancelled".to_string());
    }
    if a["motion"].as_bool() == Some(true) {
        follow_motion(c, cx)?;
    }
    hits.sort_by(|x, y| y.volume.total_cmp(&x.volume));
    let list: Vec<J> = hits
        .iter()
        .take(MAX_FINDINGS)
        .map(|h| json!({"a": el_text(&h.a), "b": el_text(&h.b), "volume": fmt::qty(h.volume), "depth": fmt::num(clash_side_len(h, f64::min)), "length": fmt::num(clash_side_len(h, f64::max)), "touch": h.volume <= 1e-9, "level": h.level, "at": [fmt::num((h.lo[0] + h.hi[0]) / 2.0), fmt::num((h.lo[1] + h.hi[1]) / 2.0), fmt::num((h.lo[2] + h.hi[2]) / 2.0)]}))
        .collect();
    let mut o = out(c);
    o.put("total", &json!(hits.len()));
    o.put("units", &json!({"volume": "m3", "depth": "m", "length": "m"}));
    if hits.iter().take(MAX_FINDINGS).any(|h| ddc_model::clash_by_box(&h.a, &h.b)) {
        o.put_own("volume_note", &json!("pairs with a brace, footing, stair, railing, roof, ceiling or comp: volume of the box around the overlap"));
    }
    if hits.len() > list.len() {
        o.put("shown", &json!(format!("showing {} of {}", list.len(), hits.len())));
    }
    motion_answer(c, &mut o)?;
    o.list("hits", &list);
    Ok(o.finish().into())
}

/// Follows the moving parts of the project through their travel, with progress and Cancel.
pub(super) fn follow_motion(c: &mut Core, cx: &CallCx<'_>) -> Result<(), String> {
    let prog = super::tool_progress::current(&c.tools_now);
    let phase = |key: &str| {
        if let Some(p) = &prog {
            p.set_detail(&format!("clash|{key}"));
        }
    };
    phase("clash.running");
    let mark = c.ed.model.swing_mark().map_err(|e| e.to_string())?;
    let heard = |done: usize, total: usize| {
        if let Some(p) = &prog {
            if total > 0 {
                p.set_total(total as u64);
                p.set(done as u64);
            }
        }
        !cx.cancel.is_cancelled() && !ddc_geom::cancel::requested()
    };
    let inner = prog.clone();
    let count: ddc_model::TickFn = std::sync::Arc::new(move |_, done, total| {
        if let Some(p) = &inner {
            p.set_total(total);
            p.set(done);
        }
    });
    let input = ddc_model::with_ticks(count, || {
        c.ed.model.swing_input_with(None, &|stage, done, total| {
            phase(stage);
            heard(done, total)
        })
    });
    let input = input.map_err(|e| e.to_string())?;
    phase("clash.running");
    let found = input.run(&heard);
    // what was followed before a stop stays followed, the rest stays listed as not checked
    c.ed.model.swing_checked(mark, &found);
    if cx.cancel.is_cancelled() || ddc_geom::cancel::requested() {
        return Err("cancelled".to_string());
    }
    Ok(())
}

/// What a clash answer says about moving parts: the blocked ones and those not covered.
pub(super) fn motion_answer(c: &Core, o: &mut Out) -> Result<(), String> {
    let blocked = c.ed.model.swing_blocked().map_err(|e| e.to_string())?;
    if !blocked.is_empty() {
        let parts: Vec<J> = blocked
            .iter()
            .take(MAX_FINDINGS)
            .map(|b| json!({"part": el_text(&("comp".to_string(), b.comp)), "meets": b.meets.iter().take(5).map(el_text).collect::<Vec<_>>(), "reaches": b.note}))
            .collect();
        o.put_own("motion_blocked", &json!({"count": blocked.len(), "parts": parts}));
    }
    if let Some(note) = motion_note(c, &CheckScope::All)? {
        o.put_own("motion_not_checked", &note);
    }
    Ok(())
}

/// The shortest (penetration depth) or longest side of a clash's overlap box.
fn clash_side_len(h: &ddc_model::ClashHit, pick: fn(f64, f64) -> f64) -> f64 {
    let sides = (0..3).map(|i| (h.hi[i] - h.lo[i]).max(0.0));
    sides.reduce(pick).unwrap_or(0.0)
}

fn check_layout(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use super::layout_check as lc;
    let level = match &a["level"] {
        J::Null => None,
        _ => Some(super::tools_write::level_of(c, a, "level", 0)?),
    };
    let min = match a.get("min_width") {
        None | Some(J::Null) => lc::MIN_WIDTH,
        Some(v) => v.as_f64().filter(|w| (0.1..=20.0).contains(w)).ok_or("min_width must be 0.1 to 20 metres")?,
    };
    let plan = lc::plan_of(&c.ed)?;
    let found = lc::check(&plan, level, min);
    let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &found {
        *by_rule.entry(f.rule).or_default() += 1;
    }
    let list: Vec<J> = found.iter().take(MAX_FINDINGS).map(lc::Finding::json).collect();
    let drawn = super::as_drawn::fields(&c.ed.model, level, a)?;
    let building = super::building_check::check(&c.ed.model, &plan, level)?;
    let mut o = out(c);
    o.put("units", &json!({"length": "m"}));
    for (key, value) in &drawn {
        if let Some(rows) = value.as_array() {
            o.list(key, rows);
        } else {
            o.put(key, value);
        }
    }
    o.put("total", &json!(found.len()));
    o.put("by_rule", &json!(by_rule));
    o.list("findings", &list);
    if !building.is_empty() {
        o.put("building_total", &json!(building.len()));
        let list: Vec<J> = building.iter().take(MAX_FINDINGS).map(lc::Finding::json).collect();
        o.list("building", &list);
    }
    if found.is_empty() {
        o.put_own("note", &json!("no layout findings; this covers door clearance, entrance reachability, room width, overlapping rooms, rooms without a door, wall ends that meet nothing and a stair to every storey"));
    }
    Ok(o.finish().into())
}

fn query_spatial(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let space = super::qspatial::space_shared(&c.ed)?;
    let (_, hits) = super::qspatial::all_hits(&space, a)?;
    let keys: Vec<Key> = hits.iter().map(|h| Key { cat: h.cat, id: h.id }).collect();
    let set = (!keys.is_empty()).then(|| {
        let marks = c.marks_of(&keys);
        c.sets.add_marked(keys, vec![], marks)
    });
    Ok(super::qspatial::answer(&space, a, c.max_chars, set)?.into())
}

fn query_relations(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let rel = super::qrel::rel_of(&c.ed)?;
    Ok(super::qrel::answer_relations(&rel, a, c.max_chars)?.into())
}

fn query_topology(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let rel = super::qrel::rel_of(&c.ed)?;
    Ok(super::qrel::answer_topology(&rel, a, c.max_chars)?.into())
}

fn get_plan(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let v = c.build_view(false).map_err(|e| e.to_string())?;
    let items: Vec<J> = v
        .items
        .iter()
        .map(|i| json!({"item": i.id, "title": i.title, "why": i.why, "checked": i.checked, "depends_on": i.depends_on, "conflict": i.conflict, "reads": i.sets.reads.summary(), "writes": i.sets.writes.summary()}))
        .collect();
    let (add, chg, del) = plan::counts(&v.diff);
    let issues: Vec<J> = v
        .issues
        .iter()
        .map(|i| json!({"block": i.level == super::validate::IssueLevel::Block, "item": i.item, "key": i.text_key, "args": i.args}))
        .collect();
    let diff: Vec<J> = v
        .diff
        .iter()
        .map(|e| json!({"el": e.label, "kind": format!("{:?}", e.kind), "item": e.item}))
        .collect();
    let mut o = out(c);
    o.put(
        "counts",
        &json!({"created": add, "changed": chg, "deleted": del, "side_effects": v.secondary}),
    );
    o.put("items", &J::from(items));
    o.list("issues", &issues);
    o.list("diff", &diff);
    Ok(o.finish().into())
}

fn list_generators(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let items: Vec<J> = c.gens.iter().map(|g| json!({"id": g.id(), "summary": g.summary(), "variants": g.variants(), "params": g.params().len()})).collect();
    let mut o = out(c);
    o.put_own("note", &json!(ddc_gen::SCHEMATIC_NOTE));
    o.list("generators", &items);
    Ok(o.finish().into())
}

/// Block reference and recipe list, or one recipe's script (for run_script).
fn script_recipes(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_script::recipes;
    let mut o = out(c);
    match a.get("name").and_then(J::as_str) {
        // a tool recipe (the lattice tower is a generator, not a script) answers under its name
        Some(name) if recipes::recipe(name).is_none() && ddc_ai::toolset::recipe(name).is_some() => {
            o.put("name", &json!(name));
            o.put_own("recipe", &json!(ddc_ai::toolset::recipe(name)));
            o.put("next", &json!("not a script: follow this recipe"));
        }
        Some(name) => {
            let script = recipes::recipe(name).ok_or_else(|| {
                let all: Vec<&str> = recipes::RECIPES.iter().map(|(n, _)| *n).collect();
                CmdError::wire(
                    ErrorCode::NotFound,
                    format!("no recipe {}; recipes: {}", fmt::text(name), all.join(", ")),
                )
            })?;
            o.put("name", &json!(name));
            o.put_own("summary", &json!(recipes::summary(script)));
            o.put_own("script", &json!(script));
            o.put("next", &json!("run_script with this script (change params or options as asked), then read the realism findings and render_3d"));
        }
        None => {
            let items: Vec<J> = recipes::RECIPES
                .iter()
                .map(|(n, s)| json!({"name": n, "summary": recipes::summary(s)}))
                .collect();
            // own text, never clipped like model fields: the AI writes its script from it
            o.list("recipes", &items);
            o.put_own("blocks", &json!(recipes::BLOCKS));
            o.put_own("not_scripts", &json!({"lattice_frame": "an open steel lattice on legs (bracing in tiers, platforms, joints) is one run_generator call: script_recipes name lattice_frame"}));
        }
    }
    Ok(o.finish().into())
}

fn describe_generator(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let id = str_arg(a, "id")?;
    let g = *c
        .gens
        .iter()
        .find(|g| g.id() == id)
        .ok_or_else(|| {
            CmdError::wire(ErrorCode::NotFound, format!("no generator {}", fmt::text(id)))
        })?;
    let params: Vec<J> = g
        .params()
        .iter()
        .map(|p| {
            let kind = match p.kind {
                ParamKind::Length => json!("length"),
                ParamKind::Area => json!("area"),
                ParamKind::Count => json!("count"),
                ParamKind::Ratio => json!("ratio"),
                ParamKind::RoomList => json!("room_list"),
                ParamKind::Points => json!("points"),
                ParamKind::Rules => json!("rules"),
                ParamKind::Choice(c) => json!(c),
            };
            json!({"name": p.name, "kind": kind, "min": p.min, "max": p.max, "default": p.default, "help": p.help})
        })
        .collect();
    let mut o = out(c);
    o.put("id", &json!(g.id()));
    o.put("summary", &json!(g.summary()));
    o.put("variants", &json!(g.variants()));
    o.put_own("note", &json!(ddc_gen::SCHEMATIC_NOTE));
    o.put_own("params", &J::from(params));
    Ok(o.finish().into())
}

impl From<Reply> for Done {
    fn from(reply: Reply) -> Done {
        Done {
            reply,
            images: vec![],
        }
    }
}

fn list_options(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let set = a["set"].as_str();
    let (base, session_dir) = c.option_paths()?;
    let (_, db) = super::options_keep::locate(&session_dir);
    // no recipe file yet means no options were ever drafted
    let rows = if db.is_file() {
        let m = ddc_model::Model::open_copy(&base.to_string_lossy()).map_err(|e| e.to_string())?;
        let store = ddc_model::OptionStore::open(&db).map_err(|e| e.to_string())?;
        super::options_keep::list_rows(&m, &store, set)?
    } else {
        vec![]
    };
    let mut o = out(c);
    o.put("options", &json!(rows.len()));
    o.put(
        "note",
        &json!("accepted options are in the model; drafts have not reached it; stale options must be generated again"),
    );
    o.list("items", &rows);
    Ok(o.finish().into())
}

fn list_issues(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let limit = a["limit"].as_u64().map_or(20, |n| n.clamp(1, 100) as usize);
    let total = c.ed.model.topic_count().map_err(|e| e.to_string())?;
    let today = ddc_model::topic_today();
    let q = issue_query(a, today)?;
    let rows = c.ed.model.topic_find(&q).map_err(|e| e.to_string())?;
    let asks = c.ed.model.markup_requests().map_err(|e| e.to_string())?;
    let r3 = |x: f64| (x * 1000.0).round() / 1000.0;
    let shown: Vec<J> = rows
        .iter()
        .take(limit)
        .map(|r| {
            let mut v = json!({
                "id": r.id,
                "title": r.title,
                "status": r.status,
                "priority": r.priority,
                "assignee": r.assignee,
                "elements": r.elements,
                "comments": r.comments,
            });
            if !r.due.is_empty() {
                v["due"] = json!(r.due);
                v["overdue"] = json!(r.overdue(today));
            }
            let marks: Vec<J> = asks
                .iter()
                .filter(|k| k.issue == r.id)
                .map(|k| {
                    let mut m = json!({
                        "kind": k.kind,
                        "on": k.on,
                        "pts": k.pts.iter().map(|p| p.map(r3)).collect::<Vec<_>>(),
                    });
                    if !k.text.is_empty() {
                        m["text"] = json!(k.text);
                    }
                    if let (Some(a), Some(b)) = (k.measured, k.stated) {
                        (m["measured"], m["stated"]) = (json!(r3(a)), json!(r3(b)));
                    }
                    m
                })
                .collect();
            if !marks.is_empty() {
                v["markups"] = json!(marks);
                v["linked"] = json!(asks.iter().find(|k| k.issue == r.id).map(|k| k.elements.clone()));
            }
            v
        })
        .collect();
    let mut o = out(c);
    o.put("count", &json!(format!("{} of {}", shown.len(), total)));
    if shown.iter().any(|v| v.get("markups").is_some()) {
        o.put(
            "markups",
            &json!("open markups ask for changes: plan them on the linked elements, then answer in the issue"),
        );
    }
    if rows.len() > shown.len() {
        o.put("more", &json!(rows.len() - shown.len()));
    }
    o.list("items", &shown);
    Ok(o.finish().into())
}

/// `list_boundary_links`: the outline's edges and which of them follow a wall.
fn list_boundary_links(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_geom::sketch::SketchCurve;
    let host = super::modify_cmds::sketch_host_arg(c, a)?;
    let m = &c.ed.model;
    let links = m.boundary_links(host).map_err(|e| e.to_string())?;
    let Some(sk) = m.sketch_of(host).map_err(|e| e.to_string())? else {
        let mut o = out(c);
        o.put("edges", &json!([]));
        o.put("note", &json!("the outline has no sketch yet: no edge can follow a wall"));
        return Ok(o.finish().into());
    };
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    let items: Vec<J> = sk
        .curves
        .iter()
        .enumerate()
        .map(|(i, cv)| {
            let mut e = match cv {
                SketchCurve::Line { a, b } => json!({"edge": i, "a": [r(a.x), r(a.y)], "b": [r(b.x), r(b.y)]}),
                _ => json!({"edge": i, "curved": true}),
            };
            if let Some(l) = links.iter().find(|l| l.link.edge == i) {
                e["wall"] = json!(format!("wall:{}", l.link.wall));
                e["offset"] = json!(r(l.link.offset));
                e["state"] = json!(match l.state {
                    ddc_model::LinkState::Linked => "linked",
                    ddc_model::LinkState::SourceLost => "source_lost",
                    _ => "cannot_follow",
                });
            }
            e
        })
        .collect();
    let mut o = out(c);
    o.list("edges", &items);
    Ok(o.finish().into())
}

/// `list_groups`: every group with its instances and their members, as references.
fn list_unused(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let found = c.ed.model.purge_candidates().map_err(|e| e.to_string())?;
    let items: Vec<J> = found
        .iter()
        .map(|i| json!({"item": format!("{}:{}", i.table, i.id), "name": super::fmt::text(&i.name), "family": i.family.map(|f| format!("comp_family:{f}"))}))
        .collect();
    let mut o = out(c);
    o.put("count", &json!(items.len()));
    o.list("unused", &items);
    Ok(o.finish().into())
}

fn list_groups(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let m = &c.ed.model;
    let mut all = m.groups().map_err(|e| e.to_string())?;
    if let Some(s) = a["group"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        let id = s.strip_prefix("group:").and_then(|n| n.trim().parse::<i64>().ok());
        all.retain(|g| Some(g.id) == id || g.name == s);
        if all.is_empty() {
            return Err(format!("args.group: no group {}", super::fmt::text(s)));
        }
    }
    let mut items = vec![];
    for g in &all {
        let mut insts = vec![];
        for i in m.group_instances(g.id).map_err(|e| e.to_string())? {
            let members: Vec<String> = m
                .group_members(i.id)
                .map_err(|e| e.to_string())?
                .iter()
                .map(|(t, id)| format!("{}:{id}", super::modify_plan::cat_of_table(t)))
                .collect();
            insts.push(json!({"instance": format!("group_inst:{}", i.id), "level": format!("level:{}", i.level),
                              "at": [i.x, i.y], "members": members}));
        }
        items.push(json!({"group": format!("group:{}", g.id), "name": g.name, "instances": insts}));
    }
    let mut o = out(c);
    o.put("count", &json!(items.len()));
    o.list("groups", &items);
    Ok(o.finish().into())
}

fn list_hidden(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let view = super::view_cmds::view_arg(c, a)?;
    let items: Vec<J> = c
        .ed
        .model
        .view_hidden(view)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(t, id)| json!(format!("{}:{id}", super::modify_plan::cat_of_table(&t))))
        .collect();
    let mut o = out(c);
    o.put("count", &json!(items.len()));
    o.list("hidden", &items);
    Ok(o.finish().into())
}

/// The filter and order a `list_issues` call asks for: the issues window builds the same query.
pub(crate) fn issue_query(a: &J, today: i64) -> Result<ddc_model::TopicQuery, String> {
    let sort = match a["sort"].as_str() {
        Some(w) => ddc_model::TopicSort::parse(w).ok_or_else(|| format!("unknown sort: {}", super::fmt::text(w)))?,
        None => ddc_model::TopicSort::default(),
    };
    Ok(ddc_model::TopicQuery {
        status: a["status"].as_str().map(str::to_string),
        assignee: a["assignee"].as_str().map(|s| s.trim().to_string()),
        overdue_on: (a["overdue"].as_bool() == Some(true)).then_some(today),
        sort,
    })
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    fn keys(cat: &'static str, n: usize) -> Vec<Key> {
        (0..n).map(|i| Key { cat, id: i as i64 }).collect()
    }

    #[test]
    fn a_small_selection_is_listed_as_it_is() {
        assert!(selection_summary(&keys("wall", SELECTION_SHOWN)).is_none());
        assert!(selection_summary(&[]).is_none());
    }

    #[test]
    fn a_big_selection_becomes_counts_per_category() {
        let mut sel = keys("wall", 70);
        sel.extend(keys("door", 30));
        let (by_cat, more) = selection_summary(&sel).expect("over the cap");
        assert_eq!(more, 100 - SELECTION_SHOWN);
        assert_eq!(by_cat["wall"], json!(70));
        assert_eq!(by_cat["door"], json!(30));
    }

    #[test]
    fn the_selection_cursor_continues_right_after_the_listed_ids() {
        assert_eq!(parse_cursor(&selection_next(7)), Some((7, SELECTION_SHOWN)));
        assert_eq!(parse_set("s7"), Some(7));
        assert!(BIG_SELECTION_HINT.contains("selection_next"));
    }

    #[test]
    fn the_big_selection_hint_names_real_tools() {
        for name in ["page", "query_elements"] {
            assert!(BIG_SELECTION_HINT.contains(name), "{name}");
            assert!(catalog::find(name).is_some(), "{name}");
        }
    }
}

#[cfg(test)]
mod clash_word_tests {
    use super::*;

    fn words(w: &[&str]) -> Vec<String> {
        clash_cats(w.iter().map(|x| x.to_string()).collect())
    }

    #[test]
    fn a_clash_result_with_no_hit_names_the_moving_part_left_out() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let level = ed.model.add_level("M0", 0.0).unwrap();
        let fam = ed.model.load_family("ddcf 4\nfamily Flap\nextrude Leaf rect(0, 0, 900mm, 40mm) z(10mm, 2100mm)\njoint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)\ntype \"Standard\"\n").unwrap();
        let ty = ed.model.comp_types(fam).unwrap()[0].0;
        let id = ed.model.add_component(&ddc_model::CompSpec::at(level, ty, 50.0, 50.0)).unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "clash_motion");
        let cancel = ddc_ai::convo::CancelToken::new();
        let cx = CallCx { mode: ddc_ai::convo::Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: "en" };
        let done = clash(run.core_mut(), &json!({"a": {"cats": ["footing"]}, "b": {"cats": ["footing"]}}), &cx).unwrap();
        let text = &done.reply.text;
        assert!(text.contains("motion_not_checked") && text.contains(&format!("comp:{id}")), "{text}");
    }

    #[test]
    fn mep_and_the_create_names_reach_the_clash_categories() {
        assert_eq!(words(&["mep"]), ["duct", "pipe", "tray", "conduit"]);
        assert_eq!(words(&["cable_tray", "Floors", "walls", "mep", "pipe"]), ["tray", "slab", "wall", "duct", "pipe", "conduit"]);
        for w in ["mep", "cable_tray", "floor", "ducts", "columns"] {
            assert!(clash_side(&json!({"cats": [w]})).is_ok(), "{w}");
        }
        assert!(clash_side(&json!({"cats": ["furniture"]})).is_err());
        // every category with a body can be asked for, by the names models use
        assert_eq!(words(&["braces", "footings", "stairs", "railings", "roofs", "ceilings", "family"]), ["brace", "footing", "stair", "railing", "roof", "ceiling", "comp"]);
        for w in ["brace", "footing", "stair", "railing", "roof", "ceiling", "comp"] {
            assert!(clash_side(&json!({"cats": [w]})).is_ok(), "{w}");
        }
    }

    /// A reference counts under any name of its element; one that selects nothing is an error, not
    /// a check without clashes.
    #[test]
    fn a_reference_reaches_its_element_or_is_an_error() {
        use ddc_model::{FootingSpec, FootingStep};
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let level = ed.levels()[0].0;
        let mut pad = |x: f64| {
            ed.model
                .add_footing(&FootingSpec {
                    level,
                    column: None,
                    at: (x, 0.0),
                    rotation: 0.0,
                    round: false,
                    steps: vec![FootingStep { w: 1.0, l: 1.0, h: 0.5 }],
                    top_offset: 0.0,
                    material: "concrete".into(),
                })
                .unwrap()
        };
        let (one, _two) = (pad(0.0), pad(0.4));
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "clash_refs");
        let cancel = ddc_ai::convo::CancelToken::new();
        let cx = CallCx { mode: ddc_ai::convo::Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: "en" };
        let mut ask = |r: String, cats: &[&str]| clash(run.core_mut(), &json!({"a": {"cats": cats, "refs": [r]}, "b": {"cats": ["footing"]}}), &cx);
        for cat in ["iso_footing", "footing"] {
            let done = ask(format!("{cat}:{one}"), &["footing"]).unwrap_or_else(|e| panic!("{cat}: {e}"));
            assert!(done.reply.text.contains(&format!("footing:{one}")), "{cat}: {}", done.reply.text);
        }
        for (r, cats) in [("iso_footing:9999", &["footing"]), ("mep_run:7", &["pipe"]), ("sofa:1", &["footing"]), ("footing:1", &["wall"])] {
            assert!(ask(r.to_string(), cats).is_err(), "{r}");
        }
    }

    #[test]
    fn clashes_are_counted_by_kinds_and_listed_by_cause() {
        let f = |b: &str, met: i64| Finding {
            rule: "clashes",
            severity: Severity::Warning,
            elements: vec![("mep_run".to_string(), 1), (b.to_string(), met)],
            at: None,
            measure: None,
            msg_key: "ai.check.clash",
            args: vec![("a", "pipe".to_string()), ("b", b.to_string())],
            fix: Fix::None,
        };
        let mut found = vec![f("slab", 2), f("beam", 1), f("slab", 1), f("slab", 2)];
        let counts = by_cause(&mut found);
        assert_eq!(counts, vec![json!({"kinds": "pipe x slab", "n": 3}), json!({"kinds": "pipe x beam", "n": 1})]);
        let met: Vec<_> = found.iter().map(|f| (f.elements[1].0.as_str(), f.elements[1].1)).collect();
        assert_eq!(met, [("beam", 1), ("slab", 1), ("slab", 2), ("slab", 2)]);
    }

    #[test]
    fn run_checks_pages_past_the_first_reply() {
        let mut ed = crate::editor::Editor::new_in_memory().unwrap();
        let level = ed.levels()[0].0;
        let layer = ddc_model::LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let wt = ed.model.add_wall_type("W200", &[layer]).unwrap();
        for y in [0.0, 0.05, 0.1] {
            ed.model
                .add_wall(&ddc_model::WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                .unwrap();
        }
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "check_pages");
        let cancel = ddc_ai::convo::CancelToken::new();
        let cx = CallCx { mode: ddc_ai::convo::Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: "en" };
        let mut ask = |offset: u64| run_checks(run.core_mut(), &json!({"rules": ["clashes"], "offset": offset}), &cx).unwrap().reply.text;
        let (first, past) = (ask(0), ask(1000));
        assert!(first.contains("wall x wall"), "{first}");
        assert!(first.contains("ai.check.clash"), "{first}");
        assert!(!past.contains("ai.check.clash") && past.contains("wall x wall"), "{past}");
    }

    #[test]
    fn a_capped_rule_counts_what_it_left_out() {
        let f = |key: &'static str, args: Vec<(&'static str, String)>| Finding {
            rule: "clashes",
            severity: Severity::Error,
            elements: vec![],
            at: None,
            measure: None,
            msg_key: key,
            args,
            fix: Fix::None,
        };
        let mut found: Vec<Finding> = (0..500).map(|_| f("ai.check.clash", vec![])).collect();
        found.push(f("ai.check.more", vec![("count", "1534".to_string())]));
        assert_eq!(true_total(&found), 2034);
        assert_eq!(true_total(&found[..3]), 3);
    }
}

#[cfg(test)]
mod cite_tests {
    use super::*;
    use ddc_model::checks::RuleDef;

    fn finding(rule: &'static str, severity: Severity, els: Vec<ElKey>) -> Finding {
        Finding {
            rule,
            severity,
            elements: els,
            at: None,
            measure: None,
            msg_key: "ai.realism.tiny_part",
            args: vec![("name", "solid:4".to_string()), ("size", "3".to_string())],
            fix: Fix::None,
        }
    }

    #[test]
    fn a_clean_run_says_every_rule_passed() {
        let s = checks_summary(&CheckScope::All, &["a", "b"], &[]);
        assert_eq!(s, "checked the whole model against rules [a, b]: 2 pass, 0 findings (0 error, 0 warning, 0 info)");
    }

    #[test]
    fn a_finding_cites_rule_message_and_elements() {
        let f = finding("realism", Severity::Warning, vec![("wall".to_string(), 7)]);
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let c = finding_cite(&f, &[], &cat);
        let cite = c["cite"].as_str().unwrap();
        assert!(cite.starts_with("realism: ") && cite.ends_with("[wall#7]"), "{cite}");
        assert!(cite.contains("solid:4") && !cite.contains('{'), "{cite}");
        assert_eq!(c["title"], json!(""));
        let s = checks_summary(&CheckScope::All, &["realism", "integrity"], &[f]);
        assert!(s.contains("1 pass, 1 findings (0 error, 1 warning, 0 info)"), "{s}");
    }

    #[test]
    fn a_project_rule_adds_its_title_and_source() {
        let def = RuleDef {
            id: "company.door_width".into(),
            title: "Door width".into(),
            source_text: Some("SP 59 p.5.1.2".into()),
            severity: Severity::Error,
            scope: ddc_model::checks::RuleScope { cats: vec![], levels: None, type_name: None, when: None },
            check: ddc_model::checks::RuleCheck::ParamPresent { param: "width".into() },
        };
        let f = finding("company.door_width", Severity::Error, vec![("opening".to_string(), 3)]);
        let c = finding_cite(&f, &[def], &ddc_ui::Catalog::new(ddc_ui::Lang::En));
        assert_eq!((c["title"].as_str(), c["clause"].as_str()), (Some("Door width"), Some("SP 59 p.5.1.2")));
    }

    #[test]
    fn an_element_scope_counts_its_elements() {
        let scope = CheckScope::Elements(vec![("door".to_string(), 1), ("door".to_string(), 2)]);
        assert!(checks_summary(&scope, &["r"], &[]).starts_with("checked 2 elements against rules [r]: 1 pass"));
    }

    #[test]
    fn info_findings_count_as_findings_and_the_rule_does_not_pass() {
        let f = finding("r", Severity::Info, vec![]);
        let s = checks_summary(&CheckScope::Level(2), &["r"], &[f]);
        assert!(s.contains("level 2") && s.contains("0 pass, 1 findings (0 error, 0 warning, 1 info)"), "{s}");
        let c = finding_cite(&finding("r", Severity::Info, vec![]), &[], &ddc_ui::Catalog::new(ddc_ui::Lang::En));
        assert!(!c["cite"].as_str().unwrap().contains('['), "no elements, no brackets");
    }
}

#[cfg(test)]
mod sheet_tests {
    use super::*;

    const SYSTEM: &str = include_str!("../../../ai/data/system.md");

    fn has_word(line: &str, w: &str) -> bool {
        let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        line.match_indices(w).any(|(i, _)| edge(line[..i].chars().next_back()) && edge(line[i + w.len()..].chars().next()))
    }

    /// The prompt's sheet spares a `describe_category` call per category: it names every create field the tool would.
    #[test]
    fn the_prompt_sheet_names_every_create_field_of_its_categories() {
        let at = SYSTEM.find("## Fields of frequent categories").expect("no field sheet in the system prompt");
        let sheet = &SYSTEM[at..SYSTEM[at..].find("\n## ").map_or(SYSTEM.len(), |e| at + e)];
        for cat in ["wall", "floor", "door", "window", "room", "column", "beam", "ceiling", "roof"] {
            let line = sheet.lines().find(|l| l.starts_with("- ") && l.contains(&format!("`{cat}`"))).unwrap_or_else(|| panic!("no line for {cat}"));
            for f in category_fields(cat).unwrap()["create"].as_array().unwrap() {
                let word = f.as_str().unwrap().split(|c: char| c.is_whitespace() || c == ':' || c == '(').next().unwrap();
                assert!(has_word(line, word), "{cat}: the sheet lacks {word}: {line}");
            }
        }
        assert!(catalog::find("describe_category").is_some());
    }
}

#[cfg(test)]
mod type_help_tests {
    use super::*;

    /// What describe_category says a type table takes must be what the tools accept.
    #[test]
    fn type_table_help_names_words_the_create_tools_accept() {
        for table in ["wall_type", "slab_type", "member_type", "comp_type"] {
            let f = type_fields(table);
            let cat = f["create_cat"].as_str().unwrap_or_else(|| panic!("{table}: no create_cat"));
            assert!(norm_cat(cat).is_some(), "{table}: create_type would refuse cat {cat}");
            assert_eq!(plan::type_table(table).unwrap(), table);
            let how = f["how"].as_str().unwrap();
            assert!(how.contains(&format!("cat {cat}")) && how.contains(&format!("cat {table}")), "{how}");
        }
        assert!(norm_cat("wall_type").is_none(), "a table word is not a category for create_type");
    }
}
