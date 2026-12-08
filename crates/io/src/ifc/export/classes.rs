// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Classification codes kept as `Classification.<system>` parameters: one IfcClassification per
//! system (shared with the component types), one IfcClassificationReference per code, and one
//! IfcRelAssociatesClassification per code with every object that has it. A per-type code goes
//! on the exported type object, or on the elements of the type where no type object is written.

use std::collections::BTreeMap;

use ddc_model::{Model, CLASSIFICATION_PREFIX};

use super::super::step::{list, r, text};
use super::{s, Ctx, NONE};

/// The IfcClassification of `sys`, written once per export.
pub(super) fn system(c: &mut Ctx, sys: &str) -> u32 {
    if let Some(&x) = c.class_sys.get(sys) {
        return x;
    }
    // Source is required in IFC2X3; the system name is all we know of its publisher
    let x = c.s.add("IFCCLASSIFICATION", &[text(sys), text(""), s(NONE), text(sys), s(NONE), s(NONE), s(NONE)]);
    c.class_sys.insert(sys.to_string(), x);
    x
}

fn product(c: &Ctx, kind: &str, id: i64) -> Option<u32> {
    if kind == "opening" {
        if let Some(&e) = c.prod.get(&("opening_fill".to_string(), id)) {
            return Some(e);
        }
    }
    c.prod.get(&(kind.to_string(), id)).copied()
}

/// `types`: (type table, type id) -> exported type object.
pub(super) fn write(c: &mut Ctx, model: &Model, types: &BTreeMap<(String, i64), u32>) -> Result<(), String> {
    let e = |e: ddc_model::Error| format!("classification: {e}");
    let defs: Vec<_> = model
        .params()
        .map_err(e)?
        .into_iter()
        .filter(|d| d.spec.name.starts_with(CLASSIFICATION_PREFIX))
        .collect();
    let mut by: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    for d in &defs {
        let sys = d.spec.name[CLASSIFICATION_PREFIX.len()..].to_string();
        let mut add = |code: String, obj: u32| {
            let v = by.entry((sys.clone(), code)).or_default();
            if !v.contains(&obj) {
                v.push(obj);
            }
        };
        let vals = model.param_values(d.id).map_err(e)?;
        if d.spec.per_type {
            // types without a type object: their elements carry the code
            let mut loose: BTreeMap<(String, i64), String> = BTreeMap::new();
            for ((tt, tid), v) in &vals {
                let code = v.text().trim().to_string();
                if code.is_empty() {
                    continue;
                }
                match types.get(&(tt.clone(), *tid)) {
                    Some(&obj) => add(code, obj),
                    None => {
                        loose.insert((tt.clone(), *tid), code);
                    }
                }
            }
            if loose.is_empty() {
                continue;
            }
            let keys: Vec<(String, i64)> = c.prod.keys().cloned().collect();
            for (k, id) in keys {
                if let Some((tt, tid)) = model.type_of(&k, id).map_err(e)? {
                    if let Some(code) = loose.get(&(tt.to_string(), tid)) {
                        if let Some(obj) = product(c, &k, id) {
                            add(code.clone(), obj);
                        }
                    }
                }
            }
        } else {
            for ((k, id), v) in &vals {
                let code = v.text().trim().to_string();
                if let (false, Some(obj)) = (code.is_empty(), product(c, k, *id)) {
                    add(code, obj);
                }
            }
        }
    }
    let titles: BTreeMap<String, Vec<ddc_model::classification::Row>> = by
        .keys()
        .map(|k| k.0.clone())
        .filter_map(|sys| {
            let st = ddc_model::classification::system(&sys)?;
            Some((sys, model.class_table(st).ok().flatten()?))
        })
        .collect();
    for ((sys, code), objs) in by {
        let cls = system(c, &sys);
        let title = titles.get(&sys).and_then(|t| t.iter().find(|r| r.code == code)).map(|r| r.title.clone());
        let name = title.filter(|t| !t.is_empty()).map_or_else(|| s(NONE), |t| text(&t));
        // Location, Identification, Name, ReferencedSource, Description, Sort
        let refe = c.s.add("IFCCLASSIFICATIONREFERENCE", &[s(NONE), text(&code), name, r(cls), s(NONE), s(NONE)]);
        c.rel("IFCRELASSOCIATESCLASSIFICATION", &format!("class/{sys}/{code}"), 0, &[list(&objs), r(refe)]);
    }
    Ok(())
}
