// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change with words" on a selection: what such a turn may write, enforced where plan items are
//! made. Allowed: the selected elements, what is hosted on them, and what the model itself moves
//! along (joined neighbours), which an operation may follow but never name.

use super::modify_plan::ToolAct;
use super::plan::{PlanOp, Targets};
use crate::editor::Sel;
use ddc_model::{ElKey, Model, RowDiff, RowKind};
use std::collections::BTreeSet;

/// The element keys of a selection; what has no key of its own (annotations) is left out.
pub fn keys(sel: &[Sel]) -> Vec<ElKey> {
    sel.iter()
        .filter_map(|&s| {
            super::rows::key_of_sel(s, |_| "door").map(|k| k.el()).or_else(|| match s {
                Sel::Ext(_, id) => crate::elem::of_sel(s).map(|f| (f.table.to_string(), id)),
                _ => None,
            })
        })
        .collect()
}

/// "Wall #3, Door #5", in the language of the person.
pub fn names(keys: &[ElKey]) -> String {
    let one = |k: &ElKey| crate::click_edit::host_title(&format!("{} {}", k.0, k.1));
    let mut v: Vec<String> = keys.iter().take(3).map(one).collect();
    if keys.len() > 3 {
        v.push(format!("+{}", keys.len() - 3));
    }
    v.join(", ")
}

/// The selection with everything hosted on it.
pub fn closure(m: &Model, scope: &[ElKey]) -> Result<BTreeSet<ElKey>, String> {
    m.with_dependents(&scope.iter().cloned().collect()).map_err(|e| e.to_string())
}

/// What an operation names as its own target.
pub enum Named<'a> {
    /// Elements by id or the selection; the caller resolves and checks them.
    Targets(&'a Targets),
    One(ElKey),
    /// Only makes new things; what it made is checked afterwards.
    Nothing,
    /// May write anywhere: not available while the edit is limited to a selection.
    Anywhere,
}

pub fn named(op: &PlanOp) -> Named<'_> {
    let one = |t: &str, id: i64| Named::One((t.to_string(), id));
    match op {
        PlanOp::Assign { target, .. }
        | PlanOp::ReplaceType { target, .. }
        | PlanOp::Delete { target }
        | PlanOp::Modify { target, .. } => match target {
            // a filter or a set is evaluated again on a replay and could grow
            Targets::Selection | Targets::Refs(_) => Named::Targets(target),
            _ => Named::Anywhere,
        },
        PlanOp::Tool(ToolAct::ElemSet { table, id, .. })
        | PlanOp::Tool(ToolAct::ElemType { table, id, .. })
        | PlanOp::Tool(ToolAct::FamilySwap { table, id, .. }) => one(table, *id),
        PlanOp::Create { .. }
        | PlanOp::NewType(_)
        | PlanOp::NewTypeRoles(..)
        | PlanOp::NewParam(_)
        | PlanOp::LoadFamily { .. }
        | PlanOp::DefineFamily { .. }
        | PlanOp::PlaceFamily(_) => Named::Nothing,
        _ => Named::Anywhere,
    }
}

fn is_element(table: &str) -> bool {
    crate::elem::FAMILIES.iter().any(|f| f.table == table)
}

/// The element a written row would change outside the scope, if any. `before` and `after` are
/// [`closure`] around the write.
pub fn outside(r: &RowDiff, before: &BTreeSet<ElKey>, after: &BTreeSet<ElKey>) -> Option<ElKey> {
    let owner = r.owner.clone()?;
    if r.secondary() {
        return None;
    }
    if !is_element(&owner.0) {
        // a type, a material or a level is shared: a new one is fine, changing one reaches others
        return (r.kind != RowKind::Created).then_some(owner);
    }
    if owner.0 != r.table || owner.1 != r.rowid {
        return None;
    }
    match r.kind {
        RowKind::Created => (!after.contains(&owner)).then_some(owner),
        RowKind::Deleted => (!before.contains(&owner)).then_some(owner),
        // not named by the operation: the model moved it along
        RowKind::Changed => None,
    }
}

/// The words put before the person's text for the model.
pub fn brief(scope: &[ElKey]) -> String {
    let ids: Vec<String> = scope
        .iter()
        .map(|k| format!("{}:{}", super::modify_plan::cat_of_table(&k.0), k.1))
        .collect();
    format!(
        "[This request is about the selected element(s) only: {}. Target them by these refs or the selection. Changes to any other element are refused, except parts hosted on them.]\n",
        ids.join(", ")
    )
}
