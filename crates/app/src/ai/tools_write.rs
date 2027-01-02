// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Propose tools: each adds a plan item, compiled and run on the scratch copy at once, so the
//! model hears the exact outcome (`+3 ~0 −0`) and can reference what it just created.

use super::fmt::{self, Out};
use super::materials;
use super::rel_value;
use super::plan::{self, ElRef, FindingRef, NewElem, NewType, PlanOp, Targets, VariantInfo};
use super::rows;
use super::session::{Core, Done, FromWorker, Handler};
use super::sets::{norm_cat, parse_set, Key};
use crate::query;
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::CallCx;
use ddc_gen::GenOut;
use ddc_model::{LayerSpec, ParamSpec, ParamValue};
use serde_json::{json, Value as J};

const DEFAULT_VARIANTS: u64 = 3;
const STOREY: f64 = 3.0;

pub const HANDLERS: [(&str, Handler); 112] = [
    ("define_family", define_family),
    ("create_geometry", create_geometry),
    ("run_script", super::script_tools::run_script),
    ("rerun_recipe", super::script_tools::rerun_recipe),
    ("create_grids", create_grids),
    ("connect_members", connect_members),
    ("move_elements", super::modify_cmds::move_elements),
    ("copy_elements", super::modify_cmds::copy_elements),
    ("rotate_elements", super::modify_cmds::rotate_elements),
    ("mirror_elements", super::modify_cmds::mirror_elements),
    ("scale_elements", super::modify_cmds::scale_elements),
    ("array_elements", super::modify_cmds::array_elements),
    ("offset_wall", super::modify_cmds::offset_wall),
    ("split_wall", super::modify_cmds::split_wall),
    ("trim_lines", super::modify_cmds::trim_lines),
    ("extend_line", super::modify_cmds::extend_line),
    ("align_line", super::modify_cmds::align_line),
    ("distribute_openings", super::modify_cmds::distribute_openings),
    ("pin_elements", super::modify_cmds::pin_elements),
    ("add_dims", super::draft_cmds::add_dims),
    ("add_annotation", super::draft_cmds::add_annotation),
    ("match_properties", super::draft_cmds::match_properties),
    ("paste_elements", super::draft_cmds::paste_elements),
    ("flip_openings", super::modify_cmds::flip_openings),
    ("demolish_elements", super::modify_cmds::demolish_elements),
    ("join_elements", super::modify_cmds::join_elements),
    ("clean_outline", super::modify_cmds::clean_outline),
    ("join_geometry", super::modify_cmds::join_geometry),
    ("rename_view", super::modify_cmds::rename_view),
    ("convert_meshes", super::modify_cmds::convert_meshes),
    ("repeat_storey", super::modify_cmds::repeat_storey),
    ("create_level", super::modify_cmds::create_level),
    ("edit_level", super::modify_cmds::edit_level),
    ("set_view_props", super::modify_cmds::set_view_props),
    (ddc_ai::catalog::REPLACE_TEXT, super::text_cmds::replace_text),
    ("create_section", super::modify_cmds::create_section),
    (ddc_ai::catalog::CREATE_VIEWS, super::views_cmds::create_views),
    ("delete_level", super::modify_cmds::delete_level),
    ("set_value_source", super::modify_cmds::set_value_source),
    ("set_georef", super::modify_cmds::set_georef),
    ("set_project_units", super::modify_cmds::set_project_units),
    ("set_display_units", super::modify_cmds::set_display_units),
    ("insert_mep_fitting", super::modify_cmds::insert_mep_fitting),
    ("edit_circuit", super::modify_cmds::edit_circuit),
    ("set_view_visibility", super::view_cmds::set_view_visibility),
    ("set_view_hidden", super::view_cmds::set_view_hidden),
    ("set_view_crop", super::view_cmds::set_view_crop),
    ("save_view3d", super::view_cmds::save_view3d),
    ("edit_groups", super::modify_cmds::edit_groups),
    ("edit_boundary_links", super::modify_cmds::edit_boundary_links),
    ("tag_elements", super::modify_cmds::tag_elements),
    ("place_rooms", super::modify_cmds::place_rooms),
    ("author_scene", super::scene_cmd::author_scene),
    ("create_room", super::room_cmd::create_room),
    ("place_footings", super::modify_cmds::place_footings),
    ("annotate_plans", super::modify_cmds::annotate_plans),
    ("add_revision_cloud", super::modify_cmds::add_revision_cloud),
    ("room_loads", super::modify_cmds::room_loads),
    ("set_loads", super::modify_cmds::set_loads),
    ("place_foundation", super::build_tools::place_foundation),
    ("size_members", super::struct_tools::size_members),
    ("brace_frame", super::struct_tools::brace_frame),
    ("size_foundations", super::struct_tools::size_foundations),
    ("connect_frame", super::struct_tools::connect_frame),
    ("reinforce_members", super::struct_tools::reinforce_members),
    ("create_terrain", super::modify_cmds::create_terrain),
    (ddc_ai::catalog::EDIT_TERRAIN, super::terrain_cmds::edit_terrain),
    ("set_material", super::modify_cmds::set_material),
    (ddc_ai::catalog::ELEM_SET, super::elem_tools::elem_set),
    (ddc_ai::catalog::ELEM_SET_TYPE, super::elem_tools::elem_set_type),
    (ddc_ai::catalog::EDIT_TYPE, super::elem_tools::edit_type),
    (ddc_ai::catalog::MEASURE_SAVE, super::form_cmds::measure_save),
    (ddc_ai::catalog::SCOPE_SET_INTENT, super::scope_tools::scope_set_intent),
    (ddc_ai::catalog::SCOPE_SET_FACT, super::scope_tools::scope_set_fact),
    (ddc_ai::catalog::EDIT_MASS, super::form_cmds::edit_mass),
    (ddc_ai::catalog::MASS_TO_FAMILY, super::form_cmds::mass_to_family),
    (ddc_ai::catalog::MAKE_FAMILY, super::modify_cmds::make_family),
    ("edit_wall_type", super::type_lib_tools::edit_wall_type),
    ("copy_types_from", super::type_lib_tools::copy_types_from),
    ("update_elements", update_elements),
    ("replace_type", replace_type),
    ("create_elements", create_elements),
    (ddc_ai::catalog::UNDERLAY_TRACE, super::attach::underlay_trace),
    (ddc_ai::catalog::UNDERLAY_DETAIL, super::attach::underlay_detail),
    (ddc_ai::catalog::PLAN_FROM_IMAGE, super::plan_read::plan_from_image),
    ("delete_elements", delete_elements),
    ("purge_unused", super::draft_cmds::purge_unused),
    ("create_type", create_type),
    ("add_param", add_param),
    ("load_family", load_family),
    ("run_generator", run_generator),
    ("generate_options", generate_options),
    ("discard_option", discard_option),
    ("apply_fix", apply_fix),
    ("define_rule", define_rule),
    ("create_issue", create_issue),
    ("review_clashes", super::coord_tool::review),
    ("ids_to_issues", super::ids_tool::ids_to_issues),
    ("drop_item", drop_item),
    ("replan_items", super::replan::replan_items),
    ("undo_step", super::history::undo_step),
    ("redo_step", super::history::redo_step),
    ("merge_copy", super::merge_tool::merge_copy),
    ("source_reimport", super::merge_tool::source_reimport),
    ("load_requirements", load_requirements),
    ("create_drawing_set", super::dset_tool::create_drawing_set),
    ("place_viewport", super::sheet_tools::place_viewport),
    ("dimension_view", super::sheet_tools::dimension_view),
    ("edit_sheets", super::sheet_edit::edit_sheets),
    ("write_documents", super::doc_tool::write_documents),
    ("stamp_template", super::dset_tool::stamp_template),
    ("deliver_project", super::deliver_tool::deliver_project),
];

/// The reason is cut to its cap and loses control characters, newlines included.
pub fn why_of(a: &J) -> String {
    fmt::clip(a["why"].as_str().unwrap_or_default().trim(), ddc_ai::catalog::MAX_WHY_CHARS)
}

pub fn title_of(a: &J) -> String {
    fmt::text(a["title"].as_str().unwrap_or_default())
}

/// A target argument. The selection is frozen now: the person may click elsewhere before a replay.
/// An empty filter matches every element: the whole model is taken only by `{"all": true}`.
pub fn target_of(c: &Core, a: &J) -> Result<Targets, String> {
    if let Some(f) = a["filter"].as_str() {
        if f.trim().is_empty() {
            let n = super::rows::rows(&c.ed).len();
            return Err(format!(
                "the filter is empty: it would take every element of the model ({n}). Give a filter \
                 such as category=wall and level=\"Level 1\", or the target {{\"all\": true}} to take all {n} on purpose"
            ));
        }
        if let Ok(q) = crate::query::parse(f) {
            crate::query::unknown_names(&q.expr, &crate::query::Env::tool(&c.ed))?;
        }
        return Ok(Targets::Filter(f.to_string()));
    }
    match a.get("all") {
        Some(J::Bool(true)) => return Ok(Targets::Filter(String::new())),
        Some(_) => return Err("all must be true: it takes every element of the model; name fewer with filter, set or refs".into()),
        None => {}
    }
    if let Some(s) = a["set"].as_str() {
        return parse_set(s)
            .map(Targets::Set)
            .ok_or_else(|| format!("bad set: {}; give the set name a result returned, such as s3", fmt::text(s)));
    }
    if let Some(list) = a["refs"].as_array() {
        let mut out = Vec::with_capacity(list.len());
        for r in list {
            let s = r.as_str().ok_or("refs must be text")?;
            out.extend(ElRef::parse_many(s).map_err(|e| e.0)?);
        }
        return Ok(Targets::Refs(out));
    }
    if a["selection"].as_bool() == Some(true) {
        let refs: Vec<ElRef> = c
            .selection_keys()
            .iter()
            .map(|k| ElRef {
                cat: k.cat.to_string(),
                id: plan::IdOrNew::Id(k.id),
            })
            .collect();
        if refs.is_empty() {
            return Err("nothing is selected".to_string());
        }
        return Ok(Targets::Refs(refs));
    }
    Err("target needs one of filter, set, refs, selection, all".to_string())
}

/// Category words of the project parameter tables.
pub fn param_cat_word(cat: &str) -> String {
    match cat {
        "floor" => "slab",
        "column" => "col",
        "curtain" => "curtain_wall",
        "mep" => "mep_run",
        other => other,
    }
    .to_string()
}

fn lit(v: &J) -> String {
    match v {
        J::String(s) => fmt::visible(s),
        J::Bool(b) => if *b { "1" } else { "0" }.to_string(),
        J::Null => String::new(),
        other => other.to_string(),
    }
}

/// A name that is not there was matched in lower case: the refusal keeps the caller's spelling,
/// which is what the parameter would be called once it is made.
fn respelled<'a>(mut e: String, names: impl Iterator<Item = &'a String>) -> String {
    if !e.contains("has no field or parameter") {
        return e;
    }
    for name in names {
        let (was, is) = (fmt::text(&query::canon(name)), fmt::text(name));
        for pattern in ["parameter {} (", r#""name":"{}""#, r#""Add {}""#] {
            e = e.replace(&pattern.replace("{}", &was), &pattern.replace("{}", &is));
        }
    }
    e
}

fn assign_of(
    c: &Core,
    defs: &[ddc_model::ParamDef],
    key: &str,
    v: &J,
) -> Result<query::Assign, String> {
    if let Some(d) = plan::find_param(defs, key) {
        let relative = match v {
            J::String(s) if rel_value::numeric(d.spec.ptype) => rel_value::parse(&fmt::visible(s)),
            _ => None,
        };
        return Ok(query::Assign {
            key: d.spec.name.clone(),
            val: relative.unwrap_or_else(|| query::Val::Lit(lit(v))),
        });
    }
    let k = query::canon(key);
    let val = match v {
        // a length takes metres as a JSON number; a text value stays in project units
        J::Number(n) if query::bare_in_units(&k) => {
            query::Val::Metres(n.as_f64().ok_or_else(|| format!("bad number for {}: {}; give a finite number of metres", fmt::text(key), n))?)
        }
        J::String(s) => {
            // only a note's text is multi-line
            let s = if k == "text" { fmt::visible_lines(s) } else { fmt::visible(s) };
            let shorthand = || query::bare_in_units(&k).then(|| rel_value::parse(&s));
            query::rel(&k, &s)
                .or_else(|| shorthand().flatten())
                .unwrap_or(query::Val::Lit(s))
        }
        other => query::Val::Lit(lit(other)),
    };
    Ok(query::Assign { key: k, val })
}

/// Family lengths of the components a set reaches. A JSON number for one is metres, as for
/// every other length, whatever the parameter is called; the answer says each value with its unit.
fn family_lengths(
    c: &Core,
    target: &Targets,
    defs: &[ddc_model::ParamDef],
    set_arg: &serde_json::Map<String, J>,
    set: &mut [query::Assign],
) -> serde_json::Map<String, J> {
    let m = &c.ed.model;
    let mut fids: Vec<i64> = vec![];
    // refs name their components; a filter, a set or a component still in the plan may be any
    let mut any = !matches!(target, Targets::Refs(_));
    if let Targets::Refs(list) = target {
        for r in list.iter().filter(|r| r.cat == "comp") {
            match r.id {
                plan::IdOrNew::Id(id) => fids.extend(crate::fam_params_ui::family_of(m, id)),
                plan::IdOrNew::New(_) => any = true,
            }
        }
    }
    if any {
        fids = m.families().map(|f| f.into_iter().map(|f| f.0).collect()).unwrap_or_default();
    }
    let families: Vec<_> = fids.iter().filter_map(|id| m.family(*id).ok()).collect();
    let mut said = serde_json::Map::new();
    for ((key, v), a) in set_arg.iter().zip(set.iter_mut()) {
        if plan::find_param(defs, key).is_some() {
            continue;
        }
        let name = a.key.trim().to_lowercase();
        let kinds: Vec<bool> = families
            .iter()
            .filter_map(|f| {
                let p = f.params.iter().find(|p| p.name.to_lowercase() == name || f.label(&p.name).to_lowercase() == name);
                p.or_else(|| f.params.iter().find(|p| query::canon(&p.name) == name))
                    .map(|p| p.kind == ddc_geom::component::Kind::Length)
            })
            .collect();
        // a name that is a length in one family and a count in another is left as written
        if kinds.is_empty() || !kinds.iter().all(|k| *k) {
            continue;
        }
        if let (J::Number(n), query::Val::Lit(_)) = (v, &a.val) {
            if let Some(x) = n.as_f64() {
                a.val = query::Val::Metres(x);
            }
        }
        let metres = match &a.val {
            query::Val::Metres(x) => Some(x.to_string()),
            query::Val::Lit(t) => query::tool_metres("width", t, c.ed.tool.units),
            _ => None,
        };
        if let Some(x) = metres {
            said.insert(fmt::text(key), J::from(format!("{x} m")));
        }
    }
    said
}

/// Elements whose old value is read for the answer.
const SEEN: usize = 500;

/// One length of a `set` call before it is written: what the text was read as and the old values.
struct Read {
    key: String,
    /// As written, when it is text that names no unit.
    bare: Option<String>,
    sign: &'static str,
    metres: f64,
    /// Smallest and largest old value in metres.
    was: Option<(f64, f64)>,
}

fn target_keys(c: &Core, target: &Targets) -> Vec<(&'static str, i64)> {
    let of = |keys: &[Key]| keys.iter().map(|k| (k.table(), k.id)).collect();
    match target {
        Targets::Refs(list) => list
            .iter()
            .filter_map(|r| {
                let id = match r.id {
                    plan::IdOrNew::Id(n) => Some(n),
                    plan::IdOrNew::New(s) => c.plan.slots.get(&s).copied(),
                };
                Some((super::sets::table_of(&r.cat), id?))
            })
            .collect(),
        Targets::Filter(f) => plan::filter_keys(&c.ed, f).map(|k| of(&k)).unwrap_or_default(),
        Targets::Set(n) => c.sets.get(*n).map(|s| of(&s.keys)).unwrap_or_default(),
        Targets::Selection => vec![],
    }
}

fn lengths_read(
    c: &Core,
    target: &Targets,
    defs: &[ddc_model::ParamDef],
    set_arg: &serde_json::Map<String, J>,
    set: &[query::Assign],
) -> Vec<Read> {
    let m = &c.ed.model;
    let keys = target_keys(c, target);
    let mut out = vec![];
    for ((key, v), a) in set_arg.iter().zip(set) {
        let def = plan::find_param(defs, key);
        if def.is_some_and(|d| d.spec.ptype != ddc_model::ParamType::Length) {
            continue;
        }
        let (sign, text) = match &a.val {
            query::Val::Metres(x) => ("", x.to_string()),
            query::Val::Lit(t) => ("", t.clone()),
            query::Val::Rel(op @ ('+' | '-'), by) => (if *op == '+' { "+" } else { "-" }, by.clone()),
            _ => continue,
        };
        // the rule of the write itself: a project parameter reads a bare number as metres, a change of it as width does
        let rule = match def {
            Some(_) if sign.is_empty() => "parameter",
            Some(_) => "width",
            None => a.key.as_str(),
        };
        let metres = match &a.val {
            query::Val::Metres(x) => Some(*x),
            _ => query::tool_metres(rule, &text, c.ed.tool.units).and_then(|x| x.parse().ok()),
        };
        let Some(metres) = metres else {
            continue;
        };
        let mut was: Option<(f64, f64)> = None;
        for (table, id) in keys.iter().take(SEEN) {
            let old = match def {
                Some(d) => m.param_value_of(d, table, *id).ok().flatten().and_then(|p| p.as_f64()),
                None => crate::elem::api::own_value(m, table, *id, &a.key)
                    .filter(|r| r.kind == "length")
                    .and_then(|r| r.value?.parse().ok()),
            };
            if let Some(x) = old {
                was = Some(was.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))));
            }
        }
        if def.is_none() && was.is_none() && !query::is_length(&a.key) {
            continue;
        }
        let bare = v.as_str().filter(|s| ddc_model::parse_invariant(s.trim()).is_some()).map(fmt::visible);
        out.push(Read { key: fmt::text(key), bare, sign, metres, was });
    }
    out
}

/// `lengths` and `warnings` of the answer: each written length with its unit and the old value.
fn say_lengths(reads: Vec<Read>, said: &mut serde_json::Map<String, J>) -> Vec<J> {
    let m = |x: f64| format!("{}", (x * 1e6).round() / 1e6);
    let mut warnings = vec![];
    for r in reads {
        let was = match r.was {
            Some((lo, hi)) if m(lo) != m(hi) => format!(", was {} to {} m", m(lo), m(hi)),
            Some((lo, _)) => format!(", was {} m", m(lo)),
            None => String::new(),
        };
        let off = r.was.is_some_and(|(lo, hi)| {
            let (new, lo, hi) = (r.metres.abs(), lo.abs(), hi.abs());
            new > 0.0 && ((hi > 0.0 && new > hi * 100.0) || new * 100.0 < lo)
        });
        if let Some(s) = r.bare.filter(|_| off && r.sign.is_empty()) {
            warnings.push(J::from(format!(
                "{}: \"{s}\" was read as {} m{was}; for metres write \"{s} m\"",
                r.key,
                m(r.metres)
            )));
        }
        said.insert(r.key, J::from(format!("{}{} m{was}", r.sign, m(r.metres))));
    }
    warnings
}

/// The tool result of a plan item.
pub(super) struct Added {
    pub(super) id: u32,
    pub(super) created: Vec<String>,
    pub(super) counts: (usize, usize, usize),
    /// Elements the item left out, "door:7: reason".
    skipped: Vec<String>,
}

/// `cat:n1`, `cat:n2`, `cat:n3` become `cat:n1..n3`: three or more neighbours of one
/// category cost one short entry instead of one each. Every other entry is kept as it is.
pub(super) fn abbreviate_refs(refs: &[String]) -> Vec<String> {
    let split = |r: &str| -> Option<(String, u32)> {
        let (cat, n) = r.split_once(":n")?;
        Some((cat.to_string(), n.parse().ok()?))
    };
    let mut out = Vec::with_capacity(refs.len());
    let mut i = 0;
    while i < refs.len() {
        let mut j = i;
        if let Some((cat, first)) = split(&refs[i]) {
            while j + 1 < refs.len()
                && split(&refs[j + 1]) == Some((cat.clone(), first + (j + 1 - i) as u32))
            {
                j += 1;
            }
            if j - i >= 2 {
                out.push(format!("{cat}:n{first}..n{}", first + (j - i) as u32));
                i = j + 1;
                continue;
            }
        }
        out.push(refs[i].clone());
        i += 1;
    }
    out
}

/// A write that changed up to this many elements names them, neighbours that followed included.
const MAX_NAMED_CHANGED: usize = ddc_ai::limits::CHANGE_NAMED.us();

pub(super) fn reply(c: &Core, a: &Added) -> Done {
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(a.id));
    o.put(
        "changes",
        &json!({"created": a.counts.0, "changed": a.counts.1, "deleted": a.counts.2}),
    );
    let name = |k: &ddc_model::ElKey| match k.0.as_str() {
        "opening" => format!("{}:{}", c.ed.model.opening_kind(k.1).unwrap_or_else(|_| k.0.clone()), k.1),
        t => format!("{}:{}", super::modify_plan::cat_of_table(t), k.1),
    };
    if (1..=MAX_NAMED_CHANGED).contains(&c.last_changed.len()) {
        o.put("changed_refs", &c.last_changed.iter().map(&name).collect::<J>());
    }
    // levels are not elements: their own count, so "created 0" is never the whole answer
    let levels = a.created.iter().filter(|r| r.starts_with("level:")).count();
    if levels > 0 {
        o.put("levels_created", &json!(levels));
        let s = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
        o.put("summary", &json!(format!("created {}, {}", s(a.counts.0, "element"), s(levels, "level"))));
    }
    o.put("created", &J::from(abbreviate_refs(&a.created)));
    // only what was made: followers that changed stand on other levels
    let made: Vec<String> = a
        .created
        .iter()
        .filter_map(|r| {
            let (cat, n) = r.split_once(":n")?;
            Some(format!("{cat}:{}", c.plan.slots.get(&n.parse().ok()?)?))
        })
        .collect();
    // what was made is not in `last_changed`: its tables come from the refs
    let keys: Vec<ddc_model::ElKey> = made
        .iter()
        .filter_map(|r| {
            let (cat, id) = r.split_once(':')?;
            let table = match cat {
                "floor" => "slab",
                "column" => "col",
                "curtain" => "curtain_wall",
                "mep" => "mep_run",
                "imported" => "mesh",
                "door" | "window" => "opening",
                t => t,
            };
            Some((table.to_string(), id.parse().ok()?))
        })
        .collect();
    let on = super::sanity::levels_of(&c.ed.model, &keys);
    if !on.is_empty() {
        o.put("on_level", &J::from(on));
    }
    let found = c.family_rule_findings();
    if !found.is_empty() {
        let cat = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        let said: Vec<J> = found.iter().take(5).map(|f| json!(super::ui::logic::finding_text(&cat, f))).collect();
        o.put("family_rules", &J::from(said));
    }
    if !a.skipped.is_empty() {
        o.put("skipped", &J::from(a.skipped.clone()));
    }
    let open = super::rel_value::torn_answer(&c.ed.model, &c.plan.torn);
    if !open.is_empty() {
        o.put("not_connected", &J::from(open));
    }
    o.finish().into()
}

/// `update_elements` on a type ref: only its new name, as the type catalog renames it.
fn rename_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Option<Done>, String> {
    use ddc_model::TypeKind;
    let Some(list) = a["target"]["refs"].as_array() else {
        return Ok(None);
    };
    let type_of = |r: &J| -> Option<(TypeKind, i64)> {
        let (cat, id) = r.as_str()?.trim().split_once(':')?;
        let k = match cat {
            "wall_type" => TypeKind::Wall,
            "slab_type" => TypeKind::Slab,
            "member_type" => TypeKind::Member,
            "comp_type" => TypeKind::Comp,
            _ => return None,
        };
        Some((k, id.trim().parse().ok()?))
    };
    let types: Vec<(TypeKind, i64)> = list.iter().filter_map(type_of).collect();
    if types.is_empty() {
        return Ok(None);
    }
    let set = a["set"].as_object().ok_or("set must be an object")?;
    let name = match set.get("name") {
        Some(J::String(n)) if types.len() == 1 && list.len() == 1 && set.len() == 1 => n,
        _ => return Err("a type takes only a new name here: one type ref and set {\"name\": \"...\"}; its layers: edit_wall_type; another type for elements: replace_type".into()),
    };
    let name = text_field(&json!({ "name": name }), "name")?.trim().to_string();
    if name.is_empty() {
        return Err("set.name: a type needs a name".into());
    }
    let (kind, id) = types[0];
    let t = ddc_model::TypeRef::new(kind, id);
    if c.ed.model.type_info(t).map_err(|e| e.to_string())?.is_none() {
        return Err(format!("no such type: {}:{id}", kind.table()));
    }
    let act = super::modify_plan::ToolAct::RenameType { kind, id, name };
    super::modify_cmds::add_op(c, a, cx, PlanOp::Tool(act)).map(Some)
}

/// `update_elements` on one level ref setting its name or elevation: the `edit_level` call.
fn level_update(a: &J) -> Option<J> {
    let refs = a["target"]["refs"].as_array()?;
    let [r] = &refs[..] else { return None };
    let r = r.as_str()?.trim();
    r.strip_prefix("level:")?;
    let set = a["set"].as_object()?;
    if set.is_empty() || !set.keys().all(|k| k == "name" || k == "elevation") {
        return None;
    }
    let mut out = json!({"level": r, "title": a["title"].as_str().unwrap_or("Edit level"), "why": a["why"]});
    for (k, v) in set {
        out[k.as_str()] = v.clone();
    }
    Some(out)
}

fn update_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if let Some(done) = rename_type(c, a, cx)? {
        return Ok(done);
    }
    if let Some(args) = level_update(a) {
        return super::modify_cmds::edit_level(c, &args, cx);
    }
    if let Some(done) = super::draft_cmds::style_update(c, a, cx) {
        return done;
    }
    let target = target_of(c, &a["target"])?;
    let set_arg = a["set"].as_object().ok_or("set must be an object")?;
    if set_arg.is_empty() {
        return Err("set is empty".to_string());
    }
    let defs = c.ed.model.params().map_err(|e| e.to_string())?;
    let mut set = Vec::with_capacity(set_arg.len());
    for (k, v) in set_arg {
        if let (true, Some(t)) = (matches!(query::canon(k).as_str(), "walls" | "join"), v.as_str()) {
            if let Some(why) = c.plan.wrong_slot(t) {
                return Err(format!("{}: {why}", fmt::text(k)));
            }
        }
        set.push(assign_of(c, &defs, k, v)?);
    }
    // elements named one by one are read back; a filter may stop matching once it is applied
    let named: Vec<ElRef> = match &target {
        Targets::Refs(l) => l.clone(),
        _ => vec![],
    };
    let mut lengths = family_lengths(c, &target, &defs, set_arg, &mut set);
    let reads = lengths_read(c, &target, &defs, set_arg, &set);
    let own: serde_json::Map<String, J> = set_arg
        .iter()
        .filter(|(k, _)| plan::find_param(&defs, k).is_none())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let added = c
        .add_item(title_of(a), why_of(a), PlanOp::Assign { target, set }, cx.actor)
        .map_err(|e| respelled(e, set_arg.keys()))?;
    let mut out = added_of(added, vec![]);
    let left: Vec<i64> = c.plan.skips.get(&out.id).map(|l| l.iter().map(|s| s.id).collect()).unwrap_or_default();
    let elems: Vec<(String, i64)> = named
        .into_iter()
        .filter_map(|r| {
            let id = match r.id {
                plan::IdOrNew::Id(n) => n,
                plan::IdOrNew::New(s) => *c.plan.slots.get(&s)?,
            };
            (!left.contains(&id)).then_some((r.cat, id))
        })
        .collect();
    out.skipped = c
        .plan
        .skips
        .get(&out.id)
        .map(|l| l.iter().map(|s| format!("{}:{}: {}", s.cat, s.id, fmt::text(&s.why))).collect())
        .unwrap_or_default();
    let mut done = reply(c, &out);
    if let Some(r) = super::achieved::check_set(&c.ed.model, &elems, &own, ask(c)) {
        done.reply.text = super::achieved::flag(&done.reply.text, &r);
    }
    let warnings = say_lengths(reads, &mut lengths);
    if let Some(body) = done.reply.text.strip_suffix('}').filter(|_| !lengths.is_empty()) {
        let warned = if warnings.is_empty() { String::new() } else { format!(",\"warnings\":{}", J::Array(warnings)) };
        done.reply.text = format!("{body},\"lengths\":{}{warned}}}", J::Object(lengths));
    }
    Ok(done)
}

fn replace_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let target = target_of(c, &a["target"])?;
    let to = a["to"].as_str().ok_or("to must be a type reference")?;
    let to = if to.contains(':') { ElRef::parse(to).map_err(|e| e.0)? } else { type_named(c, to)? };
    plan::type_table(&to.cat).map_err(|e| e.0)?;
    let added = c.add_item(title_of(a), why_of(a), PlanOp::ReplaceType { target, to }, cx.actor)?;
    Ok(reply(c, &added_of(added, vec![])))
}

/// A type given by its name alone, looked for in every type table; a name used twice is refused.
fn type_named(c: &Core, name: &str) -> Result<ElRef, String> {
    let want = ddc_ai::names::key(name);
    let mut hits: Vec<ElRef> = vec![];
    let mut all: Vec<String> = vec![];
    for table in ["wall_type", "slab_type", "member_type", "comp_type"] {
        if let Some(r) = super::create_more::planned_type(c, table, &want) {
            hits.push(r);
        }
        let found = rows::sql_rows(&c.ed.model, &format!("SELECT id, name FROM {table}"), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        });
        for (id, n) in found {
            if ddc_ai::names::key(&n) == want {
                hits.push(ElRef { cat: table.to_string(), id: plan::IdOrNew::Id(id) });
            }
            all.push(format!("{table}:{id} {}", fmt::text(&n)));
        }
    }
    let bad = |why: String| CmdError::wire(ErrorCode::InvalidArgs, why);
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => {
            all.truncate(12);
            Err(bad(format!(
                "no type named {}: give a reference such as wall_type:3 (list_types shows them); some: {}",
                fmt::text(name),
                all.join(", ")
            )))
        }
        _ => {
            let refs: Vec<String> = hits.iter().map(|h| format!("{}:{}", h.cat, match h.id {
                plan::IdOrNew::Id(i) => i.to_string(),
                plan::IdOrNew::New(n) => format!("n{n}"),
            })).collect();
            Err(bad(format!("the name {} is used by several types: give one of {}", fmt::text(name), refs.join(", "))))
        }
    }
}

/// Several items of one call told as one: the first item's number, everything they made.
pub(super) fn merged(all: Vec<Added>) -> Option<Added> {
    let mut it = all.into_iter();
    let mut a = it.next()?;
    for b in it {
        a.created.extend(b.created);
        a.counts = (a.counts.0 + b.counts.0, a.counts.1 + b.counts.1, a.counts.2 + b.counts.2);
        a.skipped.extend(b.skipped);
    }
    Some(a)
}

pub(super) fn added_of(r: (u32, (usize, usize, usize)), created: Vec<String>) -> Added {
    Added {
        id: r.0,
        created,
        counts: r.1,
        skipped: vec![],
    }
}

/// Names what the item left out, so that the caller does not take it for changed.
pub(super) fn note_skips(c: &Core, out: &mut Added) {
    const SHOWN: usize = 20;
    let Some(l) = c.plan.skips.get(&out.id) else { return };
    out.skipped = l.iter().take(SHOWN).map(|s| format!("{}:{}: {}", s.cat, s.id, fmt::text(&s.why))).collect();
    if l.len() > SHOWN {
        out.skipped.push(format!("and {} more", l.len() - SHOWN));
    }
}

/// The item's own word about standing plumb on a roof; `None` leaves it to the family.
pub(super) fn plumb_of(o: &J) -> Result<Option<bool>, String> {
    match &o["plumb"] {
        J::Null => Ok(None),
        J::Bool(b) => Ok(Some(*b)),
        _ => Err("plumb must be true or false".into()),
    }
}

pub(super) fn f(o: &J, k: &str, default: f64) -> Result<f64, String> {
    match &o[k] {
        J::Null => Ok(default),
        v => v
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("{k} must be a number")),
    }
}

/// A size of zero or less would reach the model as a broken element.
pub(super) fn pos(o: &J, k: &str, default: f64) -> Result<f64, String> {
    let x = f(o, k, default)?;
    if x > 0.0 {
        Ok(x)
    } else {
        Err(format!("{k} must be above zero"))
    }
}

fn pos2(o: &J, k: &str, default: (f64, f64)) -> Result<(f64, f64), String> {
    if o[k].is_null() {
        return Ok(default);
    }
    let p = p2(&o[k], k)?;
    if p.0 > 0.0 && p.1 > 0.0 {
        Ok(p)
    } else {
        Err(format!("{k} must be above zero"))
    }
}

fn need(o: &J, k: &str) -> Result<f64, String> {
    o[k].as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{k} must be a number"))
}

/// `along`, the distance from the wall start to the nearer jamb, or from `centre`, the same to
/// the middle of the opening.
fn along_of(o: &J, width: f64) -> Result<f64, String> {
    let centre = if o["centre"].is_null() { "center" } else { "centre" };
    match (o["along"].is_null(), o[centre].is_null()) {
        (_, true) => need(o, "along"),
        (true, false) => Ok(need(o, centre)? - width / 2.0),
        (false, false) => Err("give along (to the nearer jamb) or centre (to the middle), not both".to_string()),
    }
}

pub(super) fn p2(v: &J, what: &str) -> Result<(f64, f64), String> {
    let a = v
        .as_array()
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| format!("{what} must be [x,y]"))?;
    match (a[0].as_f64(), a[1].as_f64()) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Ok((x, y)),
        _ => Err(format!("{what} must be numbers")),
    }
}

pub(super) fn p3(v: &J, what: &str) -> Result<(f64, f64, f64), String> {
    let (x, y) = p2(v, what)?;
    let z = match v.get(2) {
        None => 0.0,
        Some(z) => z
            .as_f64()
            .filter(|z| z.is_finite())
            .ok_or_else(|| format!("{what} must be numbers"))?,
    };
    Ok((x, y, z))
}

pub(super) fn ring(v: &J, what: &str) -> Result<Vec<(f64, f64)>, String> {
    let a = v
        .as_array()
        .ok_or_else(|| format!("{what} must be a list of points"))?;
    a.iter().map(|x| p2(x, what)).collect()
}

pub(super) fn rings(v: &J) -> Result<Vec<Vec<(f64, f64)>>, String> {
    match v {
        J::Null => Ok(vec![]),
        J::Array(a) => a.iter().map(|r| ring(r, "holes")).collect(),
        _ => Err("holes must be a list of rings".to_string()),
    }
}

pub(super) fn level_of(c: &Core, o: &J, k: &str, default: i64) -> Result<i64, String> {
    let id = match &o[k] {
        J::Null => return Ok(default),
        J::String(s) => return super::create_more::level_named(c, s),
        v => v
            .as_i64()
            .ok_or_else(|| format!("{k} must be a level id or name"))?,
    };
    if super::create_more::level_known(c, id) {
        Ok(id)
    } else {
        Err(CmdError::wire(ErrorCode::NotFound, format!("no level {id}: see list_levels")))
    }
}

/// The nearest level at least a storey above `level`.
fn level_above(c: &Core, level: i64) -> Option<i64> {
    let list = c.ed.model.level_list().ok()?;
    let z0 = list.iter().find(|l| l.0 == level)?.2;
    list.iter()
        .filter(|l| l.2 >= z0 + super::member_fit::STOREY_MIN)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|l| l.0)
}

/// Height of a column item: top_level (else its own level) and offsets.
fn column_height(c: &Core, o: &J, level: i64, dl: i64) -> Result<f64, String> {
    let own = o["top_level"].is_null();
    let top = if own { level } else { level_of(c, o, "top_level", dl)? };
    let offs = f(o, "top_offset", if own { STOREY } else { 0.0 })? - f(o, "base_offset", 0.0)?;
    let list = c.ed.model.level_list().map_err(|e| e.to_string())?;
    let z = |id: i64| list.iter().find(|l| l.0 == id).map(|l| l.2);
    // a level still missing from the copy has no height to compare
    Ok(match (z(level), z(top)) {
        (Some(a), Some(b)) => b - a + offs,
        _ => f64::INFINITY,
    })
}

/// A type by reference, or by name in the expected table; `None` takes the first type.
pub(super) fn type_ref(c: &Core, o: &J, table: &str) -> Result<Option<ElRef>, String> {
    let Some(s) = o["type"].as_str() else {
        return Ok(None);
    };
    if s.contains(':') {
        return ElRef::parse(s).map(Some).map_err(|e| e.0);
    }
    let want = ddc_ai::names::key(s);
    if let Some(r) = super::create_more::planned_type(c, table, &want) {
        return Ok(Some(r));
    }
    let all = rows::sql_rows(&c.ed.model, &format!("SELECT id, name FROM {table}"), |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    });
    let mut hits: Vec<i64> = all.into_iter().filter(|t| ddc_ai::names::key(&t.1) == want).map(|t| t.0).collect();
    // family types are unique per family only: a name two families share is not guessed
    if hits.len() > 1 {
        let refs: Vec<String> = hits.iter().map(|i| format!("{table}:{i}")).collect();
        return Err(format!("the name {} is used by several types: give one of {}", fmt::text(s), refs.join(", ")));
    }
    let hit = hits.pop().ok_or_else(|| format!("no {table} named {}", fmt::text(s)))?;
    Ok(Some(ElRef {
        cat: table.to_string(),
        id: plan::IdOrNew::Id(hit),
    }))
}

/// A text the model stores: too long is refused, never stored with a cut mark.
pub(super) fn text_field(o: &J, k: &str) -> Result<String, String> {
    let s = fmt::visible(o[k].as_str().unwrap_or_default());
    let n = s.chars().count();
    if n > fmt::TEXT_MAX {
        return Err(format!("{k}: {n} characters, at most {} are kept; give a shorter text", fmt::TEXT_MAX));
    }
    Ok(s)
}

/// The stair shape an item asks for: `shape` names the kind, the numbers sit beside it.
fn stair_shape(o: &J) -> Result<ddc_model::StairShape, String> {
    let left = o["left"].as_bool().unwrap_or(true);
    let first = if o["first"].is_null() {
        None
    } else {
        Some(o["first"].as_u64().ok_or("first is a count of risers")? as usize)
    };
    Ok(match o["shape"].as_str().ok_or("shape must be text")? {
        "straight" => ddc_model::StairShape::Straight,
        "l" => ddc_model::StairShape::L { left, first },
        "u" => ddc_model::StairShape::U { left, first, gap: f(o, "gap", 0.0)? },
        "spiral" => {
            let num = |k: &str| o[k].as_f64().ok_or_else(|| format!("a spiral stair needs {k}"));
            ddc_model::StairShape::Spiral { radius: num("radius")?, core: num("core")?, turn: num("turn")?.to_radians() }
        }
        other => return Err(format!("shape {other} is straight, l, u or spiral")),
    })
}

/// The item fields [`new_elem`] reads per category; `None` for the kinds it hands on.
pub(super) fn item_fields(cat: &str) -> Option<&'static [&'static str]> {
    Some(match cat {
        "wall" => &["a", "b", "base_offset", "height", "wall_type", "bulge"],
        "door" | "window" => &["wall", "along", "centre", "center", "width", "height", "sill", "hinge", "opens_into"],
        "floor" => &["slab_type", "offset", "outer", "holes"],
        "room" => &["point", "name", "number", "height", "kind"],
        "column" => &["at", "member_type", "top_level", "base_offset", "top_offset", "rotation", "structural", "top_at"],
        "beam" => &["a", "b", "member_type", "zjust"],
        "comp" => &["comp_type", "family", "values", "at", "rotation", "host", "scale", "min_clear", "plumb"],
        "ceiling" => &["slab_type", "height", "outer", "holes"],
        "roof" => &["slab_type", "ring", "slope", "overhang", "offset", "vault"],
        "stair" => &[
            "origin", "angle", "top_level", "shape", "top_offset", "width", "max_riser", "landing", "left", "first", "gap", "radius",
            "core", "turn",
        ],
        "mep" => &["points", "domain", "system", "dn", "material", "diameter", "width", "height", "insulation", "slope"],
        "curtain" => &["a", "b", "name", "base_offset", "height", "spacing", "mullion", "spandrel", "bulge"],
        _ => return None,
    })
}

/// A field no code reads would vanish without a word: it is refused with the nearest name.
fn refuse_unknown_fields(cat: &str, o: &J) -> Result<(), String> {
    let (Some(known), Some(m)) = (item_fields(cat), o.as_object()) else {
        return Ok(());
    };
    let mut all: Vec<&str> = known.to_vec();
    all.extend(["level", "type"]);
    if let Some(k) = m.keys().find(|k| !all.contains(&k.as_str())) {
        let near = match ddc_ai::schema::closest_name(k, &all) {
            _ if super::tools_read::is_edit_field(cat, k) => {
                format!("{k} is set after creation: update_elements {{\"title\": \"Set {k}\", \"target\": {{\"refs\": [\"{cat}:ID\"]}}, \"set\": {{\"{k}\": value}}}}; ")
            }
            Some(n) => format!("did you mean {n}? "),
            None => String::new(),
        };
        return Err(format!(
            "unknown field {} for a {cat}: {near}{cat} takes {} (describe_category {cat})",
            fmt::clip(k, 40),
            all.join(", ")
        ));
    }
    Ok(())
}

/// A wall without a height reaches the level above its own (where the model binds its top),
/// else the default storey height.
fn wall_height(c: &Core, level: i64, base_offset: f64) -> f64 {
    let list = c.ed.model.level_list().unwrap_or_default();
    let Some(z) = list.iter().find(|l| l.0 == level).map(|l| l.2) else {
        return STOREY;
    };
    let up = list.iter().map(|l| l.2).filter(|&e| e > z + 1e-6).fold(f64::INFINITY, f64::min);
    let h = up - z - base_offset;
    if h.is_finite() && h > 0.01 { h } else { STOREY }
}

/// The library type a door or window item names, as the opening row keeps it.
fn lib_type(cat: &str, o: &J) -> Result<Option<ddc_model::DoorWindowTypeSpec>, String> {
    let (true, Some(name)) = (matches!(cat, "door" | "window"), o["type"].as_str()) else {
        return Ok(None);
    };
    let t = super::room_cmd::opening_type(cat, name)?;
    Ok(Some(ddc_model::DoorWindowTypeSpec {
        kind: cat.to_string(),
        name: t.name.to_string(),
        material: Some(t.material.to_string()),
        prefix: Some(t.prefix.to_string()),
    }))
}

fn new_elem(c: &Core, cat: &str, o: &J) -> Result<NewElem, String> {
    refuse_unknown_fields(cat, o)?;
    if matches!(cat, "wall" | "curtain") {
        if let (Ok(a), Ok(b)) = (p2(&o["a"], "a"), p2(&o["b"], "b")) {
            if (a.0 - b.0).hypot(a.1 - b.1) < 1e-6 {
                return Err(CmdError::wire(ErrorCode::InvalidArgs, format!("a and b are the same point [{}, {}]: a {cat} needs two different points", a.0, a.1)));
            }
        }
    }
    let dl = c.view.level;
    let level = level_of(c, o, "level", dl)?;
    Ok(match cat {
        "wall" => {
            let base_offset = f(o, "base_offset", 0.0)?;
            NewElem::Wall {
                level,
                a: p2(&o["a"], "a")?,
                b: p2(&o["b"], "b")?,
                base_offset,
                height: pos(o, "height", wall_height(c, level, base_offset))?,
                wtype: type_ref(c, o, "wall_type")?,
                bulge: f(o, "bulge", 0.0)?,
            }
        }
        "door" | "window" => {
            super::hand::Hand::of(o)?;
            // a library type gives the sizes the item leaves out
            let (w, h, sill) = match o["type"].as_str() {
                Some(t) => {
                    let t = super::room_cmd::opening_type(cat, t)?;
                    (t.width, t.height, t.sill)
                }
                None if cat == "door" => (0.9, 2.1, 0.0),
                None => (1.2, 1.4, 0.9),
            };
            NewElem::Opening {
                wall: ElRef::parse(o["wall"].as_str().ok_or("wall must be a reference")?)
                    .map_err(|e| e.0)?,
                along: along_of(o, pos(o, "width", w)?)?,
                width: pos(o, "width", w)?,
                height: pos(o, "height", h)?,
                sill: f(o, "sill", sill)?,
                kind: cat.to_string(),
            }
        }
        "floor" => NewElem::Slab {
            level,
            stype: type_ref(c, o, "slab_type")?,
            offset: f(o, "offset", 0.0)?,
            outer: ring(&o["outer"], "outer")?,
            holes: rings(&o["holes"])?,
        },
        "room" => NewElem::Room {
            level,
            name: text_field(o, "name")?,
            number: text_field(o, "number")?,
            point: p2(&o["point"], "point")?,
            height: pos(o, "height", STOREY)?,
            kind: super::gen_import::kind_arg(o, "kind")?,
        },
        "column" if column_height(c, o, level, dl)? < 1e-6 => {
            return Err("column: its top is not above its base; give a higher top_level, or leave it out and give top_offset as the height above the column's level (base_offset is the foot)".into())
        }
        "column" => {
            // a top level is the top itself; with neither top_level nor top_offset the column
            // reaches the level above, as the column tool does, else a storey height
            let (top_level, top_offset) = match (o["top_level"].is_null(), o["top_offset"].is_null()) {
                (false, _) => (Some(level_of(c, o, "top_level", dl)?), f(o, "top_offset", 0.0)?),
                (true, true) => match level_above(c, level) {
                    Some(up) => (Some(up), 0.0),
                    None => (None, STOREY),
                },
                (true, false) => (None, f(o, "top_offset", STOREY)?),
            };
            NewElem::Column {
                level,
                top_level,
                mtype: type_ref(c, o, "member_type")?,
                at: p2(&o["at"], "at")?,
                base_offset: f(o, "base_offset", 0.0)?,
                top_offset,
                // degrees, as for comps
                rotation: f(o, "rotation", 0.0)?.to_radians(),
                structural: o["structural"].as_bool().unwrap_or(true),
                top_at: if o["top_at"].is_null() { None } else { Some(p2(&o["top_at"], "top_at")?) },
            }
        }
        "beam" => NewElem::Beam {
            level,
            mtype: type_ref(c, o, "member_type")?,
            a: p3(&o["a"], "a")?,
            b: p3(&o["b"], "b")?,
            zjust: match o["zjust"].as_str() {
                Some(w) => Some(super::plan::just_of(w)?),
                None if o["zjust"].is_null() => None,
                None => return Err("zjust is bottom, center or top".into()),
            },
        },
        "comp" => {
            let ctype = super::fam_inst::comp_type(c, o)?;
            let values = super::fam_inst::instance_values(c, &ctype, o)?;
            let named = super::fam_inst::names_of(c, &ctype);
            NewElem::Comp {
                level,
                ctype,
                at: p3(&o["at"], "at")?,
                // degrees, as place, rotate_elements and elem_set take them
                rotation: f(o, "rotation", 0.0)?.to_radians(),
                host: match o["host"].as_str() {
                    Some(s) => Some(ElRef::parse(s).map_err(|e| e.0)?),
                    None => None,
                },
                scale: f(o, "scale", 1.0)?,
                min_clear: f(o, "min_clear", 0.0)?,
                plumb: plumb_of(o)?,
                values,
                named,
            }
        }
        "ceiling" => NewElem::Ceiling {
            level,
            stype: type_ref(c, o, "slab_type")?,
            height: pos(o, "height", STOREY - 0.3)?,
            outer: ring(&o["outer"], "outer")?,
            holes: rings(&o["holes"])?,
        },
        "roof" => {
            let stype = type_ref(c, o, "slab_type")?;
            let slope = match &o["slope"] {
                J::Null => None,
                // a zero slope is a flat roof
                v => Some(v.as_f64().filter(|x| (0.0..89.0).contains(x)).ok_or("slope must be degrees, 0 (flat) to below 89")?)
                    .filter(|s| *s > 0.0),
            };
            let on_walls = super::scene_cmd::roof_offset_default(&c.ed.model, level, &stype, slope);
            NewElem::Roof {
                level,
                stype,
                offset: f(o, "offset", on_walls)?,
                overhang: f(o, "overhang", 0.0)?,
                ring: ring(&o["ring"], "ring")?,
                slope,
                edges: vec![],
                vault: match &o["vault"] {
                    J::Null => None,
                    v => Some(super::lower::lift_vault(v)?),
                },
                eave: None,
            }
        }
        "stair" => {
            let top_level = level_of(c, o, "top_level", dl)?;
            let origin = p2(&o["origin"], "origin")?;
            let angle = f(o, "angle", 0.0)?.to_radians();
            let plain = ["shape", "width", "max_riser", "landing", "top_offset"].iter().all(|k| o[*k].is_null());
            if plain {
                NewElem::Stair { level, top_level, origin, angle }
            } else {
                let (width, max_riser, landing) = stair_sizes(&c.ed.model, (level, top_level, origin, angle), o)?;
                NewElem::GenStair {
                    level,
                    top_level,
                    top_offset: f(o, "top_offset", 0.0)?,
                    origin,
                    angle,
                    shape: if o["shape"].is_null() { ddc_model::StairShape::Straight } else { stair_shape(o)? },
                    width,
                    max_riser,
                    landing,
                }
            }
        }
        "mep" => {
            let pts = o["points"].as_array().ok_or("points must be a list")?;
            let domain = o["domain"].as_str().unwrap_or("pipe");
            let insulation = f(o, "insulation", 0.0)?;
            if !(insulation >= 0.0) {
                return Err("insulation must not be negative".into());
            }
            // the fall goes along the path, from its first point
            let slope = f(o, "slope", 0.0)?;
            let path = pts.iter().map(|x| p3(x, "points")).collect::<Result<Vec<_>, _>>()?;
            let points = crate::tools::mep::sloped(&path, slope);
            let section = match domain {
                "pipe" => None,
                "duct" | "tray" | "cable_tray" | "conduit" => {
                    let d = match domain {
                        "duct" => ddc_model::MepDomain::Duct,
                        "conduit" => ddc_model::MepDomain::Conduit,
                        _ => ddc_model::MepDomain::CableTray,
                    };
                    let round = d == ddc_model::MepDomain::Conduit || !o["diameter"].is_null();
                    let (w, h) = if round {
                        (f(o, "diameter", 0.0)?, 0.0)
                    } else {
                        (f(o, "width", 0.0)?, f(o, "height", 0.0)?)
                    };
                    if !(w > 0.0) || (!round && !(h > 0.0)) {
                        return Err(format!("{domain} needs diameter, or width and height"));
                    }
                    Some(plan::RunSection { domain: d, w, h })
                }
                other => return Err(format!("unknown domain {}", fmt::text(other))),
            };
            if section.is_some() {
                return Ok(NewElem::Pipe {
                    system: ElRef::parse(o["system"].as_str().ok_or("system must be a reference")?)
                        .map_err(|e| e.0)?,
                    level,
                    material: String::new(),
                    dn: 0,
                    points,
                    section,
                    insulation,
                });
            }
            NewElem::Pipe {
                system: ElRef::parse(
                    o["system"]
                        .as_str()
                        .ok_or("system must be a reference such as mep_system:1")?,
                )
                .map_err(|e| e.0)?,
                level,
                material: o["material"].as_str().unwrap_or("Steel").to_string(),
                dn: o["dn"]
                    .as_u64()
                    .and_then(|d| u32::try_from(d).ok())
                    .filter(|d| *d > 0)
                    .ok_or("dn must be a whole number above zero")?,
                points,
                section: None,
                insulation,
            }
        }
        "curtain" => NewElem::Curtain {
            level,
            name: text_field(o, "name")?,
            a: p2(&o["a"], "a")?,
            b: p2(&o["b"], "b")?,
            base_offset: f(o, "base_offset", 0.0)?,
            height: pos(o, "height", STOREY)?,
            spacing: pos2(o, "spacing", (1.5, 1.5))?,
            mullion: pos2(o, "mullion", (0.05, 0.15))?,
            spandrel: f(o, "spandrel", 0.0)?,
            bulge: f(o, "bulge", 0.0)?,
        },
        other => return super::create_more::new_elem(c, other, o, level),
    })
}

pub(super) fn create_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let word = a["cat"].as_str().ok_or("cat must be text")?;
    if word.trim() == super::mep_net_tools::WORD {
        return super::mep_net_tools::create(c, a, cx);
    }
    if let Ok(table) = plan::type_table(word) {
        return super::create_more::create_types(c, a, table, cx);
    }
    let mut a = a.clone();
    // what was borrowed is said by the session, on every path
    item_aliases(&mut a);
    super::arc_points::expand(&mut a)?;
    let word = a["cat"].as_str().ok_or("cat must be text")?.to_string();
    let word = word.as_str();
    if matches!(norm_cat(word), Some("floor" | "ceiling" | "roof")) {
        super::arc_points::straight_points_only(&a)?;
    }
    if let Some(table) = super::elem_create::kind(word) {
        return super::elem_create::create(c, &a, table, cx);
    }
    // a vault's arcs (the barrel tool's arc) are the roof's arcs field, set on the new roof
    let mut arcs = vec![];
    if norm_cat(word) == Some("roof") {
        for (i, it) in a["items"].as_array_mut().into_iter().flatten().enumerate() {
            if let Some(v) = it.get_mut("vault").and_then(J::as_object_mut).and_then(|v| v.remove("arcs")) {
                arcs.push((i as u32, v));
            }
        }
    }
    let a = &a;
    let before = super::hand::openings(&c.ed.model);
    let (slot0, added, placed, notes) = create_fitted(c, a, cx)?;
    let hung = give_hands(c, a, cx, norm_cat(word).unwrap_or(word), slot0, added.id)?;
    for (i, v) in arcs {
        let set = json!({"title": title_of(a), "ref": format!("roof:n{}", slot0 + i), "name": "arcs", "value": v.to_string()});
        super::elem_tools::elem_set(c, &set, cx).map_err(|e| format!("vault arcs: {e}"))?;
    }
    let n = placed["items"].as_array().map_or(0, Vec::len) as u32;
    let mut done = super::hand::report_new(&c.ed.model, &before, reply(c, &added));
    if let Some(item) = hung {
        let line = format!("item {item} sets the hinges and swings asked for; it goes with item {}", added.id);
        done.reply.text = super::modify_cmds::with_field(&done.reply.text, "hands_item", &line);
    }
    let done = super::field_check::warn(done, norm_cat(word).unwrap_or(word), a);
    let done = read_back(c, done, &placed, slot0..slot0 + n);
    let table = match norm_cat(word) {
        Some("stair") => "stair",
        Some("comp") => "comp",
        Some("beam") => {
            let made: Vec<(String, i64)> =
                (slot0..slot0 + n).filter_map(|s| c.plan.slots.get(&s).map(|id| (format!("beam:n{s}"), *id))).collect();
            let mut lines = notes;
            lines.extend(super::member_fit::loose_ends(&c.ed.model, &made));
            return Ok(with_warnings(done, &lines));
        }
        Some(cat @ ("door" | "window")) => {
            let made: Vec<(String, i64)> =
                (slot0..slot0 + n).filter_map(|s| c.plan.slots.get(&s).map(|id| (format!("{cat}:n{s}"), *id))).collect();
            let mut lines = notes;
            lines.extend(super::sanity::misfit_openings(&c.ed.model, &made));
            return Ok(with_warnings(done, &lines));
        }
        _ => return Ok(with_warnings(done, &notes)),
    };
    let made: Vec<(String, i64)> =
        (slot0..slot0 + n).filter_map(|s| c.plan.slots.get(&s).map(|id| (table.to_string(), *id))).collect();
    Ok(with_warnings(done, &placement_warnings(&c.ed.model, made)))
}

/// `hinge` and `opens_into` of door and window items, set on the new openings; words that do
/// not fit take the openings back.
fn give_hands(c: &mut Core, a: &J, cx: &CallCx<'_>, cat: &str, slot0: u32, created: u32) -> Result<Option<u32>, String> {
    if !matches!(cat, "door" | "window") {
        return Ok(None);
    }
    let mut asks = vec![];
    for (i, item) in a["items"].as_array().into_iter().flatten().enumerate() {
        if let Some(h) = super::hand::Hand::of(item)? {
            let one = super::plan::ElRef { cat: cat.into(), id: super::plan::IdOrNew::New(slot0 + i as u32) };
            asks.push((Targets::Refs(vec![one]), h));
        }
    }
    if asks.is_empty() {
        return Ok(None);
    }
    let op = PlanOp::Tool(super::modify_plan::ToolAct::Hand(asks));
    match c.add_item(title_of(a), why_of(a), op, cx.actor) {
        Ok(item) => Ok(Some(item.0)),
        Err(e) => {
            c.plan.items.retain(|i| i.id != created);
            c.plan.slot_owner.retain(|_, owner| *owner != created);
            c.replan().map_err(|e| e.to_string())?;
            Err(e)
        }
    }
}

/// Placement findings on new elements, one English line each: a stair running out of its
/// shaft, an element off the storey of its level.
pub(super) fn placement_warnings(m: &ddc_model::Model, made: Vec<(String, i64)>) -> Vec<String> {
    if made.is_empty() {
        return vec![];
    }
    let mm = |v: f64| (v * 1000.0).round();
    let walled: Vec<String> = made
        .iter()
        .filter(|(table, _)| table == "comp")
        // each check builds the body: a bulk placement is sampled
        .take(50)
        .filter_map(|(_, id)| Some((id, m.component_in_wall(*id).ok().flatten()?)))
        .take(5)
        .map(|(id, w)| {
            let mut said = vec![];
            if w.inside > 0.005 {
                said.push(format!("{} mm of its depth is inside the wall", mm(w.inside)));
            }
            if w.past > 0.005 {
                said.push(format!("it passes the end of the wall by {} mm", mm(w.past)));
            }
            format!(
                "comp:{id} on wall:{}: {}; `at` is [distance from the wall start, offset left of the centreline, height], \
                 and the faces of this wall are at offset {} and {} m",
                w.wall, said.join(", "), w.faces.0, w.faces.1
            )
        })
        .collect();
    let scope = ddc_model::checks::CheckScope::Elements(made);
    let rules = ["off_level", "stair_outside_shaft"];
    let found = ddc_model::checks::run_all(m, Some(&rules), &scope, 20).unwrap_or_default();
    let mut lines = super::critic_hook::task_lines(&found, &ddc_ui::Catalog::new(ddc_ui::Lang::En));
    lines.extend(walled);
    lines
}

/// Other names models give an item's field, taken when the real one is not there; says each once.
pub(super) fn item_aliases(a: &mut J) -> Vec<String> {
    let pairs: &[(&str, &str)] = match a["cat"].as_str().and_then(norm_cat) {
        Some("wall" | "beam" | "curtain" | "curtain_wall") => &[("start", "a"), ("end", "b")],
        Some("door" | "window") => &[("host", "wall")],
        Some("floor" | "ceiling") => &[("outline", "outer"), ("ring", "outer"), ("boundary", "outer")],
        Some("roof") => &[("outline", "ring"), ("outer", "ring"), ("boundary", "ring")],
        _ => return vec![],
    };
    let mut read: Vec<String> = vec![];
    for item in a["items"].as_array_mut().into_iter().flatten().filter_map(J::as_object_mut) {
        for (said, meant) in pairs {
            if !item.contains_key(*meant) {
                if let Some(v) = item.remove(*said) {
                    item.insert((*meant).to_string(), v);
                    let line = format!("`{said}` read as `{meant}`");
                    if !read.contains(&line) {
                        read.push(line);
                    }
                }
            }
        }
    }
    read
}

/// The reply with a `warnings` list: a JSON object reply stays one object, fields in order.
pub(super) fn with_warnings(mut done: Done, lines: &[String]) -> Done {
    if lines.is_empty() {
        return done;
    }
    let list = json!(lines).to_string();
    let body = done.reply.text.trim_end().to_string();
    let parsed = serde_json::from_str::<J>(&body).ok();
    let is_object = parsed.as_ref().is_some_and(J::is_object);
    // a second "warnings" key would hide the first from a reader
    let key = if parsed.is_some_and(|v| v.get("warnings").is_some()) { "model_warnings" } else { "warnings" };
    done.reply.text = match body.strip_suffix('}') {
        Some(head) if is_object => {
            let sep = if head.trim_end().ends_with('{') { "" } else { "," };
            format!("{head}{sep}\"{key}\":{list}}}")
        }
        _ => format!("{}\nwarnings: {list}", done.reply.text),
    };
    done
}

/// How the calls of this session are read back.
pub(super) fn ask(c: &Core) -> super::achieved::Ask<'_> {
    super::achieved::Ask { units: c.ed.tool.units, slots: Some(&c.plan.slots) }
}

/// The reply of a step, flagged when its new elements differ from the call's `cat` and `items`.
pub(super) fn read_back(c: &Core, mut done: Done, call: &J, slots: impl IntoIterator<Item = u32>) -> Done {
    let ids: Vec<Option<i64>> = slots.into_iter().map(|s| c.plan.slots.get(&s).copied()).collect();
    if let Some(r) = super::achieved::check_made(&c.ed.model, call, &ids, ask(c)) {
        done.reply.text = super::achieved::flag(&done.reply.text, &r);
    }
    done
}

/// One create item of elements of `cat`: its first new slot (`cat:n<slot0>` is the first item)
/// and what it added.
pub(super) fn create_raw(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<(u32, Added), String> {
    create_fitted(c, a, cx).map(|r| (r.0, r.1))
}

/// `create_raw` with columns and beams fitted onto the model (`member_fit`): the call as it
/// was placed (items left out, ends moved) and one note per change.
fn create_fitted(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<(u32, Added, J, Vec<String>), String> {
    let word = a["cat"].as_str().ok_or("cat must be text")?;
    let cat = norm_cat(word).ok_or_else(|| format!("unknown category: {}", fmt::text(word)))?;
    let list = a["items"].as_array().ok_or("items must be a list")?;
    if list.is_empty() {
        return Err(super::create_more::EMPTY_ITEMS.to_string());
    }
    let (notes, types) = if matches!(cat, "column" | "beam") { catalogue_types(c, a, list, cx)? } else { (vec![], vec![]) };
    let placed = place_fitted(c, a, cx, cat, list, notes);
    // a call that places nothing takes back the section types it planned for its members
    if placed.is_err() && !types.is_empty() {
        c.plan.items.retain(|i| !types.contains(&i.id));
        c.plan.slot_owner.retain(|_, owner| !types.contains(owner));
        c.replan().map_err(|e| e.to_string())?;
    }
    placed
}

fn place_fitted(
    c: &mut Core,
    a: &J,
    cx: &CallCx<'_>,
    cat: &str,
    list: &[J],
    mut notes: Vec<String>,
) -> Result<(u32, Added, J, Vec<String>), String> {
    let (mut items, mut lib): (Vec<_>, Vec<_>) = list
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let mut o = super::create_more::type_alias(o);
            if o.is_object() && o["level"].is_null() && !a["level"].is_null() {
                o["level"] = a["level"].clone();
            }
            let one = || -> Result<_, String> { Ok((new_elem(c, cat, &o)?, lib_type(cat, &o)?)) };
            one().map_err(|e| as_invalid(if list.len() > 1 { of_item(i, &e) } else { e }))
        })
        .collect::<Result<Vec<_>, String>>()?
        .into_iter()
        .unzip();
    let mut placed = a.clone();
    if matches!(cat, "column" | "beam") {
        let (keep, fit) = super::member_fit::fit_items(&c.ed.model, &mut items);
        notes.extend(fit);
        if keep.is_empty() {
            return Err(CmdError::wire(
                ErrorCode::NoEffect,
                format!("nothing added: every {cat} of the call is in the model already ({})", notes.join("; ")),
            ));
        }
        let asked: Vec<J> = keep.iter().map(|&i| placed_item(&list[i], &items[i])).collect();
        placed["items"] = J::Array(asked);
        items = keep.iter().map(|&i| items[i].clone()).collect();
        lib = keep.iter().map(|&i| lib[i].clone()).collect();
    }
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(items.len() as u32, item);
    let created: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}:n{}", e.cat(), slot0 + i as u32))
        .collect();
    let lib = if lib.iter().any(Option::is_some) { lib } else { vec![] };
    let added = c.add_item(title_of(a), why_of(a), PlanOp::Create { slot0, items, lib }, cx.actor)?;
    Ok((slot0, added_of(added, created), placed, notes))
}

/// Width, riser and landing of a stair: what is left out is what the project's country gives.
fn stair_sizes(
    m: &ddc_model::Model,
    (level, top, origin, angle): (i64, i64, (f64, f64), f64),
    o: &J,
) -> Result<(f64, f64, f64), String> {
    let d = m.country_stair(level, top, origin, angle);
    Ok((f(o, "width", d.width)?, f(o, "max_riser", d.max_riser)?, f(o, "landing", d.landing)?))
}

/// An item that could not be read is `invalid_args`, unless the text already names a code or refusal.
fn as_invalid(e: String) -> String {
    let coded = e.split_once(": ").is_some_and(|(head, _)| ErrorCode::parse(head).is_some());
    if coded || e.starts_with(ddc_ai::refusal::WIRE_PREFIX) {
        return e;
    }
    CmdError::wire(ErrorCode::InvalidArgs, e)
}

/// `e` with the item it is about, after its code if it names one.
fn of_item(i: usize, e: &str) -> String {
    if e.starts_with(ddc_ai::refusal::WIRE_PREFIX) || e.contains("items[") {
        return e.to_string();
    }
    if let Some(path) = e.strip_prefix("args.") {
        return format!("args.items[{i}].{path}");
    }
    match e.split_once(": ") {
        Some((head, rest)) if ErrorCode::parse(head).is_some() => format!("{head}: items[{i}]: {rest}"),
        _ => format!("items[{i}]: {e}"),
    }
}

/// The item as `member_fit` placed it: moved ends and feet in place of the asked ones.
fn placed_item(asked: &J, e: &NewElem) -> J {
    let mut o = asked.clone();
    match e {
        NewElem::Beam { a, b, .. } if o.is_object() => {
            o["a"] = json!([a.0, a.1, a.2]);
            o["b"] = json!([b.0, b.1, b.2]);
        }
        NewElem::Column { at, .. } if o.is_object() => o["at"] = json!([at.0, at.1]),
        _ => {}
    }
    o
}

/// Member types named by a catalogue section (IPE 300, HEB 200, CHS 168.3x8) that the model
/// lacks are planned first, in steel, as the column and brace tools add them; one note each.
fn catalogue_types(c: &mut Core, a: &J, list: &[J], cx: &CallCx<'_>) -> Result<(Vec<String>, Vec<u32>), String> {
    let (mut made, mut items): (Vec<String>, Vec<u32>) = (vec![], vec![]);
    for o in list {
        let o = super::create_more::type_alias(o);
        let Some(name) = o["type"].as_str().map(str::trim) else { continue };
        let want = name.to_lowercase();
        if name.is_empty() || name.contains(':') || made.iter().any(|m| m.to_lowercase() == want) {
            continue;
        }
        let have = rows::sql_rows(&c.ed.model, "SELECT name FROM member_type", |r| r.get::<_, String>(0));
        if have.iter().any(|n| n.to_lowercase() == want)
            || super::create_more::planned_type(c, "member_type", &want).is_some()
            || super::section_text::of(name, &J::Null).is_err()
        {
            continue;
        }
        let one = json!({"title": format!("{}: {name}", title_of(a)), "why": why_of(a), "cat": "column", "name": name, "fields": {"material": "steel"}});
        items.push(plan_type(c, &one, cx)?.0 .0);
        made.push(name.to_string());
    }
    Ok((made.iter().map(|n| format!("member type {n} added from the section catalogue")).collect(), items))
}

/// Grid lines from a count, spacing, angle, origin and labelling: one plan item that creates
/// them all, so the person applies or drops the whole set.
fn create_grids(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let set = super::grid_tool::set_of(a)?;
    let lines = crate::grid_set::lines(&set)?;
    let taken: Vec<String> = c
        .ed
        .model
        .grids()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|g| g.name)
        .collect();
    if let Some(l) = lines.iter().find(|l| taken.contains(&l.name)) {
        return Err(format!(
            "grid {} already exists: give the family another start label",
            fmt::text(&l.name)
        ));
    }
    let asked: Vec<J> = lines
        .iter()
        .map(|l| json!({"name": l.name, "a": [l.a.0, l.a.1], "b": [l.b.0, l.b.1]}))
        .collect();
    let items: Vec<NewElem> = lines
        .into_iter()
        .map(|l| NewElem::Grid { name: l.name, a: l.a, b: l.b })
        .collect();
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(items.len() as u32, item);
    let created: Vec<String> =
        (0..items.len() as u32).map(|i| format!("grid:n{}", slot0 + i)).collect();
    let added = c.add_item(title_of(a), why_of(a), PlanOp::Create { slot0, items, lib: vec![] }, cx.actor)?;
    let done = reply(c, &added_of(added, created));
    let n = asked.len() as u32;
    Ok(read_back(c, done, &json!({"cat": "grid", "items": asked}), slot0..slot0 + n))
}

/// `{k: v}` as catalogue parameter text; numbers are millimetres.
pub(super) fn steel_params(v: &J) -> Result<String, String> {
    let Some(o) = v.as_object() else {
        return match v {
            J::Null => Ok(String::new()),
            J::String(s) => Ok(s.clone()),
            _ => Err("params must be an object".into()),
        };
    };
    let mut p = ddc_geom::steel::Params::default();
    for (k, v) in o {
        let s = match v {
            J::String(s) => s.clone(),
            J::Number(_) | J::Bool(_) => v.to_string(),
            _ => return Err(format!("bad value for {}: give a text, number or true/false, not a list or object", fmt::text(k))),
        };
        p.set(k, &s)?;
    }
    Ok(p.text())
}

/// Level of an existing column or beam, for a connection named by its members.
pub(super) fn member_level(c: &Core, r: &ElRef) -> Option<i64> {
    let plan::IdOrNew::Id(id) = r.id else {
        return None;
    };
    let table = match r.cat.as_str() {
        "column" => "col",
        "beam" => "beam",
        _ => return None,
    };
    let q = format!("SELECT level FROM {table} WHERE id={id}");
    rows::sql_rows(&c.ed.model, &q, |r| r.get::<_, i64>(0)).into_iter().next()
}

/// Steel connections as one plan item: the named members with a type, or every free node of
/// a type (`auto`: all types) at a level. Parts are not checked by analysis yet.
fn connect_members(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use ddc_geom::steel::ConnKind;
    let word = a["type"].as_str().unwrap_or("auto").trim();
    let kind = match word {
        "auto" | "" => None,
        w => Some(ConnKind::parse(w).ok_or_else(|| format!("unknown type {}", fmt::text(w)))?),
    };
    let params = steel_params(&a["params"])?;
    let refs = match &a["members"] {
        J::Null => vec![],
        J::Array(l) => l
            .iter()
            .map(|v| {
                let s = v.as_str().ok_or("members must be references like column:3")?;
                let r = ElRef::parse(s).map_err(|e| e.0)?;
                let cat = norm_cat(&r.cat).or((r.cat.trim() == "brace").then_some("brace")).unwrap_or("");
                if !ddc_model::STEEL_MEMBER_KINDS.contains(&cat) {
                    return Err(format!("{}: only columns, beams and braces connect", fmt::text(s)));
                }
                Ok(ElRef { cat: cat.to_string(), id: r.id })
            })
            .collect::<Result<Vec<_>, String>>()?,
        _ => return Err("members must be a list".into()),
    };
    let mut sheet = None;
    let refs_named = !refs.is_empty();
    let mut items: Vec<NewElem> = if refs.is_empty() {
        let level = match &a["level"] {
            J::Null => None,
            _ => Some(level_of(c, a, "level", 0)?),
        };
        let found =
            c.ed.model.steel_conn_candidates(kind, level).map_err(|e| e.to_string())?;
        if found.is_empty() {
            return Err("no free node of that type: no members of a fitting kind meet there, or every node already has a connection (suggest_connections gives the reason per node; run_generator places them itself for a steel_frame with joints, e.g. a lattice tower at detail 2 or 3; list steel_conn to see them)".into());
        }
        found
            .into_iter()
            .map(|s| NewElem::SteelConn {
                level: s.level,
                kind: s.kind.key().to_string(),
                members: s
                    .members
                    .iter()
                    .map(|(cat, id)| ElRef { cat: cat.clone(), id: plan::IdOrNew::Id(*id) })
                    .collect(),
                params: params.clone(),
            })
            .collect()
    } else if kind.is_none() {
        // named members with no type: every typed connection among them, family by material
        let pairs: Vec<(String, i64)> = refs
            .iter()
            .filter_map(|r| match r.id {
                plan::IdOrNew::Id(id) => Some((r.cat.clone(), id)),
                plan::IdOrNew::New(_) => None,
            })
            .collect();
        if pairs.len() != refs.len() {
            return Err("type is needed when a member is new in the plan".into());
        }
        let found = c.ed.model.conn_suggest(Some(&pairs), None).map_err(|e| e.to_string())?;
        let given = ddc_geom::steel::Params::parse(&params)?;
        // a column foot is meant only when the members do not meet each other
        let specs: Vec<_> = found.into_iter().filter_map(|s| s.spec).collect();
        let joined = specs.iter().any(|s| s.members.len() > 1);
        let items: Vec<NewElem> = specs
            .into_iter()
            .filter(|s| !joined || s.members.len() > 1)
            .map(|s| {
                let mut p = s.params.clone();
                for k in ddc_geom::steel::Params::keys() {
                    if let Some(v) = param_of(&given, k) {
                        let _ = p.set(k, &v);
                    }
                }
                NewElem::SteelConn {
                    level: s.level,
                    kind: s.kind.key().to_string(),
                    members: s
                        .members
                        .iter()
                        .map(|(cat, id)| ElRef { cat: cat.clone(), id: plan::IdOrNew::Id(*id) })
                        .collect(),
                    params: p.text(),
                }
            })
            .collect();
        if items.is_empty() {
            return Err("these members meet nowhere that a connection part fits, or every node already has one (suggest_connections lists the topology and reasons)".into());
        }
        items
    } else {
        let kind = kind.ok_or("type is needed when members are named")?;
        let (lo, hi) = kind.arity();
        let first = c.ed.levels().first().map(|l| l.0).unwrap_or(0);
        // a one-member part (foot plate) named for several members: one part each
        if hi == 1 && refs.len() > 1 {
            let mut out = vec![];
            for r in &refs {
                let level = level_of(c, a, "level", member_level(c, r).unwrap_or(first))?;
                if sheet.is_none() {
                    sheet = detailing(c, level, kind, std::slice::from_ref(r), &params);
                }
                out.push(NewElem::SteelConn { level, kind: kind.key().to_string(), members: vec![r.clone()], params: params.clone() });
            }
            out
        } else {
        if refs.len() < lo || refs.len() > hi {
            return Err(format!(
                "{} takes {lo}..{hi} members: {}",
                kind.key(),
                kind.members_hint()
            ));
        }
        let default = member_level(c, &refs[0]).unwrap_or(first);
        let level = level_of(c, a, "level", default)?;
        sheet = detailing(c, level, kind, &refs, &params);
        vec![NewElem::SteelConn {
            level,
            kind: kind.key().to_string(),
            members: refs,
            params,
        }]
        }
    };
    for i in &items {
        if let NewElem::SteelConn { kind, .. } = i {
            if let Some(why) = ConnKind::parse(kind).and_then(|k| k.cut_not_made()) {
                return Err(format!("{why}; nothing was placed"));
            }
        }
    }
    // a repeated call with named members must not stack a second part on the same ones
    let skipped = if refs_named { skip_placed(c, &mut items)? } else { 0 };
    if items.is_empty() {
        return Err(format!("all {skipped} parts named are already there (same members, same type): nothing was placed"));
    }
    let mut asked: Vec<J> = items
        .iter()
        .filter_map(|e| match e {
            NewElem::SteelConn { level, kind, members, .. } => {
                let refs: Vec<String> = members.iter().map(ElRef::text).collect();
                Some(json!({"type": kind, "level": level, "members": refs}))
            }
            _ => None,
        })
        .collect();
    let placed = super::conn_parts::place(c, items, &title_of(a), &why_of(a), cx)?;
    let left = asked.len() - placed.slots.len();
    asked.truncate(placed.slots.len());
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(placed.items[0]));
    if placed.items.len() > 1 {
        o.put("items", &json!(placed.items));
    }
    if let Some(why) = &placed.ended {
        o.put("left", &json!(left));
        o.put("next", &json!(format!(
            "{} connections are placed and stay in the draft, {left} nodes are left: {why}. Call connect_members \
             again with the same arguments: it goes on with the nodes that are still free.",
            placed.slots.len()
        )));
    }
    if skipped > 0 {
        o.put("skipped", &json!(skipped));
        o.put("skipped_why", &json!("already there: same members, same type"));
    }
    let created: Vec<String> = placed.slots.iter().map(|s| format!("steel_conn:n{s}")).collect();
    o.put("created", &J::from(created));
    o.put("status", &json!("not_checked"));
    if let Some(s) = sheet {
        o.put("detailing", &s);
    }
    o.put("note", &json!("connections are not checked by analysis until member forces exist"));
    let call = json!({"cat": "steel_conn", "items": asked});
    // the parts are whole: the end of the call's time must not take them back
    Ok(ddc_geom::cancel::shielded(|| read_back(c, o.finish().into(), &call, placed.slots)))
}

/// Drops the connections the draft already has with the same members and type; how many.
fn skip_placed(c: &Core, items: &mut Vec<NewElem>) -> Result<usize, String> {
    let mut have: std::collections::HashSet<(String, Vec<(String, i64)>)> = c
        .ed
        .model
        .steel_conns()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(_, mut s)| {
            s.members.sort();
            (s.kind.key().to_string(), s.members)
        })
        .collect();
    let all = items.len();
    items.retain(|e| {
        let NewElem::SteelConn { kind, members, .. } = e else { return true };
        let ids: Option<Vec<(String, i64)>> = members
            .iter()
            .map(|r| match r.id {
                plan::IdOrNew::Id(id) => Some((r.cat.clone(), id)),
                plan::IdOrNew::New(n) => c.plan.slots.get(&n).map(|&id| (r.cat.clone(), id)),
            })
            .collect();
        ids.is_none_or(|mut v| {
            v.sort();
            have.insert((kind.clone(), v))
        })
    });
    Ok(all - items.len())
}

/// One parameter of `p` as text (mm for lengths), None when unset or the materials.
fn param_of(p: &ddc_geom::steel::Params, k: &str) -> Option<String> {
    if k == "mat" {
        return None;
    }
    p.text()
        .split(';')
        .find_map(|kv| kv.split_once('=').filter(|x| x.0 == k).map(|x| x.1.to_string()))
}

/// The detailing sheet of a connection on existing members, built without storing it:
/// bolt groups, plates, stiffeners, welds and the rule findings, with the note that it is no
/// design calculation. `None` when a member is new in the plan.
fn detailing(c: &Core, level: i64, kind: ddc_geom::steel::ConnKind, refs: &[ElRef], params: &str) -> Option<J> {
    use ddc_geom::steel::detail;
    let members = refs
        .iter()
        .map(|r| match r.id {
            plan::IdOrNew::Id(id) => Some((r.cat.clone(), id)),
            plan::IdOrNew::New(_) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let spec = ddc_model::SteelConnSpec {
        level,
        kind,
        members,
        params: ddc_geom::steel::Params::parse(params).ok()?,
    };
    let r = c.ed.model.steel_conn_preview(spec).ok()?;
    let Some(conn) = &r.conn else {
        return Some(json!({"error": r.error}));
    };
    let s = detail::sheet(conn, &r.findings);
    let sch = &s.schedule;
    Some(json!({
        "bolt_groups": s.lines(),
        "stiffeners": s.stiffeners,
        "plates": sch.plates.iter().map(|p| format!("{} x{}", p.mark, p.count)).collect::<Vec<_>>(),
        "weld_m": (sch.weld_length() * 100.0).round() / 100.0,
        "rules_kept": s.rules_kept(),
        "findings": s.findings.iter().map(|f| format!("[{}] {}", f.0, f.1)).collect::<Vec<_>>(),
        "not_design": s.note,
    }))
}

pub(super) fn delete_elements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if a["target"]["refs"].as_array().is_some_and(|l| l.iter().filter_map(J::as_str).any(super::draft_cmds::is_dim_ref)) {
        return super::draft_cmds::delete_dims(c, a, cx);
    }
    let target = target_of(c, &a["target"])?;
    let mut asked: Vec<ddc_model::ElKey> = c.resolve_target(&target).map(|k| k.iter().map(Key::el).collect()).unwrap_or_default();
    let deleted = |v: &super::plan::PlanView| -> Vec<(ddc_model::ElKey, String)> {
        let gone = v.diff.iter().filter(|e| e.kind == ddc_model::RowKind::Deleted);
        gone.map(|e| (e.key.clone(), e.label.clone())).collect()
    };
    // what other items already delete is not this item's
    let earlier = if c.plan.items.is_empty() { vec![] } else { c.build_view(false).map(|v| deleted(&v)).unwrap_or_default() };
    let added = c.add_item(title_of(a), why_of(a), PlanOp::Delete { target }, cx.actor)?;
    let mut out = added_of(added, vec![]);
    note_skips(c, &mut out);
    let done = reply(c, &out);
    // a wall takes its doors, windows and hung components along: name them before the Apply
    let gone = added.1 .2;
    if let Some(l) = c.plan.skips.get(&added.0) {
        asked.retain(|k| !l.iter().any(|s| s.cat == k.0 && s.id == k.1));
    }
    if gone <= asked.len() || gone > MAX_NAMED_GONE {
        return Ok(done);
    }
    let Ok(view) = c.build_view(false) else {
        return Ok(done);
    };
    // an element taken along belongs to no item of the plan
    let also: Vec<String> = deleted(&view)
        .iter()
        .filter(|(k, _)| !asked.contains(k) && !earlier.iter().any(|e| e.0 == *k))
        .map(|(k, label)| format!("{} ({}:{})", fmt::text(label), k.0, k.1))
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(added.0));
    o.put("changes", &json!({"created": added.1 .0, "changed": added.1 .1, "deleted": gone}));
    o.put("also_deleted", &json!({"count": also.len(), "elements": also,
        "note": "hosted by or joined to what you deleted: name and count them to the person"}));
    if !out.skipped.is_empty() {
        o.put("skipped", &json!(out.skipped));
    }
    Ok(o.finish().into())
}

/// Deletions up to this many are named in the reply; a larger one keeps its counts.
const MAX_NAMED_GONE: usize = ddc_ai::limits::DELETE_NAMED.us();

fn layers_of(fields: &J, known: &[String]) -> Result<Vec<LayerSpec>, String> {
    let Some(list) = fields["layers"].as_array() else {
        // one layer of `thickness` and `material`, as describe_category offers slab types
        let thickness = match &fields["thickness"] {
            J::Null => 0.2,
            v => v.as_f64().filter(|t| *t > 0.0).ok_or("thickness must be metres above zero")?,
        };
        let material = fmt::visible(fields["material"].as_str().unwrap_or("concrete"));
        return Ok(vec![LayerSpec { material: materials::canon(known, &material), thickness }]);
    };
    list.iter()
        .map(|l| {
            Ok(LayerSpec {
                material: materials::canon(
                    known,
                    &fmt::visible(l["material"].as_str().ok_or("layer needs a material")?),
                ),
                thickness: l["thickness"].as_f64().ok_or("layer needs a thickness")?,
            })
        })
        .collect()
}

fn create_type(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let mut a = a.clone();
    let mut roles = vec![];
    if let Some(layers) = a["layers"].as_array().cloned() {
        let cat = a["cat"].as_str().and_then(plan::type_cat);
        if cat != Some("wall") {
            return Err("layers is for a wall type; use fields.layers".into());
        }
        if !a["fields"]["layers"].is_null() {
            return Err("give layers or fields.layers, not both".into());
        }
        if !a["fields"].is_object() {
            a["fields"] = json!({});
        }
        roles = layers.iter().map(super::type_lib_plan::layer_role).collect::<Result<Vec<_>, String>>()?;
        a["fields"]["layers"] = J::Array(layers);
    }
    let a = &a;
    let (added, created) = plan_type_with(c, a, roles, cx)?;
    let call = json!({"cat": created[0].split(':').next(), "items": [{"name": a["name"], "fields": a["fields"]}]});
    let slots: Vec<u32> = created.iter().filter_map(|r| ElRef::parse(r).ok()?.slot()).collect();
    let done = reply(c, &added_of(added, created));
    Ok(read_back(c, done, &call, slots))
}

/// One new type as its own plan item: the item and the type's reference. `fields.layers` names
/// no roles, as in version 1 of `create_type`.
pub(super) fn plan_type(
    c: &mut Core,
    a: &J,
    cx: &CallCx<'_>,
) -> Result<((u32, (usize, usize, usize)), Vec<String>), String> {
    plan_type_with(c, a, vec![], cx)
}

fn plan_type_with(
    c: &mut Core,
    a: &J,
    roles: Vec<Option<ddc_model::LayerFn>>,
    cx: &CallCx<'_>,
) -> Result<((u32, (usize, usize, usize)), Vec<String>), String> {
    let word = a["cat"].as_str().ok_or("cat must be text")?;
    let cat = plan::type_cat(word).ok_or_else(|| format!("unknown category: {}", fmt::text(word)))?;
    if let Some(fam) = a["fields"]["family"].as_str() {
        if matches!(word.trim(), "door" | "window") {
            return Err(CmdError::wire(ErrorCode::InvalidArgs, format!(
                "a family is typed and placed as cat \"comp\", also a {word}: create_type {{\"cat\": \"comp\", \"name\": ..., \"fields\": {{\"family\": \"{}\"}}}}, then create_elements cat \"comp\" with that type, host and at",
                fmt::text(fam))));
        }
    }
    let table = match cat {
        "wall" => "wall_type",
        "floor" | "roof" | "ceiling" => "slab_type",
        "column" | "beam" => "member_type",
        "comp" => "comp_type",
        "stair" | "railing" | "curtain" => "elem_type",
        other => return Err(format!("{other} has no types")),
    };
    let fields = &a["fields"];
    let values: Vec<(String, ParamValue)> = fields["values"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| match v {
                    J::Number(n) => n.as_f64().map(|x| (k.clone(), ParamValue::Num(x))),
                    J::String(s) => Some((k.clone(), ParamValue::Text(fmt::visible(s)))),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let known = materials::names(&c.ed.model);
    // read and checked before the slot is reserved: a refusal leaves nothing behind
    let shape = match cat {
        "column" | "beam" => Some(super::section_text::of(a["name"].as_str().unwrap_or(""), fields)?),
        _ => fields["shape"].as_str().or(fields["section"].as_str()).map(str::to_string),
    };
    let of = match (cat, fields["family"].as_str()) {
        ("comp", Some(fam)) => {
            let all = super::fam_find::catalog(&c.ed.model, crate::complib::user_dir().as_deref());
            let fam = match super::fam_find::named(&all, fam) {
                super::fam_find::Named::Is(k) => k.fam.name.as_str(),
                _ => fam,
            };
            let of = super::fam_find::type_values(&all, fam, &fields["values"])?;
            if of.is_none() {
                if c.refused_families.iter().any(|n| *n == fmt::text(fam)) {
                    return Err(CmdError::wire(ErrorCode::InvalidArgs, format!(
                        "define_family refused \"{}\", so there is no such family yet: correct what its answer named and send define_family again, then create_type",
                        fmt::text(fam))));
                }
                return Err(super::mep_tools::no_family(&all, fam));
            }
            of
        }
        _ => None,
    };
    let (family, values, def) = match of {
        Some(x) => (Some(x.family), x.values, x.def),
        None => (fields["family"].as_str().map(str::to_string), values, None),
    };
    let item = c.next_item_id();
    let slot = c.plan.reserve_slots(1, item);
    let t = NewType {
        slot,
        cat: cat.to_string(),
        name: fmt::text(a["name"].as_str().ok_or("name must be text")?),
        layers: layers_of(fields, &known)?,
        shape,
        material: materials::canon(
            &known,
            &fmt::visible(fields["material"].as_str().unwrap_or("concrete")),
        ),
        family,
        values,
        def,
    };
    let op = if roles.iter().any(Option::is_some) {
        PlanOp::NewTypeRoles(t, roles)
    } else {
        PlanOp::NewType(t)
    };
    let added = c.add_item(title_of(a), why_of(a), op, cx.actor)?;
    Ok((added, vec![format!("{table}:n{slot}")]))
}

fn add_param(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let ptype = a["ptype"]
        .as_str()
        .and_then(plan::param_type)
        .ok_or("unknown ptype")?;
    let mut categories = vec![];
    for w in a["cats"].as_array().ok_or("cats must be a list")? {
        let w = w.as_str().ok_or("cats must be text")?;
        let cat = norm_cat(w).ok_or_else(|| format!("unknown category: {}", fmt::text(w)))?;
        categories.push(param_cat_word(cat));
    }
    let name = fmt::text(a["name"].as_str().ok_or("name must be text")?)
        .trim()
        .to_string();
    // made here, once: a guid made at each run would differ between the copy and the live model
    let guid = Some(ddc_model::new_guid(&name));
    let spec = ParamSpec {
        name,
        ptype,
        per_type: a["per_type"].as_bool().unwrap_or(false),
        unit: text_field(a, "unit")?,
        group: text_field(a, "group")?,
        guid,
        categories,
    };
    let added = c.add_item(title_of(a), why_of(a), PlanOp::NewParam(spec), cx.actor)?;
    Ok(reply(c, &added_of(added, vec![])))
}

/// Library look for a material name the resolver does not know; `None`: ask the person.
fn look_for(name: &str) -> Option<&'static str> {
    let n = name.to_lowercase();
    [
        ("steel", &["chrom", "steel", "inox", "nickel"][..]),
        ("ceramic", &["ceram", "porcel", "faience", "enamel"]),
        ("glass", &["glass", "mirror", "crystal"]),
        ("timber", &["wood", "oak", "walnut", "ash", "maple", "veneer"]),
        ("plastic", &["plast", "polym", "nylon", "abs", "melamine"]),
    ]
    .into_iter()
    .find(|(_, stems)| n.split(|c: char| !c.is_alphabetic()).any(|w| stems.iter().any(|s| w.starts_with(s))))
    .map(|x| x.0)
}

/// A family without types gets one, so it can be placed.
fn with_type(def: String) -> String {
    use ddc_geom::component::Family;
    if !Family::parse(&def).is_ok_and(|f| f.types.is_empty()) {
        return def;
    }
    match ddc_ai::family_repair::apply_patch(&def, &json!(["type \"Default\""])) {
        Ok(t) if Family::parse(&t).is_ok() => t,
        _ => def,
    }
}

/// A family text as `load_family` writes it to the project.
pub(super) fn as_loaded(def: &str) -> String {
    with_type(ddc_geom::component::parts::embed(def))
}

/// The definition `load_family` would check for `a`, when it names one.
pub(super) fn placed_def(c: &mut Core, a: &J) -> Option<String> {
    let def = match (a["def"].as_str(), a["draft"].as_str()) {
        (Some(d), None) => d.to_string(),
        (None, Some(id)) => {
            let book = c.fam_repair.state(ddc_ai::convo::ACTOR_CHAT, web_time::Instant::now());
            book.drafted(id).map(str::to_string).or_else(|| c.kept_draft(id))?
        }
        _ => return None,
    };
    Some(as_loaded(&def))
}

fn load_family(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // the editor may hold a text with errors; the assistant's own drafts passed the check
    let mut unchecked = false;
    let def = match (a["def"].as_str(), a["draft"].as_str()) {
        (Some(d), None) => d.to_string(),
        (None, Some(id)) => {
            let repaired = c
                .fam_repair
                .state(cx.actor, web_time::Instant::now())
                .drafted(id)
                .map(str::to_string);
            unchecked = repaired.is_none() && c.draft_unchecked(id);
            repaired.or_else(|| c.kept_draft(id)).ok_or_else(|| {
                let why = c.forgotten(id).unwrap_or_else(|| format!("no checked draft {}: send def", fmt::text(id)));
                CmdError::wire(ErrorCode::NotFound, why)
            })?
        }
        _ => return Err(CmdError::wire(ErrorCode::InvalidArgs, "give either def or draft")),
    };
    let def = as_loaded(&def);
    if !a["place"].is_null() {
        let done = place_family(c, a, &def, cx)?;
        c.draft_loaded(a["draft"].as_str(), &def);
        return Ok(done);
    }
    if unchecked {
        ddc_ai::family_draft::embedded(&def, &|n| super::fam_tools::project_def(&c.ed.model, n))
            .and_then(|t| ddc_ai::family_draft::passes(&t))
            .map_err(|r| r.wire())?;
    }
    let added = c.add_item(title_of(a), why_of(a), PlanOp::LoadFamily { def: def.clone() }, cx.actor)?;
    c.draft_loaded(a["draft"].as_str(), &def);
    Ok(reply(c, &added_of(added, vec![])))
}

/// `load_family` with `place`: the text is checked as a family draft is (bounded repair rounds),
/// every visible body must show a material look, and one instance is planned where asked.
fn place_family(c: &mut Core, a: &J, def: &str, cx: &CallCx<'_>) -> Result<Done, String> {
    let p = &a["place"];
    let args = json!({ "text": def });
    let taken = ddc_ai::family_draft::draft(&args, &|n| super::fam_tools::project_def(&c.ed.model, n));
    // the draft tool's hint names base_family, which this tool has not: say what works here
    if let Err(ddc_ai::family_draft::Refusal::NameTaken(n)) = taken {
        return Err(CmdError::wire(
            ErrorCode::Conflict,
            format!(
                "family {} is already in the project or in this plan: give the family line of def another \
                 name, or place the one in the project with create_elements cat comp and one of its types",
                fmt::text(&n)
            ),
        ));
    }
    let mut book = std::mem::take(&mut c.fam_repair);
    let d = book
        .state(cx.actor, web_time::Instant::now())
        .draft(&args, &|n| super::fam_tools::project_def(&c.ed.model, n));
    c.fam_repair = book;
    let d = d?;
    if ddc_geom::component::Family::parse(&d.text).is_ok_and(|f| f.hosting == ddc_geom::component::Hosting::Wall) {
        return Err(CmdError::wire(
            ErrorCode::InvalidArgs,
            "a host wall family cannot use place: call load_family without place to save it, then place it \
             with create_elements cat comp and host \"wall:<id>\"",
        ));
    }
    let grey = super::fam_tools::grey_parts(&c.ed.model, &d.text)?;
    if !grey.is_empty() {
        let named: Vec<String> = grey
            .iter()
            .map(|(part, mat)| match mat.trim() {
                "" => format!("{} (no material)", fmt::text(part)),
                m => format!("{} (material {} has no look)", fmt::text(part), fmt::text(m)),
            })
            .collect();
        let mut mats: Vec<&str> = grey.iter().map(|g| g.1.trim()).filter(|m| !m.is_empty()).collect();
        mats.sort_unstable();
        mats.dedup();
        let calls: Vec<String> = mats
            .iter()
            .map(|m| {
                match look_for(m) {
                    Some(k) => {
                        let a = json!({ "title": "Material look", "why": "family", "name": m, "look": k });
                        format!("set_material {a}")
                    }
                    None => format!("ask the person which look {} has", fmt::text(m)),
                }
            })
            .collect();
        let looks = match calls.is_empty() {
            true => String::new(),
            false => format!("; or first: {}", calls.join("; ")),
        };
        return Err(CmdError::wire(
            ErrorCode::InvalidArgs,
            format!(
                "bodies without a material look: {}; give each mat(...) a material with a look, \
                 such as oak, steel, glass or concrete (list_materials shows them){}",
                named.join(", "),
                looks
            ),
        ));
    }
    // every argument is read before the slot is reserved: a refusal leaves no slot behind
    let level = level_of(c, p, "level", c.view.level)?;
    let at = p3(&p["at"], "place.at")?;
    let rotation = f(p, "rotation", 0.0)?.to_radians();
    let item = c.next_item_id();
    let slot = c.plan.reserve_slots(1, item);
    let place = plan::FamilyPlace {
        def: d.text.clone(),
        name: d.name.clone(),
        ty: p["type"].as_str().map(str::to_string),
        level,
        at,
        rotation,
        slot,
    };
    let op = PlanOp::PlaceFamily(Box::new(place));
    let added = c.add_item(title_of(a), why_of(a), op, cx.actor)?;
    let done = reply(c, &added_of(added, vec![format!("comp:n{slot}")]));
    let mut asked = json!({"at": [at.0, at.1, at.2]});
    if let Some(t) = p["type"].as_str() {
        asked["type"] = json!(t);
    }
    Ok(read_back(c, done, &json!({"cat": "comp", "items": [asked]}), [slot]))
}

/// A family from structured JSON. It lands as a draft: the person promotes it. Library parts and
/// a size table are expanded, trivial slips repaired, and every problem is answered at once.
fn define_family(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let done = match super::tool_progress::current(&c.tools_now) {
        Some(p) => ddc_geom::cancel::listen(super::tool_progress::family_stage(p), || define_family_now(c, a, cx)),
        None => define_family_now(c, a, cx),
    };
    if let Some(name) = a["family"]["name"].as_str() {
        let name = fmt::text(name);
        c.refused_families.retain(|n| *n != name);
        if done.is_err() {
            c.refused_families.push(name);
        }
    }
    done.map_err(input_fault)
}

/// What a definition is refused for is in the definition: never an internal fault.
fn input_fault(e: String) -> String {
    match CmdError::from_text(&e).code {
        // "has no unit" reads as something absent; a definition has nothing to look up
        ErrorCode::Failed | ErrorCode::NotFound if !e.to_lowercase().contains("cancel") => CmdError::wire(ErrorCode::InvalidArgs, e),
        _ => e,
    }
}

fn define_family_now(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    // what the request measures is checked against the build, it is no part of the definition
    let mut family = a["family"].clone();
    let expect = family.as_object_mut().and_then(|o| o.remove("expect"));
    let replace = family.as_object_mut().and_then(|o| o.remove("replace")).is_some_and(|v| v == true);
    let prepared = ddc_model::family_compose::prepare(&family);
    if !prepared.ok() {
        return Err(prepared.problems_text());
    }
    let mut def = prepared.def;
    // what the request says must hold stays in the file as `rule` statements
    let rules = expect.as_ref().and_then(|e| e.get("rules")).and_then(|r| r.as_array());
    if let Some(rules) = rules.filter(|r| !r.is_empty()) {
        let said = rules.iter().filter_map(|r| r.as_str()).map(|r| json!(r.trim().trim_start_matches("rule "))).collect::<Vec<_>>();
        def["rules"] = json!(said);
    }
    // a void said to lie in one body and naming no cuts was meant for that body only
    let mut meant = vec![];
    for f in def.get_mut("forms").and_then(|v| v.as_array_mut()).into_iter().flatten() {
        if f["void"] == true && f["cuts"].is_null() && f["inside"].is_string() {
            f["cuts"] = json!([f["inside"]]);
            meant.push(format!("void {} cuts {} only, the body it is inside",
                f["name"].as_str().unwrap_or_default(), f["inside"].as_str().unwrap_or_default()));
        }
    }
    super::geo_tools::check_family(&def)?;
    if replace {
        def["replace"] = json!(true);
    }
    let name = fmt::text(def["name"].as_str().unwrap_or_default());
    // what the build had to change, such as an edge size cut down to fit, is said at once
    let built = ddc_model::family_def_from_json(&def.to_string())
        .ok()
        .and_then(|d| ddc_geom::component::define::define(&d).ok());
    let warnings: Vec<String> = built.as_ref().map(|a| a.notes.clone()).unwrap_or_default();
    // the family's own rules hold for what it declares; what only this request expects is reported
    if let Some(a) = built.as_ref().filter(|_| rules.is_none_or(|r| r.is_empty())) {
        let broken: Vec<String> =
            ddc_geom::component::rules::check_all(&a.family).iter().filter(|b| !b.unmeasured).map(|b| b.message()).collect();
        if !broken.is_empty() {
            return Err(CmdError::wire(ErrorCode::InvalidArgs, broken.join("; ")));
        }
    }
    // a placed family keeps building with the radius that fits; a new one is written right
    if let Some(w) = warnings.iter().find(|w| w.contains(ddc_geom::component::BEND_UNFIT)) {
        return Err(CmdError::wire(ErrorCode::InvalidArgs, w.clone()));
    }
    let same = |i: &super::plan::PlanItem| {
        matches!(&i.op, PlanOp::DefineFamily { def: d } if d["name"] == def["name"]) && i.checked && i.actor == cx.actor
    };
    let mut done = match c.plan.items.iter().position(same) {
        Some(k) => redefine(c, k, def, cx)?,
        None => {
            let added = c.add_item(title_of(a), why_of(a), PlanOp::DefineFamily { def }, cx.actor)?;
            reply(c, &added_of(added, vec![format!("family:{name}")]))
        }
    };
    let repaired: Vec<J> = prepared.repairs.iter().map(|r| json!(r)).chain(meant.iter().map(|r| json!(r))).collect();
    if !repaired.is_empty() {
        add_key(&mut done, "repaired", json!(repaired));
    }
    if !warnings.is_empty() {
        add_key(&mut done, "warnings", json!(warnings));
    }
    super::fam_facts::add(c, &name, &mut done, expect.as_ref());
    Ok(done)
}

/// A family still in the draft, sent again under its name: the new definition takes its place,
/// so what already stands on it follows. One that fails leaves the draft as it was.
fn redefine(c: &mut Core, k: usize, def: J, cx: &CallCx<'_>) -> Result<Done, String> {
    let before = c.plan.items.clone();
    let id = before[k].id;
    c.plan.items[k].op = PlanOp::DefineFamily { def };
    let ran = c.replan().map_err(|e| e.to_string());
    let now = &c.plan.items[k];
    let bad = match (&ran, now.checked) {
        (Err(e), _) => Some(e.clone()),
        (_, false) => Some(now.conflict.clone().unwrap_or_else(|| "the new definition does not build".into())),
        _ => None,
    };
    if let Some(e) = bad {
        c.plan.items = before;
        c.replan().map_err(|e| e.to_string())?;
        return Err(e);
    }
    c.audit_as(cx.actor, "tool_write", Some(format!("define again {id}")), None, "ok");
    let fell: Vec<u32> = c.plan.items.iter().zip(&before).filter(|(n, o)| o.checked && !n.checked).map(|(n, _)| n.id).collect();
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(id));
    o.put("replaced", &json!(true));
    if !fell.is_empty() {
        // items that named a parameter or type the new definition no longer has
        o.put("unticked", &json!(fell));
    }
    Ok(o.finish().into())
}

/// One more key at the end of a JSON reply object.
fn add_key(done: &mut Done, key: &str, v: J) {
    let t = done.reply.text.trim_end();
    if let Some(head) = t.strip_suffix('}') {
        let sep = if head.trim_end().ends_with('{') { "" } else { "," };
        done.reply.text = format!("{head}{sep}{}:{v}}}", json!(key));
    }
}

/// The call's `level` goes to each solid, mass, member or plate operation without `level`, so a
/// model names the level once instead of on every operation.
fn default_level(ops: &mut [J], level: &J) {
    if level.is_null() {
        return;
    }
    for op in ops {
        let solid = matches!(op["action"].as_str(), Some("solid" | "mass" | "member" | "plate"));
        // a surface always stands on a level: a null one is the call's too
        let surface = matches!(op["action"].as_str(), Some("freeform" | "gridshell"));
        if let (true, Some(m)) = (solid || surface, op.as_object_mut()) {
            match m.get_mut("level") {
                Some(l) if surface && l.is_null() => *l = level.clone(),
                Some(_) => {}
                None => {
                    m.insert("level".into(), level.clone());
                }
            }
        }
    }
}

fn create_geometry(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let mut ops = a["ops"].as_array().ok_or("ops must be a list")?.clone();
    default_level(&mut ops, &a["level"]);
    super::geo_tools::check_ops(1, &ops)?;
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(ops.len() as u32, item);
    let created: Vec<String> = super::geo_tools::geo_ops(slot0, &ops)?
        .iter()
        .enumerate()
        .filter_map(|(i, o)| match o {
            ddc_ops::Op::Geometry(g) => Some(format!("{}:n{}", g.made_cat()?.key(), slot0 + i as u32)),
            _ => None,
        })
        .collect();
    let added =
        c.add_item(title_of(a), why_of(a), PlanOp::Geometry { slot0, ops }, cx.actor)?;
    Ok(reply(c, &added_of(added, created)))
}

/// How many variants a `run_generator` call asks for.
pub(super) fn variants_of(a: &J) -> u64 {
    a["variants"].as_u64().unwrap_or(DEFAULT_VARIANTS).clamp(1, 3)
}

fn run_generator(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = a["id"].as_str().ok_or("id must be text")?.to_string();
    let g = *c
        .gens
        .iter()
        .find(|g| g.id() == id)
        .ok_or_else(|| {
            CmdError::wire(ErrorCode::NotFound, format!("no generator {}", fmt::text(&id)))
        })?;
    let n = variants_of(a);
    let params = a["params"].clone();
    let mut variants: Vec<VariantInfo> = vec![];
    let mut slots_needed = 0;
    let mut last_err = None;
    let mut built: Vec<GenOut> = vec![];
    for seed in 1..=n {
        // a build cannot be interrupted, so the next one is not started for nothing
        if cx.cancel.is_cancelled() || c.stop.is_cancelled() {
            return Err(CmdError::wire(ErrorCode::Cancelled, "cancelled"));
        }
        let (built_now, build_ms) = super::gen_wait::take(c, &id, &params, seed)
            .unwrap_or_else(|| super::gen_wait::build(g, &params, seed));
        match built_now {
            Ok(result) => {
                // the same result under another criterion is no choice at all
                if built.contains(&result) {
                    continue;
                }
                let metrics: Vec<(String, f64)> = match &result {
                    GenOut::Layout(l) => {
                        slots_needed = slots_needed.max(super::gen_map::slot_count(l));
                        l.metrics.iter().map(|m| (m.0.to_string(), m.1)).collect()
                    }
                    GenOut::Family { def } => ddc_gen::family_metrics(def)
                        .into_iter()
                        .map(|m| (m.0.to_string(), m.1))
                        .collect(),
                    GenOut::Steel { metrics, hall, .. } => {
                        if let Some(h) = hall {
                            slots_needed = slots_needed.max(super::gen_map::hall_slots(h));
                        }
                        metrics.iter().map(|m| (m.0.to_string(), m.1)).collect()
                    }
                };
                let criterion = g
                    .variants()
                    .get(seed as usize - 1)
                    .copied()
                    .unwrap_or_default()
                    .to_string();
                variants.push(VariantInfo {
                    id: seed as u32 - 1,
                    seed,
                    criterion,
                    metrics,
                    build_ms,
                    audit: None,
                });
                built.push(result);
            }
            Err(e) => last_err = Some(e),
        }
    }
    let Some(first) = variants.first().cloned() else {
        // a parameter or a layout the generator cannot build is the call's arguments, not an
        // editor fault: uncoded it read as "the tool failed inside the editor" (seen live)
        let why = last_err.unwrap_or_else(|| "no variant".to_string());
        return Err(CmdError::wire(ErrorCode::InvalidArgs, format!("params: {why}")));
    };
    let item = c.next_item_id();
    let slot0 = c.plan.reserve_slots(slots_needed, item);
    let op = PlanOp::Generate {
        id: id.clone(),
        params,
        seed: first.seed,
        level: c.view.level,
        slot0,
    };
    let added = c.add_item(fmt::text(&id), why_of(a), op, cx.actor)?;
    let count = variants.len();
    let metrics: Vec<J> = variants
        .iter()
        .map(|v| json!({"variant": v.id, "criterion": v.criterion, "metrics": v.metrics}))
        .collect();
    c.plan.variants = variants;
    c.plan.variant = first.id;
    let mut o = Out::new(c.max_chars);
    o.put("item", &json!(added.0));
    o.put(
        "changes",
        &json!({"created": added.1 .0, "changed": added.1 .1, "deleted": added.1 .2}),
    );
    o.put("variants", &json!(count));
    o.put("note", &json!(ddc_gen::SCHEMATIC_NOTE));
    o.list("metrics", &metrics);
    if let Some(GenOut::Steel { why, .. }) = built.first() {
        let why: Vec<J> = why.iter().map(|w| w.to_json()).collect();
        if !why.is_empty() {
            o.list("why", &why);
        }
    }
    Ok(o.finish().into())
}

fn generate_options(c: &mut Core, a: &J, _: &CallCx<'_>) -> Result<Done, String> {
    super::options_gen::handle(c, a)
}

/// Recipes are outside undo and the copy goes to `_archive`, so nothing here needs a changeset.
/// The row stays, marked rejected: the same function as the Options tab Discard.
fn discard_option(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = a["id"].as_i64().ok_or("id must be a whole number")?;
    let (_, session_dir) = c.option_paths()?;
    let (dir, db) = super::options_keep::locate(&session_dir);
    if !db.is_file() {
        let why = format!("no option {id}: call list_options");
        return Err(CmdError::wire(ErrorCode::NotFound, why));
    }
    let store = ddc_model::OptionStore::open(&db).map_err(|e| e.to_string())?;
    let moved = super::options_keep::discard(&store, Some(&dir), id)?;
    c.audit_as(
        cx.actor,
        "tool_write",
        Some(format!("discard option {id}")),
        None,
        "ok",
    );
    let mut o = Out::new(c.max_chars);
    o.put("option", &json!(id));
    o.put("status", &json!("rejected"));
    o.put("archived_copy", &json!(moved.is_some()));
    Ok(o.finish().into())
}

fn apply_fix(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if a["system"].is_string() {
        return apply_fix_group(c, a, cx);
    }
    let ids = a["findings"].as_array().ok_or("findings must be a list, or give system")?;
    if a["all_like"].as_bool() == Some(true) {
        return apply_fix_like(c, a, ids, cx);
    }
    let mut done = vec![];
    let mut failed: Vec<(&str, CmdError)> = vec![];
    for v in ids {
        let id = v.as_str().ok_or("findings must be text")?;
        if cx.cancel.is_cancelled() {
            failed.push((id, CmdError::new(ErrorCode::Cancelled, "cancelled")));
            continue;
        }
        let found: Option<FindingRef> = c.findings.get(id).cloned();
        let Some(f) = found else {
            let unknown = "unknown finding: call run_checks";
            failed.push((id, CmdError::new(ErrorCode::NotFound, unknown)));
            continue;
        };
        let title = fmt::text(&format!("{}: {}", f.rule, id));
        match c.add_item(title, why_of(a), PlanOp::Fix(f), cx.actor) {
            Ok((item, counts)) => done.push(json!({"finding": id, "item": item, "created": counts.0, "changed": counts.1, "deleted": counts.2})),
            Err(why) => failed.push((id, CmdError::from_text(&why))),
        }
    }
    // nothing became an item: the first failure's code and words, with the finding named
    if done.is_empty() {
        let Some((id, e)) = failed.first() else {
            return Err(CmdError::wire(ErrorCode::InvalidArgs, "findings is empty"));
        };
        let why = format!("finding {}: {}", fmt::text(id), e.message);
        return Err(CmdError::wire(e.code, why));
    }
    let failed: Vec<J> = failed
        .iter()
        .map(|(id, e)| json!({"finding": id, "why": e.message, "code": e.code.as_str()}))
        .collect();
    let mut o = Out::new(c.max_chars);
    o.list("items", &done);
    o.list("failed", &failed);
    Ok(o.finish().into())
}

/// Gap between runs of a bulk jog, as the `clashes` rule's own fixes.
const BULK_GAP: f64 = 0.05;
/// Reasons listed per skipped crossing; the rest are counted.
const BULK_REASONS: usize = 10;

/// One finding stands for its group (same system x same element type): every crossing of the
/// group becomes one plan item, one undo step; `preview` only counts.
fn apply_fix_like(c: &mut Core, a: &J, ids: &[J], cx: &CallCx<'_>) -> Result<Done, String> {
    let [v] = ids else {
        return Err(CmdError::wire(ErrorCode::InvalidArgs, "all_like takes exactly one finding"));
    };
    let id = v.as_str().ok_or("findings must be text")?;
    let f = c.findings.get(id).cloned().ok_or_else(|| {
        CmdError::wire(ErrorCode::NotFound, format!("finding {}: unknown finding: call run_checks", fmt::text(id)))
    })?;
    let ([ea, eb], "clashes") = (f.elements.as_slice(), f.rule.as_str()) else {
        return Err(CmdError::wire(ErrorCode::InvalidArgs, "all_like works for clash findings only"));
    };
    let m = &c.ed.model;
    let (ka, kb) = (m.clash_key_of(ea).map_err(|e| e.to_string())?, m.clash_key_of(eb).map_err(|e| e.to_string())?);
    let key = m.clash_group_key(&ka, &kb).map_err(|e| e.to_string())?;
    plan_group(c, a, key, id, cx)
}

/// "Every crossing of system X through type Y" (or "x system Z") by names, as one plan item.
fn apply_fix_group(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let named = a["findings"].as_array().is_some_and(|f| !f.is_empty()) || a["all_like"].as_bool() == Some(true);
    if named {
        return Err(CmdError::wire(ErrorCode::InvalidArgs, "give findings or system, not both"));
    }
    let system = a["system"].as_str().unwrap_or_default();
    let key = c
        .ed
        .model
        .clash_group_named(system, a["category"].as_str(), a["through"].as_str(), a["with"].as_str())
        .map_err(|e| CmdError::wire(ErrorCode::InvalidArgs, fmt::text(&e.to_string())))?;
    plan_group(c, a, key, "", cx)
}

/// Preview or plan one bulk fix of a clash group; `id` is the finding it came from, if any.
fn plan_group(c: &mut Core, a: &J, key: ddc_model::ClashGroupKey, id: &str, cx: &CallCx<'_>) -> Result<Done, String> {
    let m = &c.ed.model;
    let host = [&key.a.cat, &key.b.cat].iter().any(|c| *c == "wall" || *c == "slab");
    let mode = match a["mode"].as_str() {
        Some(t) => ddc_model::BulkMode::parse(t).ok_or("mode must be sleeve, jog, jog_up or jog_down")?,
        None if host => ddc_model::BulkMode::Sleeve,
        None => ddc_model::BulkMode::Jog,
    };
    // a sleeve takes its clearance from the rule alone
    let gap = if mode == ddc_model::BulkMode::Sleeve { 0.0 } else { BULK_GAP };
    let side = |s: &ddc_model::GroupSide| -> String {
        match m.clash_side_name(s).ok().flatten() {
            Some(n) => format!("{} {}", s.cat, fmt::text(&n)),
            None => s.cat.clone(),
        }
    };
    let group = format!("{} x {}", side(&key.a), side(&key.b));
    let r = m.clash_bulk_preview(&key, mode, gap).map_err(|e| e.to_string())?;
    let skipped: Vec<J> = r
        .skipped
        .iter()
        .take(BULK_REASONS)
        .map(|(x, y, why)| json!({"a": format!("{} {}", x.0, x.1), "b": format!("{} {}", y.0, y.1), "why": fmt::text(why)}))
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("group", &json!(group));
    let rule = match mode {
        ddc_model::BulkMode::Sleeve => Some(format!(
            "sleeve clearance 25 mm around pipes up to DN50, else 50 mm; sizes rounded up to {} mm",
            (ddc_model::SLEEVE_STEP * 1000.0).round()
        )),
        ddc_model::BulkMode::Jog => Some(format!("gives way: {}; inside the ceiling void", ddc_model::GIVE_WAY)),
        _ => None,
    };
    if let Some(rule) = rule {
        o.put("rule", &json!(rule));
    }
    o.put("found", &json!(r.found));
    o.put("fixable", &json!(r.fixed));
    o.put("skipped", &json!(r.skipped.len()));
    o.list("reasons", &skipped);
    if a["preview"].as_bool() == Some(true) {
        o.put("status", &json!("preview: nothing changed"));
        return Ok(o.finish().into());
    }
    if r.fixed == 0 {
        let why = r.skipped.first().map_or("no crossings left".to_string(), |s| s.2.clone());
        return Err(CmdError::wire(ErrorCode::NoEffect, format!("{group}: nothing to fix: {}", fmt::text(&why))));
    }
    let mut elements: Vec<ddc_model::ElKey> = vec![];
    for h in m.clash_group_hits(&key).map_err(|e| e.to_string())? {
        for k in [h.a, h.b] {
            let k = ddc_model::clash_model_key(&k);
            if !elements.contains(&k) {
                elements.push(k);
            }
        }
    }
    let fix = ddc_model::checks::Fix::Clash(ddc_model::ClashFix::Bulk { key, mode, gap });
    let id = if id.is_empty() { group.clone() } else { id.to_string() };
    let op = PlanOp::Fix(FindingRef { id, rule: "clash_bulk".into(), key: group.clone(), elements, fix });
    let title = fmt::text(&format!("{group}: {} of {}", r.fixed, r.found));
    let (item, counts) = c.add_item(title, why_of(a), op, cx.actor).map_err(|e| e.to_string())?;
    o.put("item", &json!(item));
    o.put("created", &json!(counts.0));
    o.put("changed", &json!(counts.1));
    Ok(o.finish().into())
}

/// Saving waits for the person's confirmation; the scratch copy gets the rule now, outside its
/// journal so a replan keeps it, and `run_checks` can try it in this conversation.
fn define_rule(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let agent = cx.actor.starts_with(crate::ai::session::ACTOR_PREFIX);
    if agent && c.group_open(cx.actor) {
        return Err("a rule waits for its own card, so it cannot be part of a changeset".to_string());
    }
    let text = a["text"].as_str().ok_or("text must be text")?.to_string();
    let mut raw = a["rule"].clone();
    if !raw.is_object() {
        return Err("rule must be an object".to_string());
    }
    raw["source_text"] = J::String(fmt::clip(&text, 400));
    let pack = J::Array(vec![raw]).to_string();
    // a definition the rule engine rejects is the model's argument, not an editor fault
    let rule = ddc_model::checks::load_pack(&pack)
        .map_err(|e| match e {
            ddc_model::Error::Invalid(m) => format!("args.rule: {m}"),
            e => e.to_string(),
        })?
        .into_iter()
        .next()
        .ok_or("no rule")?;
    c.ed.model.save_rule_in_copy(&rule).map_err(|e| e.to_string())?;
    let id = rule.id.clone();
    c.audit_as(
        cx.actor,
        "tool_write",
        Some(format!("rule {}", fmt::text(&id))),
        None,
        "ok",
    );
    // whoever asked, the person saves it: an agent's rule waits like its other writes
    c.send(FromWorker::RuleDraft { rule, text });
    let saved = false;
    let mut o = Out::new(c.max_chars);
    o.put("rule", &json!(id));
    o.put(
        "status",
        &json!(if saved {
            "saved"
        } else {
            "awaiting_confirmation"
        }),
    );
    if !saved {
        o.put("note", &json!(crate::ai::session::AWAITING_CARD_SAVE));
    }
    Ok(o.finish().into())
}

/// The person confirms a card before anything is saved, whoever asked; the card's Save writes it
/// through `remarks::apply`, as the issues window does. The draft carries the linked elements and
/// no camera.
fn create_issue(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let title = title_of(a);
    if title.trim().is_empty() {
        return Err("title must not be empty".to_string());
    }
    let mut t = ddc_model::Topic::new(&title);
    t.description = a["description"]
        .as_str()
        .map(|d| fmt::clip(d.trim(), 4000))
        .unwrap_or_default();
    if let Some(p) = a["priority"].as_str() {
        if !ddc_model::TOPIC_PRIORITIES.contains(&p) {
            return Err(format!("unknown priority: {}", fmt::text(p)));
        }
        t.priority = p.to_string();
    }
    t.assignee = fmt::text(a["assignee"].as_str().unwrap_or_default());
    if let Some(d) = a["due"].as_str() {
        t.bcf.due = ddc_model::topic_normalize_due(d.trim())
            .map_err(|_| format!("due must be a date like 2026-12-31, got {}", fmt::text(d)))?;
    }
    if let Some(st) = a["status"].as_str() {
        if !ddc_model::TOPIC_STATUSES.contains(&st) {
            return Err(format!("unknown status: {}", fmt::text(st)));
        }
        t.status = st.to_string();
    }
    t.source = "ai".to_string();
    t.author = cx.actor.to_string();
    let mut refs: Vec<ElRef> = vec![];
    for r in a["refs"].as_array().into_iter().flatten() {
        refs.extend(ElRef::parse_many(r.as_str().ok_or("refs must be text")?).map_err(|e| e.0)?);
    }
    if a["selection"].as_bool() == Some(true) {
        refs.extend(c.selection_keys().iter().map(|k| ElRef {
            cat: k.cat.to_string(),
            id: plan::IdOrNew::Id(k.id),
        }));
    }
    for r in refs {
        let plan::IdOrNew::Id(id) = r.id else {
            return Err("an issue can only link elements that already exist".to_string());
        };
        let table = super::sets::table_of(&r.cat).to_string();
        if table.is_empty() || !c.ed.model.topic_elem_alive(&table, id) {
            let gone = format!("no element {}", fmt::text(&format!("{}:{id}", r.cat)));
            return Err(CmdError::wire(ErrorCode::NotFound, gone));
        }
        if !t.elements.iter().any(|e| e.table == table && e.id == id) {
            t.elements.push(ddc_model::TopicElem::local(&table, id));
        }
    }
    let n = t.elements.len();
    c.audit_as(
        cx.actor,
        "tool_write",
        Some(format!("issue {}", fmt::clip(&t.title, 60))),
        None,
        "ok",
    );
    c.send(FromWorker::IssueDraft(Box::new(t)));
    let mut o = Out::new(c.max_chars);
    o.put("elements", &json!(n));
    o.put("status", &json!("awaiting_confirmation"));
    o.put("note", &json!(crate::ai::session::AWAITING_CARD_SAVE));
    Ok(o.finish().into())
}

/// Rows of `load_requirements` as the cells of a book row.
fn req_texts(rows: &[J]) -> Vec<ddc_model::checks::ReqText> {
    let s = |r: &J, k: &str| r[k].as_str().unwrap_or_default().to_string();
    rows.iter()
        .map(|r| ddc_model::checks::ReqText {
            cat: s(r, "category"),
            level: s(r, "level"),
            type_name: s(r, "type"),
            phase: s(r, "phase"),
            param: s(r, "parameter"),
            required: s(r, "required"),
            kind: s(r, "rule"),
            value: s(r, "value"),
            unit: s(r, "unit"),
        })
        .collect()
}

#[cfg(windows)]
const NOT_LOCAL: &str = "path must be a file on this computer: a drive path such as \
    C:\\work\\book.xlsx on a local disk, or a name inside the project folder; not a network, \
    device or stream path";
#[cfg(not(windows))]
const NOT_LOCAL: &str = "path must be a file inside the project folder or the home folder, \
    with no '..' steps";
const UNSAVED: &str = "a relative path is read from the project's folder, and this project \
    is not saved yet: save it first or give the full path";

/// A file path an agent names, as an allowlist; relative names are read from the folder of the
/// saved project file `project`, never from the process's working folder. On Windows: `X:\...`
/// on a local fixed drive, or relative inside the project folder. Anything else may make the
/// system connect out and send the person's credentials (`\\host\share`, `\??\UNC\...`, a mapped
/// network drive, a link that leads to a share) or reach a device (`\\.\`, `NUL`) or a stream.
/// Elsewhere: a path that resolves inside the project folder or the home folder.
pub(super) fn local_file_arg(
    p: &str,
    project: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, String> {
    let base = project.and_then(std::path::Path::parent).filter(|d| !d.as_os_str().is_empty());
    resolve_arg(p, base)
}

#[cfg(windows)]
fn resolve_arg(p: &str, base: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    path_shape(p).and_then(|shape| resolve_local(p, shape, base))
}

#[cfg(not(windows))]
fn resolve_arg(p: &str, base: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    resolve_posix(p, base, home.as_deref())
}

/// The rules off Windows: no control characters, no `..` step; a relative path joins the
/// project folder; the resolved path (links followed) lies in the project folder or `home`.
#[cfg(not(windows))]
fn resolve_posix(
    p: &str,
    base: Option<&std::path::Path>,
    home: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, String> {
    use std::path::{Component, Path};
    let bad = || NOT_LOCAL.to_string();
    if p.is_empty() || p.chars().any(char::is_control) || p.contains("://") {
        return Err(bad());
    }
    let path = Path::new(p);
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(bad());
    }
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.ok_or_else(|| UNSAVED.to_string())?.join(path)
    };
    let canon = std::fs::canonicalize(&full).map_err(|e| format!("cannot open {}: {e}", fmt::text(p)))?;
    let inside = |root: Option<&Path>| {
        root.and_then(|r| std::fs::canonicalize(r).ok()).is_some_and(|r| canon.starts_with(r))
    };
    let ok = if path.is_absolute() { inside(base) || inside(home) } else { inside(base) };
    if ok {
        Ok(canon)
    } else {
        Err(bad())
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Drive,
    Relative,
}

/// The lexical half of [`local_file_arg`] on Windows: a path
/// that starts with a separator (`\\?\`, `\\.\`, `\??\`, UNC, rooted) is refused, so is a colon
/// past `X:` (drive-relative `C:foo`, alternate data stream), `..`, and a reserved device name.
#[cfg(windows)]
fn path_shape(p: &str) -> Result<Shape, String> {
    let bad = || Err(NOT_LOCAL.to_string());
    if p.is_empty() || p.chars().any(char::is_control) {
        return bad();
    }
    let sep = |x: char| x == '\\' || x == '/';
    let b = p.as_bytes();
    let (shape, rest) = if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && sep(b[2] as char) {
        (Shape::Drive, &p[3..])
    } else if p.starts_with(sep) {
        return bad();
    } else {
        (Shape::Relative, p)
    };
    if rest.contains(':') {
        return bad();
    }
    for part in rest.split(sep) {
        // the system drops trailing dots and spaces: `.. ` and `...` walk up like `..`
        let dots = !part.is_empty() && part.trim_end_matches(['.', ' ']).is_empty();
        if (dots && part != ".") || reserved_device(part) {
            return bad();
        }
    }
    Ok(shape)
}

/// `CON`, `NUL`, `COM1`, `lpt2.txt`, `aux .xlsx`: names that open a device in any folder.
#[cfg(windows)]
fn reserved_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    let numbered = |pre: &str| {
        stem.strip_prefix(pre).is_some_and(|d| {
            let mut c = d.chars();
            matches!((c.next(), c.next()), (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None))
        })
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
        || numbered("COM")
        || numbered("LPT")
}

/// `X:\` of a drive-absolute path, also behind a `\\?\` prefix; None for anything else.
#[cfg(windows)]
fn drive_root(s: &str) -> Option<String> {
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/'))
        .then(|| format!("{}:\\", b[0] as char))
}

/// Only `DRIVE_FIXED` (3) passes: `DRIVE_REMOTE` (4, a mapped share), removable, optical, RAM
/// and missing drives are refused. Asks the drive letter only, nothing on the drive is opened.
#[cfg(windows)]
fn fixed_drive(root: &str) -> Result<(), String> {
    const DRIVE_FIXED: u32 = 3;
    let w: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `w` is a NUL-terminated UTF-16 string that outlives the call.
    let t = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w.as_ptr()) };
    if t == DRIVE_FIXED {
        Ok(())
    } else {
        Err(NOT_LOCAL.to_string())
    }
}

/// Walks `full` part by part without following links: each link's target is read, not opened,
/// and has to be a fixed drive path or relative, so no step reaches a share before it is known.
#[cfg(windows)]
fn follow_links(full: &str) -> Result<std::path::PathBuf, String> {
    let bad = || NOT_LOCAL.to_string();
    let parts = |s: &str| -> Vec<String> {
        s.split(['\\', '/']).filter(|x| !x.is_empty()).rev().map(str::to_string).collect()
    };
    let root = drive_root(full).ok_or_else(bad)?;
    fixed_drive(&root)?;
    let mut at = std::path::PathBuf::from(&root);
    let mut todo = parts(&full.strip_prefix(r"\\?\").unwrap_or(full)[3..]);
    let mut hops = 0;
    while let Some(part) = todo.pop() {
        match part.as_str() {
            "." => continue,
            ".." => {
                at.pop();
                continue;
            }
            _ => {}
        }
        let next = at.join(&part);
        let link = std::fs::symlink_metadata(&next).is_ok_and(|m| m.file_type().is_symlink());
        if !link {
            at = next;
            continue;
        }
        hops += 1;
        if hops > 32 {
            return Err(bad());
        }
        let target = std::fs::read_link(&next).map_err(|_| bad())?;
        let t = target.to_string_lossy().into_owned();
        if let Some(r) = drive_root(&t) {
            fixed_drive(&r)?;
            at = std::path::PathBuf::from(&r);
            let rest = t.strip_prefix(r"\\?\").unwrap_or(&t);
            todo.extend(parts(&rest[3..]));
        } else if !t.starts_with(['\\', '/']) && !t.contains(':') {
            todo.extend(parts(&t));
        } else {
            return Err(bad());
        }
    }
    Ok(at)
}

/// `base`: the project folder (None: not saved yet, so a relative path is refused).
#[cfg(windows)]
fn resolve_local(
    p: &str,
    shape: Shape,
    base: Option<&std::path::Path>,
) -> Result<std::path::PathBuf, String> {
    let base_s = match (shape, base) {
        (Shape::Relative, None) => return Err(UNSAVED.into()),
        (_, b) => b.map(|b| b.to_string_lossy().into_owned()),
    };
    let full = match (shape, &base_s) {
        (Shape::Relative, Some(b)) => format!("{}\\{p}", b.trim_end_matches(['\\', '/'])),
        _ => p.to_string(),
    };
    let real = follow_links(&full)?;
    let canon = std::fs::canonicalize(&real).map_err(|e| format!("cannot open {}: {e}", fmt::text(p)))?;
    // the final path is checked again: it must still be a fixed drive path, not `\\?\UNC\...`
    let root = drive_root(&canon.to_string_lossy()).ok_or_else(|| NOT_LOCAL.to_string())?;
    fixed_drive(&root)?;
    if let (Shape::Relative, Some(b)) = (shape, &base_s) {
        // a project on a share has no local folder to read relative names from
        let home = std::fs::canonicalize(follow_links(b)?).map_err(|e| format!("no project folder: {e}"))?;
        if !canon.starts_with(&home) {
            return Err("a relative path must stay inside the project folder".into());
        }
    }
    Ok(canon)
}

fn load_requirements(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    use super::reqbook::{self, Refusal};
    use ddc_io::requirements::{read_requirements, read_texts, BookError};
    let agent = cx.actor.starts_with(crate::ai::session::ACTOR_PREFIX);
    if agent && c.group_open(cx.actor) {
        return Err("requirements are not an undo step, so they cannot join a changeset".into());
    }
    let vocab = reqbook::vocab(&ddc_ui::Catalog::new(ddc_ui::Lang::En));
    let (book, source) = match (a["path"].as_str(), a["rows"].as_array()) {
        (Some(p), None) => {
            if !p.to_ascii_lowercase().ends_with(".xlsx") {
                return Err("path must name a .xlsx workbook".into());
            }
            let path = local_file_arg(p, c.project_file().as_deref())?;
            let b = read_requirements(&path, &vocab, a["sheet"].as_str()).map_err(|e| match e {
                BookError::NoSheet => "no sheet has the requirement columns".to_string(),
                BookError::Read(s) => format!("cannot read the workbook: {}", fmt::text(&s)),
            })?;
            let name: String =
                path.file_name().map_or_else(|| p.into(), |n| n.to_string_lossy().into());
            (b, name)
        }
        (None, Some(rows)) => (read_texts("rows", &req_texts(rows), &vocab), "rows".to_string()),
        _ => return Err("give either path or rows".into()),
    };
    let rules = match reqbook::rules_from_book(&c.ed.model, &book) {
        Ok(r) => r,
        Err(Refusal::Rows(errs)) => {
            let list: Vec<J> = errs
                .iter()
                .map(|e| {
                    json!({
                        "sheet": e.sheet, "row": e.row, "col": e.col,
                        "field": e.field.key(), "code": e.code, "value": fmt::text(&e.arg),
                    })
                })
                .collect();
            let mut o = Out::new(c.max_chars);
            o.put("status", &json!("refused"));
            let all = book.rows.len() + book.errors.len();
            o.put("refused", &json!(format!("{} of {all} rows", errs.len())));
            o.put("note", &json!("Nothing was loaded: fix every listed cell, then load again."));
            o.list("errors", &list);
            return Ok(o.finish().into());
        }
        Err(Refusal::Empty) => return Err("no requirement rows".into()),
        Err(Refusal::NoSheet) => return Err("no sheet has the requirement columns".into()),
        Err(Refusal::Read(s)) => return Err(fmt::text(&s)),
    };
    c.ed.model.save_requirements_in_copy(&rules).map_err(|e| e.to_string())?;
    c.audit_as(
        cx.actor,
        "tool_write",
        Some(format!("requirements {} from {}", rules.len(), fmt::text(&source))),
        None,
        "ok",
    );
    let mut per: Vec<(String, usize)> = vec![];
    for r in &rules {
        let k = r.scope.cats.first().cloned().unwrap_or_default();
        match per.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => per.push((k, 1)),
        }
    }
    let n = rules.len();
    c.send(FromWorker::Req(super::session::ReqOffer::Draft { rules, source }));
    let mut o = Out::new(c.max_chars);
    o.put("requirements", &json!(n));
    let cats: Vec<J> = per.iter().map(|x| json!({"cat": x.0, "n": x.1})).collect();
    o.put("categories", &json!(cats));
    o.put("status", &json!("awaiting_confirmation"));
    o.put("note", &json!(crate::ai::session::AWAITING_CARD_SAVE));
    Ok(o.finish().into())
}

fn drop_item(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let id = a["item"]
        .as_i64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or("item must be a number")?;
    let before = c.plan.items.len();
    c.plan.items.retain(|i| i.id != id);
    if c.plan.items.len() == before {
        return Err(CmdError::wire(ErrorCode::NotFound, format!("no item {id}")));
    }
    c.audit_as(
        cx.actor,
        "tool_write",
        Some(format!("drop {id}")),
        None,
        "ok",
    );
    c.replan().map_err(|e| e.to_string())?;
    let unticked: Vec<u32> = c
        .plan
        .items
        .iter()
        .filter(|i| !i.checked)
        .map(|i| i.id)
        .collect();
    let mut o = Out::new(c.max_chars);
    o.put("dropped", &json!(id));
    o.put("items", &json!(c.plan.items.len()));
    o.put("unticked", &json!(unticked));
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn sec_agent_paths_refuse_network_and_device_paths() {
        for bad in [
            r"\\evil.host\share\book.xlsx",
            "//evil.host/share/book.xlsx",
            r"\/evil.host\share\a.ddc",
            r"\\?\UNC\evil.host\s\a.ddc",
            r"\\?\C:\work\a.ddc",
            r"\\.\PhysicalDrive0",
            r"\??\UNC\evil.host\share\a.xlsx",
            r"\??\GLOBALROOT\Device\Mup\evil.host\s\a.ddc",
            r"\??\C:\work\a.xlsx",
            r"\work\a.xlsx",
            "/home/me/a.ddc",
            "C:foo.xlsx",
            r"C:..\a.xlsx",
            r"C:\work\a.xlsx:evil",
            r"a.xlsx:Zone.Identifier",
            r"C:\work\..\..\a.ddc",
            r"..\a.ddc",
            r"sub\... \a.ddc",
            r"C:\work\NUL",
            r"C:\work\nul.xlsx",
            r"con .ddc",
            r"C:\work\COM1.xlsx",
            "LPT\u{b9}.ddc",
            "CONOUT$",
            "file://evil.host/a.xlsx",
            "a\u{0}.xlsx",
            "",
        ] {
            assert!(path_shape(bad).is_err(), "{bad}");
            let project = std::env::temp_dir().join("p.ddc");
            assert!(local_file_arg(bad, Some(project.as_path())).is_err(), "{bad}");
        }
        for (ok, shape) in [
            (r"C:\Users\me\req.xlsx", Shape::Drive),
            ("D:/work/House.ddc", Shape::Drive),
            ("req.xlsx", Shape::Relative),
            (r".\sub\console.xlsx", Shape::Relative),
            (r"C:\work\COM10.xlsx", Shape::Drive),
        ] {
            assert_eq!(path_shape(ok), Ok(shape), "{ok}");
        }
        assert_eq!(drive_root(r"\\?\c:\a").as_deref(), Some(r"c:\"));
        assert_eq!(drive_root(r"\\?\UNC\h\s"), None);
    }

    /// The resolved path: a real local file passes, as drive path and as relative name; a drive
    /// that is not a local fixed disk and a link that leads to a share do not.
    #[cfg(windows)]
    #[test]
    fn sec_agent_paths_resolve_to_local_fixed_drives_only() {
        let dir = std::env::temp_dir().join(format!("ddc-sec-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let home = dir.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let f = dir.join("req.xlsx");
        std::fs::write(&f, b"x").unwrap();
        let abs = format!(r"{home}\req.xlsx");
        if fixed_drive(&abs[..3]).is_ok() {
            let base = Some(std::path::Path::new(&home));
            assert_eq!(resolve_local(&abs, Shape::Drive, base).unwrap(), f);
            assert_eq!(resolve_local("req.xlsx", Shape::Relative, base).unwrap(), f);
            // relative names come from the project file's folder, not the process's
            let project = dir.join("House.ddc");
            assert_eq!(local_file_arg("req.xlsx", Some(project.as_path())).unwrap(), f);
            assert_eq!(local_file_arg(&abs, None).unwrap(), f, "a full path needs no project");
            let e = local_file_arg("req.xlsx", None).unwrap_err();
            assert!(e.contains("not saved"), "{e}");
            // a link to a share is refused from its target text, never opened
            let link = dir.join("share");
            let _ = std::fs::remove_dir(&link);
            if std::os::windows::fs::symlink_dir(r"\\evil.invalid\s", &link).is_ok() {
                let via = format!(r"{home}\share\a.xlsx");
                assert!(resolve_local(&via, Shape::Drive, base).is_err());
                assert!(resolve_local(r"share\a.xlsx", Shape::Relative, base).is_err());
                let _ = std::fs::remove_dir(&link);
            }
        }
        // a letter with no fixed disk behind it (unused, remote or removable)
        let none = ('D'..='Z').map(|c| format!(r"{c}:\")).find(|r| fixed_drive(r).is_err());
        if let Some(r) = none {
            let p = format!(r"{r}work\a.xlsx");
            assert!(resolve_local(&p, Shape::Drive, Some(std::path::Path::new(&home))).is_err(), "{p}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Off Windows: inside the project folder or home only, no `..`, relative needs a project.
    #[cfg(not(windows))]
    #[test]
    fn sec_agent_paths_stay_in_project_or_home() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ddc-sec-posix-{}", std::process::id()));
        let (proj, home, other) = (root.join("proj"), root.join("home"), root.join("other"));
        for d in [&proj, &home, &other] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("a.xlsx"), b"x").unwrap();
        }
        let (pb, hb) = (Some(proj.as_path()), Some(home.as_path()));
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert_eq!(resolve_posix("a.xlsx", pb, hb).unwrap(), proj.join("a.xlsx"));
        assert_eq!(resolve_posix(&s(&home.join("a.xlsx")), pb, hb).unwrap(), home.join("a.xlsx"));
        assert!(resolve_posix(&s(&proj.join("a.xlsx")), None, hb).is_err(), "outside home");
        assert!(resolve_posix("a.xlsx", None, hb).unwrap_err().contains("not saved"));
        for bad in [
            s(&other.join("a.xlsx")),
            "../other/a.xlsx".to_string(),
            format!("{}/../other/a.xlsx", s(&proj)),
            "/etc/passwd".to_string(),
            "a\u{0}.xlsx".to_string(),
            String::new(),
        ] {
            assert!(resolve_posix(&bad, pb, hb).is_err(), "{bad}");
        }
        // a link out of the project folder is judged by where it leads
        let link = proj.join("out");
        if std::os::unix::fs::symlink(&other, &link).is_ok() {
            assert!(resolve_posix("out/a.xlsx", pb, hb).is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Off Windows: a file in the shared temp folder or a system file is refused.
    #[cfg(not(windows))]
    #[test]
    fn agent_path_outside_project_and_home_is_refused() {
        let f = std::env::temp_dir().join(format!("ddc-refuse-{}.ddc", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        let tmp_refused = local_file_arg(&f.to_string_lossy(), None).is_err();
        let _ = std::fs::remove_file(&f);
        assert!(tmp_refused);
        assert!(local_file_arg("/etc/passwd", None).is_err());
    }

    #[test]
    fn the_call_level_fills_only_solids_without_one() {
        let lvl = json!({"by": "id", "cat": "level", "id": 3});
        let own = json!({"by": "id", "cat": "level", "id": 9});
        let mut ops = vec![
            json!({"action": "solid"}),
            json!({"action": "mass", "level": own}),
            json!({"action": "solid", "level": null}),
            json!({"op": "pattern", "of": 0}),
        ];
        default_level(&mut ops, &lvl);
        assert_eq!(ops[0]["level"], lvl);
        assert_eq!(ops[1]["level"], own, "an operation's own level wins");
        assert!(ops[2]["level"].is_null(), "an explicit null stays");
        assert!(ops[3].get("level").is_none(), "other operations are not given one");
        let mut same = ops.clone();
        default_level(&mut same, &J::Null);
        assert_eq!(same, ops);
    }

    #[test]
    fn a_surface_without_a_level_stands_on_the_call_level() {
        let lvl = json!({"by": "name", "cat": "level", "name": "Level 1"});
        let own = json!({"by": "id", "cat": "level", "id": 9});
        let mut ops = vec![
            json!({"action": "freeform", "level": null}),
            json!({"action": "gridshell"}),
            json!({"action": "freeform", "level": own}),
        ];
        default_level(&mut ops, &lvl);
        assert_eq!((&ops[0]["level"], &ops[1]["level"], &ops[2]["level"]), (&lvl, &lvl, &own));
    }

    #[test]
    fn runs_of_new_references_are_abbreviated() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let a = abbreviate_refs(&v(&["column:n1", "column:n2", "column:n3", "column:n4"]));
        assert_eq!(a, v(&["column:n1..n4"]));
        // two neighbours, other categories, gaps and plain ids stay as they are
        let b = v(&["wall:n1", "wall:n2", "door:n3", "wall:n5", "wall:7", "wall:n8", "wall:n9"]);
        assert_eq!(abbreviate_refs(&b), b);
        let c = abbreviate_refs(&v(&["a:n1", "b:n2", "b:n3", "b:n4", "b:n6"]));
        assert_eq!(c, v(&["a:n1", "b:n2..n4", "b:n6"]));
        assert!(abbreviate_refs(&[]).is_empty());
    }

    #[test]
    fn parameter_categories_use_table_words() {
        assert_eq!(param_cat_word("floor"), "slab");
        assert_eq!(param_cat_word("door"), "door");
        assert_eq!(param_cat_word("column"), "col");
    }

    #[test]
    fn points_accept_two_or_three_numbers() {
        assert_eq!(p2(&json!([1, 2]), "a").unwrap(), (1.0, 2.0));
        assert_eq!(p3(&json!([1, 2]), "a").unwrap(), (1.0, 2.0, 0.0));
        assert_eq!(p3(&json!([1, 2, 3]), "a").unwrap(), (1.0, 2.0, 3.0));
        assert!(p2(&json!([1]), "a").is_err());
        assert!(p2(&json!("x"), "a").is_err());
    }

    #[test]
    fn a_third_coordinate_that_is_no_number_is_refused() {
        assert!(p3(&json!([1, 2, "x"]), "a").is_err());
        assert!(p3(&json!([1, 2, null]), "a").is_err());
    }

    #[test]
    fn sizes_must_be_above_zero() {
        assert_eq!(pos(&json!({}), "width", 0.9).unwrap(), 0.9);
        assert_eq!(pos(&json!({"width": 1.2}), "width", 0.9).unwrap(), 1.2);
        assert!(pos(&json!({"width": -1}), "width", 0.9).is_err());
        assert!(pos(&json!({"width": 0}), "width", 0.9).is_err());
        assert!(pos2(&json!({"spacing": [1, 0]}), "spacing", (1.5, 1.5)).is_err());
    }

    #[test]
    fn literals_lose_hidden_characters() {
        assert_eq!(lit(&json!("EI\u{202e}30")), "EI30");
    }

    #[test]
    fn literals_are_plain_text() {
        assert_eq!(lit(&json!("EI30")), "EI30");
        assert_eq!(lit(&json!(true)), "1");
        assert_eq!(lit(&json!(2.5)), "2.5");
        assert_eq!(lit(&J::Null), "");
    }

    /// A definition the rule engine rejects is the model's argument to fix, named with its
    /// field; a well formed rule waits for the person.
    #[test]
    fn define_rule_refuses_a_bad_definition_as_arguments_and_takes_a_good_one() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "define_rule");
        let rule = |severity: &str, cats: J, check: J| {
            json!({"text": "sill at least 800 mm", "rule": {"id": "sill_min", "title": "Sill at least 800 mm",
                "severity": severity, "scope": {"cats": cats}, "check": check}})
        };
        let range = json!({"kind": "param_range", "param": "sill", "min": 0.8});
        for (args, field) in [
            (rule("high", json!(["window"]), range.clone()), "severity"),
            (rule("error", json!("window"), range.clone()), "cats"),
            (rule("error", json!(["window"]), json!({"kind": "sill_min"})), "check kind"),
        ] {
            let o = run.call("define_rule", &args);
            let v: J = serde_json::from_str(&o.text).unwrap();
            assert!(o.is_error, "{}", o.text);
            assert_eq!(v["refused"]["code"], "invalid_args", "{}", o.text);
            assert!(o.text.contains(field), "{field}: {}", o.text);
        }
        let o = run.call("define_rule", &rule("error", json!(["window"]), range));
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("awaiting_confirmation"), "{}", o.text);
    }

    #[test]
    fn a_replan_keeps_the_rule_and_the_requirements_of_the_copy() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "rule_replan");
        let ok = |o: ddc_ai::ToolOutcome| {
            assert!(!o.is_error, "{}", o.text);
            o.text
        };
        ok(run.call(
            "define_rule",
            &json!({"text": "sill at least 800 mm", "rule": {"id": "sill_min", "title": "Sill",
                "severity": "error", "scope": {"cats": ["window"]},
                "check": {"kind": "param_range", "param": "sill", "min": 0.8}}}),
        ));
        ok(run.call(
            "load_requirements",
            &json!({"text": "window sills from 900 to 2400 mm", "rows": [{"category": "window", "parameter": "sill",
                "required": "yes", "rule": "range", "value": "900..2400", "unit": "mm"}]}),
        ));
        ok(run.call(
            "add_param",
            &json!({"title": "Note", "why": "test", "name": "Site note", "ptype": "text", "cats": ["window"]}),
        ));
        ok(run.call("drop_item", &json!({"item": 1})));
        assert_eq!(run.items(), 0);
        assert!(ok(run.call("run_checks", &json!({}))).contains("sill_min"));
        assert!(!ok(run.call("check_requirements", &json!({}))).contains("no_requirements"));
    }

    /// Plot limits are a company rule like any other: the agent drafts them through the same
    /// definition the Checks tab saves, and a plot without area goes back as its argument to fix.
    #[test]
    fn define_rule_takes_plot_limits_and_refuses_a_plot_without_area() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "define_rule");
        let rule = |plot: J| {
            json!({"text": "coverage at most 40 %, 3 m from the boundary", "rule": {"id": "plot",
                "title": "Plot limits", "severity": "error", "scope": {"cats": []},
                "check": {"kind": "zoning", "plot": plot, "setback_min": 3.0, "coverage_max": 0.4}}})
        };
        let o = run.call("define_rule", &rule(json!([[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]])));
        assert!(o.is_error, "{}", o.text);
        assert!(o.text.contains("plot"), "{}", o.text);
        let o = run.call("define_rule", &rule(json!([[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [0.0, 20.0]])));
        assert!(!o.is_error, "{}", o.text);
        assert!(o.text.contains("awaiting_confirmation"), "{}", o.text);
    }

    /// A rule, issue or requirements draft is a chat card saved with its own button; telling the
    /// agent to wait for a plan Apply sent the person to an Apply with no plan (`EmptyPlan`).
    #[test]
    fn card_drafts_do_not_point_to_a_plan_apply() {
        let ed = crate::editor::Editor::new_in_memory().unwrap();
        let mut run = crate::ai::session::pure_exec::PureRun::of_editor(&ed, "create_issue");
        let o = run.call("create_issue", &json!({"title": "Check the stair"}));
        assert!(!o.is_error, "{}", o.text);
        let v: J = serde_json::from_str(&o.text).unwrap();
        assert_eq!(v["status"], "awaiting_confirmation", "{}", o.text);
        let note = v["note"].as_str().unwrap_or_default();
        assert!(note.contains("Save") && !note.contains("Apply to"), "{note}");
        assert_ne!(v["note"], json!(crate::ai::session::AWAITING_APPLY));
    }
}

#[cfg(test)]
mod described_fields_tests {
    /// What `describe_category` lists for creating is what `create_elements` takes.
    #[test]
    fn every_described_create_field_is_accepted() {
        let cats = ["wall", "door", "window", "floor", "room", "column", "beam", "comp", "ceiling", "roof", "stair", "mep", "curtain"];
        for cat in cats {
            let described = super::super::tools_read::category_fields(cat).unwrap();
            for line in described["create"].as_array().unwrap() {
                let name = line.as_str().unwrap().split([' ', ':', ',']).next().unwrap();
                let item = serde_json::json!({ name: 1 });
                assert!(super::refuse_unknown_fields(cat, &item).is_ok(), "{cat}: {name}");
            }
        }
    }

    #[test]
    fn a_code_the_item_names_stays_in_front() {
        assert_eq!(super::as_invalid("not_found: no level".into()), "not_found: no level");
        assert_eq!(super::as_invalid("width: not a number".into()), "invalid_args: width: not a number");
    }

    /// A word inside a note of an edit list is not a field of the element.
    #[test]
    fn edit_fields_are_the_listed_ones() {
        use super::super::tools_read::is_edit_field;
        assert!(is_edit_field("stair", "width"));
        assert!(is_edit_field("door", "sill"));
        assert!(is_edit_field("mep", "link_end"), "the second field of \"x and y\"");
        assert!(!is_edit_field("roof", "width"));
        assert!(!is_edit_field("floor", "x"));
    }

    #[test]
    fn a_stair_given_only_its_width_keeps_the_countrys_riser() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        assert!(m.set_project_country("at").unwrap());
        m.set_country_value("stair.riser_max", Some(ddc_model::country_profile::Val::Num(0.16))).unwrap();
        let d = m.country_stair(1, 2, (0.0, 0.0), 0.0);
        assert!(d.max_riser < 0.18, "{}", d.max_riser);
        let (w, riser, _) = super::stair_sizes(&m, (1, 2, (0.0, 0.0), 0.0), &serde_json::json!({"width": 1.0})).unwrap();
        assert_eq!((w, riser), (1.0, d.max_riser));
    }
}
