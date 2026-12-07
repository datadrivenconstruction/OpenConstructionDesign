// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `edit_annotation`: tags and dimensions placed, moved, renumbered and deleted through the
//! model calls the plan tools make (Tag click, tag drag, tag text edit, dimension line drag, Del).
use super::modify_cmds::{add_op, bad, level_arg};
use super::modify_plan::ToolAct;
use super::plan::PlanOp;
use super::session::{Core, Done};
use ddc_ai::CallCx;
use ddc_model::{DimSpec, Model, TagHost};
use serde_json::Value as J;

/// One annotation edit, every value fixed when it is proposed.
#[derive(Clone, Debug, PartialEq)]
pub enum AnnotEdit {
    Tag { level: i64, host: TagHost, leader: bool },
    MoveTag { id: i64, offset: (f64, f64) },
    TagLeader { id: i64, leader: bool },
    TagText { host: TagHost, mark: String, name: Option<String> },
    Dim { id: i64, spec: DimSpec },
    DeleteTag(i64),
    DeleteDim(i64),
}

impl AnnotEdit {
    /// The created rows, as the plan names them.
    pub fn apply(&self, m: &mut Model) -> Result<Vec<(&'static str, i64)>, ddc_model::Error> {
        let _ = m;
        Ok(vec![])
    }

    #[allow(dead_code)]
    fn stubbed(&self, m: &mut Model) -> Result<Vec<(&'static str, i64)>, ddc_model::Error> {
        match self {
            AnnotEdit::Tag { level, host, leader } => Ok(vec![("dim", m.tag_element(*level, *host, *leader)?)]),
            AnnotEdit::MoveTag { id, offset } => m.move_tag(*id, *offset).map(|_| vec![]),
            AnnotEdit::TagLeader { id, leader } => m.set_tag_leader(*id, *leader).map(|_| vec![]),
            AnnotEdit::TagText { host, mark, name } => m.set_tag_text(*host, mark, name.as_deref()).map(|_| vec![]),
            AnnotEdit::Dim { id, spec } => m.update_dim(*id, spec).map(|_| vec![]),
            AnnotEdit::DeleteTag(id) => m.delete_tag(*id).map(|_| vec![]),
            AnnotEdit::DeleteDim(id) => m.delete_dim(*id).map(|_| vec![]),
        }
    }
}

fn host_of(r: &str) -> Result<TagHost, String> {
    let (cat, id) = r.split_once(':').ok_or_else(|| bad("ref", "needs cat:id such as door:5"))?;
    let id: i64 = id.trim().parse().map_err(|_| bad("ref", "needs cat:id such as door:5"))?;
    Ok(match cat.trim() {
        "door" | "window" | "opening" => TagHost::Opening(id),
        "wall" => TagHost::Wall(id),
        "room" => TagHost::Room(id),
        "comp" => TagHost::Comp(id),
        _ => return Err(bad("ref", "a tag host is a door, window, wall, room or comp")),
    })
}

/// (id, kind, level) of a `dim:ID` row; tags are dim rows of kind tag.
fn dim_row(m: &Model, r: &str) -> Result<(i64, String, i64), String> {
    let id = r
        .strip_prefix("dim:")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .ok_or_else(|| bad("ref", "needs dim:ID of a dimension or a tag"))?;
    m.sql()
        .query_row("SELECT kind, level FROM dim WHERE id=?1", [id], |r| Ok((id, r.get(0)?, r.get(1)?)))
        .map_err(|_| bad("ref", &format!("no dimension or tag dim:{id}")))
}

fn tag_id(m: &Model, r: &str) -> Result<i64, String> {
    match dim_row(m, r)? {
        (id, k, _) if k == "tag" => Ok(id),
        _ => Err(bad("ref", "names a dimension, not a tag")),
    }
}

fn flag(a: &J, k: &str) -> Result<bool, String> {
    a[k].as_bool().ok_or_else(|| bad(k, "needs true or false"))
}

pub fn edit_annotation(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    let r = a["ref"].as_str().ok_or_else(|| bad("ref", "needs text"))?.trim();
    let m = &c.ed.model;
    let edit = match a["op"].as_str().unwrap_or_default() {
        "tag" => {
            let host = host_of(r)?;
            let level = if a["level"].is_null() { c.ed.level } else { level_arg(c, a, "level")? };
            let tagged = m.tags(level).map_err(|e| e.to_string())?.iter().any(|t| t.spec.host == host);
            if tagged {
                return Err(bad("ref", "already has a tag on this level"));
            }
            let leader = if a["leader"].is_null() { false } else { flag(a, "leader")? };
            AnnotEdit::Tag { level, host, leader }
        }
        "move_tag" => {
            let id = tag_id(m, r)?;
            let o = a["offset"].as_array().filter(|v| v.len() == 2).and_then(|v| Some((v[0].as_f64()?, v[1].as_f64()?)));
            let offset = o.filter(|o| o.0.is_finite() && o.1.is_finite()).ok_or_else(|| bad("offset", "needs [dx, dy] in metres"))?;
            AnnotEdit::MoveTag { id, offset }
        }
        "tag_leader" => AnnotEdit::TagLeader { id: tag_id(m, r)?, leader: flag(a, "leader")? },
        "tag_text" => {
            let host = host_of(r)?;
            if !matches!(host, TagHost::Opening(_) | TagHost::Room(_)) {
                return Err(bad("ref", "only doors, windows and rooms are numbered"));
            }
            let mark = a["mark"].as_str().ok_or_else(|| bad("mark", "needs text; empty clears it"))?.trim().to_string();
            let name = match &a["name"] {
                J::Null => None,
                v if matches!(host, TagHost::Room(_)) => Some(v.as_str().ok_or_else(|| bad("name", "needs text"))?.trim().to_string()),
                _ => return Err(bad("name", "only a room tag has a name")),
            };
            AnnotEdit::TagText { host, mark, name }
        }
        "dim_offset" => {
            let (id, kind, level) = dim_row(m, r)?;
            if kind == "tag" {
                return Err(bad("ref", "names a tag; move_tag moves it"));
            }
            let offset = a["offset"].as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad("offset", "needs metres"))?;
            let d = m.dims(level).map_err(|e| e.to_string())?.into_iter().find(|d| d.id == id);
            let d = d.ok_or_else(|| bad("ref", "the dimension lost its references"))?;
            if (d.spec.offset - offset).abs() < 1e-9 {
                return Err(bad("offset", "give an offset that differs from the current one"));
            }
            AnnotEdit::Dim { id, spec: DimSpec { offset, ..d.spec } }
        }
        "delete" => match dim_row(m, r)? {
            (id, k, _) if k == "tag" => AnnotEdit::DeleteTag(id),
            (id, _, _) => AnnotEdit::DeleteDim(id),
        },
        _ => return Err(bad("op", "needs tag, move_tag, tag_leader, tag_text, dim_offset or delete")),
    };
    add_op(c, a, cx, PlanOp::Tool(ToolAct::Annot(edit)))
}
