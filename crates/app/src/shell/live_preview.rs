// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the type windows would do, drawn over the model while a value is typed. Nothing is
//! written: no journal step, and closing the window removes the outlines.
//!
//! Cost: one body per changed family type when the draft changes, then one placement per shown
//! element, at most [`MOST`] of them.
use super::browser::{save_plan, stored_family};
use super::param_editor::Draft;
use crate::editor::{Editor, Sel};
use crate::interact::Prim;
use ddc_geom::component::doc::FamDoc;
use ddc_geom::component::{Family, Lod};
use ddc_geom::v2;
use ddc_ui::Catalog;
use std::cell::RefCell;

/// Elements outlined at once; a model-wide change shows the first ones, the selected first.
pub(crate) const MOST: usize = 400;

type Key = (Draft, (u64, u64), Option<Sel>);

#[derive(Default)]
struct Shown {
    family: Vec<Prim>,
    memo: Option<(Key, Vec<Prim>)>,
}

thread_local!(static SHOWN: RefCell<Shown> = Default::default());

pub(crate) fn prims() -> Vec<Prim> {
    SHOWN.with(|s| s.borrow().family.clone())
}

pub(crate) fn clear_family() {
    SHOWN.with(|s| s.borrow_mut().family.clear());
}

/// Outlines the elements the parameter window's draft would change, at their new size.
pub(crate) fn family(ed: &Editor, d: &Draft, c: &Catalog) {
    let key: Key = (d.clone(), ed.cache_key(), ed.selection.first().copied());
    let hit = SHOWN.with(|s| s.borrow().memo.as_ref().filter(|m| m.0 == key).map(|m| m.1.clone()));
    let prims = hit.unwrap_or_else(|| {
        let p = boxes(ed, d, c).unwrap_or_default();
        SHOWN.with(|s| s.borrow_mut().memo = Some((key, p.clone())));
        p
    });
    SHOWN.with(|s| s.borrow_mut().family = prims);
}

/// The family as the draft would leave it, read from its stored text.
fn drafted(ed: &Editor, fid: i64, d: &Draft, c: &Catalog) -> Option<(Family, Vec<String>)> {
    let now = stored_family(&ed.model, fid).ok()?;
    let plan = save_plan(&now, d, c).ok()?;
    if plan.params.is_empty() && plan.types.is_empty() {
        return None;
    }
    let mut doc = FamDoc::new(ed.model.family_def(fid).ok()?);
    for p in &plan.params {
        if now.param_shown(&p.0).is_some() {
            doc.set_param(&p.0, p.1, p.2, &p.3).ok()?;
        } else {
            doc.add_param(&p.0, p.1, p.2, &p.3).ok()?;
        }
    }
    let mut next = Family::parse(doc.text()).ok()?;
    next.types = now.types.clone();
    for p in plan.params.iter().filter(|p| p.3.starts_with('=')) {
        if let Some(id) = next.param_shown(&p.0).map(|x| x.name.clone()) {
            next.types.iter_mut().for_each(|t| t.values.retain(|v| v.0 != id));
        }
    }
    for (name, changed, values) in &plan.types {
        if let Some(t) = next.types.iter_mut().find(|t| t.name == *name) {
            t.values.retain(|v| !changed.contains(&v.0));
            t.values.extend(values.iter().cloned());
        }
    }
    let affected = if plan.params.is_empty() {
        plan.types.iter().map(|t| t.0.clone()).collect()
    } else {
        next.types.iter().map(|t| t.name.clone()).collect()
    };
    Some((next, affected))
}

fn boxes(ed: &Editor, d: &Draft, c: &Catalog) -> Option<Vec<Prim>> {
    let m = &ed.model;
    let fid = m.family_id(&d.family).ok().flatten()?;
    let (next, affected) = drafted(ed, fid, d, c)?;
    let selected = match ed.selection.first() {
        Some(&Sel::Comp(id)) => Some(id),
        Some(&Sel::Opening(id)) => m.opening_component(id).ok().flatten(),
        _ => None,
    };
    let mut items = vec![];
    for name in &affected {
        let Some(ctype) = m.comp_type_id(fid, name).ok().flatten() else { continue };
        let insts = m.comp_type_instances(ctype).unwrap_or_default();
        if insts.is_empty() {
            continue;
        }
        let Some(values) = next.type_values(name) else { continue };
        let Some(body) = next.resolve(values, &[]).ok().and_then(|r| next.build(&r, Lod::Medium).ok()) else {
            continue;
        };
        items.extend(insts.into_iter().map(|i| (i.0, body.bbox)));
    }
    items.sort_by_key(|x| Some(x.0) != selected);
    items.truncate(MOST);
    Some(
        items
            .into_iter()
            .filter_map(|(id, [lo, hi])| {
                let p = m.component_quantities(id).ok()?.placement;
                let ring = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)]
                    .iter()
                    .map(|&(x, y)| {
                        let w = p.apply((x, y, 0.0));
                        v2(w.0, w.1)
                    })
                    .collect();
                Some(Prim::Prism { ring, z0: p.origin.2 + lo.z, z1: p.origin.2 + hi.z })
            })
            .collect(),
    )
}
