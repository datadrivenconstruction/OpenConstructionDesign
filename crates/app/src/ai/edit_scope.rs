// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change with words" on a selection: what such a turn may write, enforced where plan items are
//! made. Allowed: the selected elements, what is hosted on them, and what the model itself moves
//! along (joined neighbours), which an operation may follow but never name.

use super::modify_plan::ToolAct;
use super::plan::{PlanOp, Targets};
use crate::editor::Sel;
use ddc_model::{ElKey, Model, RowDiff, RowKind};
use serde_json::Value as J;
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

/// `inside` with the tags, dimensions and wall rules that hang on it: a deletion takes them along.
pub fn with_annotations(m: &Model, inside: &BTreeSet<ElKey>) -> Result<BTreeSet<ElKey>, String> {
    let items: Vec<(&str, i64)> = inside.iter().map(|k| (k.0.as_str(), k.1)).collect();
    let mut all = inside.clone();
    let notes = m.annotations_of_deleted(&items).map_err(|e| e.to_string())?;
    all.extend(notes.into_iter().map(|a| ("dim".to_string(), a.id)));
    for k in inside.iter().filter(|k| k.0 == "wall") {
        let rules = m.constraints_of(k.1).map_err(|e| e.to_string())?;
        all.extend(rules.into_iter().map(|r| ("constraint_rule".to_string(), r.0)));
    }
    Ok(all)
}

/// Takes the limit the window sends with each turn: the same one again keeps what geometry
/// calls have added to `scope`, another one (or none) starts afresh.
pub fn relimit(scope: &mut Option<Vec<ElKey>>, base: &mut Option<Vec<ElKey>>, sent: Option<Vec<ElKey>>) {
    if sent != *base {
        scope.clone_from(&sent);
        *base = sent;
    }
}

/// What an operation names as its own target.
pub enum Named<'a> {
    /// Elements by id or the selection; the caller resolves and checks every one.
    Targets(Vec<&'a Targets>),
    Keys(Vec<ElKey>),
    /// Geometry operations; [`geometry_targets`] says what they write to.
    Geometry(u32, &'a [J]),
    /// Only makes new things; what it made is checked afterwards.
    Nothing,
    /// May write anywhere: not available while the edit is limited to a selection.
    Anywhere,
}

pub fn named(op: &PlanOp) -> Named<'_> {
    match op {
        PlanOp::Assign { target, .. }
        | PlanOp::ReplaceType { target, .. }
        | PlanOp::Delete { target }
        | PlanOp::Modify { target, .. } => targets([target]),
        PlanOp::Tool(act) => named_act(act),
        PlanOp::Geometry { slot0, ops } => Named::Geometry(*slot0, ops),
        PlanOp::Create { .. }
        | PlanOp::NewType(_)
        | PlanOp::NewTypeRoles(..)
        | PlanOp::NewParam(_)
        | PlanOp::LoadFamily { .. }
        | PlanOp::DefineFamily { .. }
        | PlanOp::PlaceFamily(_) => Named::Nothing,
        PlanOp::Script { .. }
        | PlanOp::Generate { .. }
        | PlanOp::Fix(_)
        | PlanOp::WallType(_)
        | PlanOp::Mep(_)
        | PlanOp::Project(_)
        | PlanOp::Plant(_)
        | PlanOp::DrawingSet(..) => Named::Anywhere,
    }
}

/// A filter or a set is evaluated again on a replay and could grow: not under a limit.
fn targets<'a>(all: impl IntoIterator<Item = &'a Targets>) -> Named<'a> {
    let all: Vec<&Targets> = all.into_iter().collect();
    match all.iter().all(|t| matches!(t, Targets::Selection | Targets::Refs(_))) {
        true => Named::Targets(all),
        false => Named::Anywhere,
    }
}

/// No wildcard arm: a new act has to be placed here.
fn named_act(act: &ToolAct) -> Named<'_> {
    use ToolAct as A;
    let one = |t: &str, id: i64| Named::Keys(vec![(t.to_string(), id)]);
    match act {
        A::ElemSet { table, id, .. }
        | A::ElemType { table, id, .. }
        | A::FamilySwap { table, id, .. }
        | A::NestSwap { table, id, .. } => one(table, *id),
        A::SetValueSource { table, id, .. } | A::ParamLock { table, id, .. } => one(table, *id),
        A::CleanOutline { table, id } => one(table, *id),
        A::JoinGeometry { first, second, .. } => Named::Keys(vec![first.clone(), second.clone()]),
        A::Hand(asks) => targets(asks.iter().map(|x| &x.0)),
        A::Loads { target, .. } => targets([target]),
        A::Picture(..)
        | A::AddLevel { .. }
        | A::Georef(..)
        | A::LengthUnit(..)
        | A::DisplayUnits(..)
        | A::MepFitting { .. }
        | A::EditCircuit { .. }
        | A::ViewVisibility { .. }
        | A::ViewHidden { .. }
        | A::ViewCrop { .. }
        | A::View3dSave(..)
        | A::View3dDelete(..)
        | A::EditLevel { .. }
        | A::DeleteLevel { .. }
        | A::SetViewProps { .. }
        | A::CreateSection { .. }
        | A::PlaceRooms { .. }
        | A::AuthorScene(..)
        | A::CreateRoom(..)
        | A::FootingsUnderColumns { .. }
        | A::Annotate { .. }
        | A::RevisionCloud { .. }
        | A::Terrain(..)
        | A::TopoEdit { .. }
        | A::Views(..)
        | A::Viewport { .. }
        | A::Sheets(..)
        | A::Documents(..)
        | A::ViewDims(..)
        | A::Cover(..)
        | A::Build(..)
        | A::Measure { .. }
        | A::ReplaceText(..)
        | A::Scope(..)
        | A::MassEdit { .. }
        | A::MassMake { .. }
        | A::TimelineFamily { .. }
        | A::SetMaterial { .. }
        | A::ElemCreate { .. }
        | A::TypeEdit { .. }
        | A::Mate { .. }
        | A::AddSystems(..)
        | A::SizeSystem { .. }
        | A::Stamp(..)
        | A::GroupPlace { .. }
        | A::GroupDelete { .. }
        | A::BoundaryLinks { .. }
        | A::Tags { .. }
        | A::Marks(..)
        | A::FamilyPart { .. }
        | A::RenameType { .. }
        | A::Distribute { .. }
        | A::RoomLoads { .. }
        | A::RenameView { .. }
        | A::ConvertMeshes { .. }
        | A::Draft(..) => Named::Anywhere,
    }
}

/// References of one operation: existing elements into `ids`, earlier operations into `news`.
/// `false` when it holds a reference that cannot be checked here.
fn refs(v: &J, ids: &mut Vec<ElKey>, news: &mut Vec<u64>) -> bool {
    match v {
        J::Object(o) => match o.get("by").and_then(J::as_str) {
            Some("id") => {
                let cat = o.get("cat").and_then(J::as_str).unwrap_or_default();
                let Some(id) = o.get("id").and_then(J::as_i64) else { return false };
                ids.push((super::sets::table_of(cat).to_string(), id));
                true
            }
            Some("new") => o.get("slot").and_then(J::as_u64).map(|s| news.push(s)).is_some(),
            Some("part") => o.get("of").is_some_and(|x| refs(x, ids, news)),
            Some(_) => false,
            // the level a new thing stands on is where it is, not what is written
            None => o.iter().filter(|(k, _)| *k != "level").all(|(_, x)| refs(x, ids, news)),
        },
        J::Array(a) => a.iter().all(|x| refs(x, ids, news)),
        _ => true,
    }
}

/// The existing elements a geometry call writes to. `None` when an operation is not tied to any
/// of them, neither itself nor as the operand of one that is: it would build something loose.
pub fn geometry_targets(slot0: u32, ops: &[J]) -> Option<Vec<ElKey>> {
    let list = super::geo_tools::geo_ops(slot0, ops).ok()?;
    let mut all = vec![];
    // (own slot, names an element, slots it uses)
    let mut parts: Vec<(Option<u64>, bool, Vec<u64>)> = vec![];
    for op in &list {
        let v = serde_json::to_value(op).ok()?;
        if v.get("op").and_then(J::as_str) != Some("geometry") {
            return None;
        }
        let (mut ids, mut news) = (vec![], vec![]);
        if !refs(&v, &mut ids, &mut news) {
            return None;
        }
        parts.push((v.get("slot").and_then(J::as_u64), !ids.is_empty(), news));
        all.extend(ids);
    }
    loop {
        let tied: BTreeSet<u64> = parts.iter().filter(|p| p.1).flat_map(|p| p.2.iter().copied().chain(p.0)).collect();
        let mut more = false;
        for p in parts.iter_mut().filter(|p| !p.1) {
            if p.0.is_some_and(|s| tied.contains(&s)) || p.2.iter().any(|s| tied.contains(s)) {
                p.1 = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    parts.iter().all(|p| p.1).then_some(all)
}

fn is_element(table: &str) -> bool {
    matches!(table, "freeform" | "steel_conn") || crate::elem::FAMILIES.iter().any(|f| f.table == table)
}

/// The element a written row would change outside the scope, if any. `before` and `after` are
/// [`closure`] around the write. `geometry`: a call whose every operation is tied to the scope;
/// what it makes is its result, and it may change nothing else.
pub fn outside(r: &RowDiff, before: &BTreeSet<ElKey>, after: &BTreeSet<ElKey>, geometry: bool) -> Option<ElKey> {
    let owner = r.owner.clone()?;
    if r.secondary() {
        return None;
    }
    if !is_element(&owner.0) {
        // a type, a material or a level is shared: a new one is fine, changing one reaches others
        // except an annotation or a rule of the selected element itself
        return (r.kind != RowKind::Created && !before.contains(&owner)).then_some(owner);
    }
    if owner.0 != r.table || owner.1 != r.rowid {
        return None;
    }
    match r.kind {
        RowKind::Created => (!geometry && !after.contains(&owner)).then_some(owner),
        RowKind::Deleted => (!before.contains(&owner)).then_some(owner),
        // not named by an edit: the model moved it along
        RowKind::Changed => (geometry && !before.contains(&owner) && !after.contains(&owner)).then_some(owner),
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
