// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's Match properties and groups: `match_properties` and `edit_groups`. Each is
//! one plan item that calls the model function the Modify tab's command calls (`clip_tools.rs`:
//! `Model::match_properties`, `group_create`, `group_place`, `group_ungroup_many`,
//! `group_delete`, `group_finish_edit`), so the tool and the hand cannot drift apart.

use super::draft_cmds::{level_or_current, word};
use super::exec::ModelStep;
use super::modify_cmds::{add_op, bad, flag, number, point};
use super::modify_plan::{Made, ToolAct, ToolStep, P2};
use super::plan::{resolve_change, CompileCx, ElRef, PlanError, PlanOp, Targets};
use super::session::{Core, Done};
use super::sets::Key;
use super::tools_write::target_of;
use ddc_ai::CallCx;
use ddc_model::Model;
use serde_json::{json, Value as J};

/// What a call asks for; elements and groups are named, not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub enum GroupAct {
    Match { sample: ElRef, target: Targets },
    /// `None`: the next free "Group N", as the name dialog offers it.
    Create { target: Targets, name: Option<String> },
    Place { group: String, level: i64, at: P2, deg: f64, mirror: bool },
    Ungroup { target: Targets },
    Delete { group: String },
    /// The instance is named by any of its members.
    Edit { member: ElRef, add: Option<Targets>, remove: Option<Targets> },
}

/// A resolved step: every id fixed on the copy, so Apply replays exactly the preview.
#[derive(Clone, Debug)]
pub enum GroupStep {
    Match { sample: (&'static str, i64), targets: Vec<(&'static str, i64)> },
    Create { name: String, items: Vec<(String, i64)> },
    Place { group: i64, level: i64, at: P2, deg: f64, mirror: bool },
    Ungroup(Vec<i64>),
    Delete(i64),
    Edit { inst: i64, add: Vec<(&'static str, i64)>, remove: Vec<(&'static str, i64)> },
}

fn el_ref(a: &J, k: &str, what: &str) -> Result<ElRef, String> {
    let s = a[k].as_str().ok_or_else(|| bad(k, &format!("needs {what}, e.g. wall:12")))?;
    ElRef::parse(s).map_err(|e| bad(k, &e.0))
}

fn group_word(a: &J) -> Result<String, String> {
    match a["group"].as_str().map(str::trim) {
        Some(s) if !s.is_empty() && s.chars().count() <= 80 => Ok(s.to_string()),
        _ => Err(bad("group", "needs the group's name; an unknown name lists the groups")),
    }
}

fn opt_target(c: &Core, a: &J, k: &str) -> Result<Option<Targets>, String> {
    if a[k].is_null() {
        return Ok(None);
    }
    target_of(c, &a[k]).map(Some).map_err(|e| bad(k, &e))
}

/// The answer with one more JSON field at its end.
fn with_json(done: Done, key: &str, value: J) -> Done {
    let mut done = done;
    if let Some(head) = done.reply.text.trim_end().strip_suffix('}') {
        done.reply.text = format!("{head},\"{key}\":{value}}}");
    }
    done
}

/// The step the call just added, as resolved on the copy.
fn last_step(c: &Core) -> Option<GroupStep> {
    c.plan.steps.last()?.1.iter().find_map(|s| match s {
        ModelStep::Tool { step: ToolStep::Group(g), .. } => Some(g.clone()),
        _ => None,
    })
}

fn group_json(m: &Model, id: i64) -> J {
    let g = m.groups().unwrap_or_default().into_iter().find(|g| g.id == id);
    let insts: Vec<i64> = m.group_instances(id).unwrap_or_default().into_iter().map(|i| i.id).collect();
    match g {
        Some(g) => json!({"id": g.id, "name": g.name, "instances": insts}),
        None => J::Null,
    }
}

/// `match_properties`: type and parameters of the sample onto the target, as Match properties.
pub fn match_properties(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let sample = el_ref(a, "sample", "the element to copy from")?;
    let target = target_of(c, &a["target"]).map_err(|e| bad("target", &e))?;
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Group(GroupAct::Match { sample, target })))
}

/// `edit_groups`: create, place, ungroup, delete or edit a group as the Modify tab's group
/// commands do.
pub fn edit_groups(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    const MODES: [&str; 5] = ["create", "place", "ungroup", "delete", "edit"];
    let act = match word(a, "mode", &MODES, None)? {
        "create" => {
            let name = match &a["name"] {
                J::Null => None,
                v => match v.as_str().map(str::trim) {
                    Some(s) if !s.is_empty() && s.chars().count() <= 80 => Some(s.to_string()),
                    _ => return Err(bad("name", "needs a group name, 1..=80 characters")),
                },
            };
            GroupAct::Create { target: target_of(c, &a["target"]).map_err(|e| bad("target", &e))?, name }
        }
        "place" => {
            let deg = if a["rotation"].is_null() { 0.0 } else { number(a, "rotation", "degrees")? };
            GroupAct::Place { group: group_word(a)?, level: level_or_current(c, a)?, at: point(a, "at")?, deg, mirror: flag(a, "mirror", false)? }
        }
        "ungroup" => GroupAct::Ungroup { target: target_of(c, &a["target"]).map_err(|e| bad("target", &e))? },
        "delete" => GroupAct::Delete { group: group_word(a)? },
        _ => {
            let (add, remove) = (opt_target(c, a, "add")?, opt_target(c, a, "remove")?);
            if add.is_none() && remove.is_none() {
                return Err(bad("add", "edit needs add or remove (elements to take in or leave out)"));
            }
            GroupAct::Edit { member: el_ref(a, "member", "a member of the group instance")?, add, remove }
        }
    };
    let done = add_op(c, a, cx, PlanOp::Tool(ToolAct::Group(act)))?;
    let m = &c.ed.model;
    let group = match last_step(c) {
        Some(GroupStep::Create { name, .. }) => m.groups().unwrap_or_default().into_iter().find(|g| g.name == name).map(|g| g.id),
        Some(GroupStep::Place { group, .. }) => Some(group),
        Some(GroupStep::Edit { inst, .. }) => group_of_inst(m, inst),
        _ => None,
    };
    Ok(match group {
        Some(id) => with_json(done, "group", group_json(m, id)),
        None => done,
    })
}

/// The group an instance belongs to.
fn group_of_inst(m: &Model, inst: i64) -> Option<i64> {
    m.sql().query_row("SELECT grp FROM group_inst WHERE id=?1", [inst], |r| r.get(0)).ok()
}

fn keys(cx: &mut CompileCx<'_>, t: &Targets) -> Result<Vec<Key>, PlanError> {
    let keys = resolve_change(cx, t)?;
    if keys.is_empty() {
        return Err(PlanError("nothing matches the target".into()));
    }
    Ok(keys)
}

fn rows(keys: &[Key]) -> Vec<(&'static str, i64)> {
    keys.iter().map(|k| (k.table(), k.id)).collect()
}

fn group_id(cx: &CompileCx<'_>, name: &str) -> Result<i64, PlanError> {
    let all = cx.ed.model.groups()?;
    all.iter().find(|g| g.name == name).map(|g| g.id).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|g| g.name.as_str()).collect();
        let have = if names.is_empty() { "there are none".to_string() } else { names.join(", ") };
        PlanError(format!("group: no group named {}; groups: {have}", super::fmt::text(name)))
    })
}

/// Resolves a call's request on the copy.
pub fn resolve(cx: &mut CompileCx<'_>, act: &GroupAct) -> Result<GroupStep, PlanError> {
    Ok(match act {
        GroupAct::Match { sample, target } => {
            let s = match resolve_change(cx, &Targets::Refs(vec![sample.clone()]))?.as_slice() {
                [k] => (k.table(), k.id),
                _ => return Err(PlanError("sample: needs exactly one element".into())),
            };
            let targets = rows(&keys(cx, target)?);
            // the model takes targets of the sample's category only, as the tool does
            if !targets.iter().any(|t| t.0 == s.0 && t.1 != s.1) {
                return Err(PlanError(format!("target: no element of the sample's kind ({}) besides the sample", s.0)));
            }
            GroupStep::Match { sample: s, targets }
        }
        GroupAct::Create { target, name } => {
            let picked = rows(&keys(cx, target)?);
            // a member picks its whole instance, as the selection does
            let items = cx.ed.model.group_expand(&picked)?;
            let name = match name {
                Some(n) => {
                    if cx.ed.model.groups()?.iter().any(|g| &g.name == n) {
                        return Err(PlanError(format!("name: a group named {} exists already", super::fmt::text(n))));
                    }
                    n.clone()
                }
                None => crate::clip_tools::free_group_name(&cx.ed.model),
            };
            GroupStep::Create { name, items }
        }
        GroupAct::Place { group, level, at, deg, mirror } => {
            GroupStep::Place { group: group_id(cx, group)?, level: *level, at: *at, deg: *deg, mirror: *mirror }
        }
        GroupAct::Ungroup { target } => {
            let mut insts = vec![];
            for (t, id) in rows(&keys(cx, target)?) {
                if let Some(i) = cx.ed.model.group_of(t, id)? {
                    if !insts.contains(&i) {
                        insts.push(i);
                    }
                }
            }
            if insts.is_empty() {
                return Err(PlanError("target: none of it is in a group".into()));
            }
            GroupStep::Ungroup(insts)
        }
        GroupAct::Delete { group } => GroupStep::Delete(group_id(cx, group)?),
        GroupAct::Edit { member, add, remove } => {
            let k = match resolve_change(cx, &Targets::Refs(vec![member.clone()]))?.as_slice() {
                [k] => *k,
                _ => return Err(PlanError("member: needs exactly one element".into())),
            };
            let inst = cx.ed.model.group_of(k.table(), k.id)?.ok_or_else(|| PlanError(format!("member: {} is not in a group", k.text())))?;
            let mut side = |t: &Option<Targets>| -> Result<Vec<(&'static str, i64)>, PlanError> {
                match t {
                    Some(t) => Ok(rows(&keys(cx, t)?)),
                    None => Ok(vec![]),
                }
            };
            let (add, remove) = (side(add)?, side(remove)?);
            GroupStep::Edit { inst, add, remove }
        }
    })
}

/// Static table name of a member row, for the created refs.
fn table(t: &str) -> Option<&'static str> {
    let tb = super::sets::table_of(super::sets::ref_cat(t)?);
    (!tb.is_empty()).then_some(tb)
}

/// Runs the step's model call, the one the Modify tab's command calls; the rows it created.
pub fn run(m: &mut Model, s: &GroupStep) -> Result<Made, ddc_model::Error> {
    Ok(match s {
        GroupStep::Match { sample, targets } => {
            m.match_properties(*sample, targets)?;
            vec![]
        }
        GroupStep::Create { name, items } => {
            let refs: Vec<(&str, i64)> = items.iter().map(|x| (x.0.as_str(), x.1)).collect();
            m.group_create(name, &refs)?;
            vec![]
        }
        GroupStep::Place { group, level, at, deg, mirror } => {
            let inst = if deg.abs() < 1e-12 && !*mirror {
                m.group_place(*group, *level, at.0, at.1)?
            } else {
                m.group_place_turned(*group, *level, at.0, at.1, deg.to_radians(), *mirror)?
            };
            m.group_members(inst)?.into_iter().filter_map(|(t, id)| Some((table(&t)?, id))).collect()
        }
        GroupStep::Ungroup(insts) => {
            m.group_ungroup_many(insts)?;
            vec![]
        }
        GroupStep::Delete(id) => {
            m.group_delete(*id)?;
            vec![]
        }
        GroupStep::Edit { inst, add, remove } => {
            m.group_finish_edit(*inst, add, remove)?;
            vec![]
        }
    })
}
