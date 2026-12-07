// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The IfcRoof a slab of an imported file was a part of: written back under its GlobalId,
//! aggregating its parts and standing in the storey where they stood.

use std::collections::BTreeMap;

use ddc_model::Model;

use super::super::step::{is_global_id, list, r};
use super::{post, Ctx};

/// Kind under which the parent is known to the property writer, by the id of its first part.
pub(super) const PARENT_KIND: &str = "parent";

struct Parent {
    class: String,
    name: String,
    predefined: String,
    parts: Vec<u32>,
    first: Option<(String, i64)>,
}

pub(super) fn write(c: &mut Ctx, model: &Model, storeys: &mut [(u32, Vec<u32>)]) -> Result<(), String> {
    let sql = "SELECT kind, ref, key, value FROM prop WHERE key LIKE ?1 ORDER BY kind, ref";
    let mut st = model.sql().prepare(sql).map_err(|e| e.to_string())?;
    let rows: Vec<(String, i64, String, String)> = st
        .query_map([format!("{}%", crate::ifc::import::PARENT)], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let mut of: BTreeMap<(String, i64), BTreeMap<String, String>> = BTreeMap::new();
    for (k, id, key, v) in rows {
        let name = key.trim_start_matches(crate::ifc::import::PARENT).to_string();
        of.entry((k, id)).or_default().insert(name, v);
    }
    let mut by: BTreeMap<String, Parent> = BTreeMap::new();
    for ((k, id), p) in of {
        let k2 = k.clone();
        let (Some(g), Some(&ent)) = (p.get("GlobalId"), c.prod.get(&(k, id))) else { continue };
        if !is_global_id(g) {
            continue;
        }
        let e = by.entry(g.clone()).or_insert_with(|| Parent {
            class: p.get("Class").cloned().unwrap_or_default().to_ascii_uppercase(),
            name: p.get("Name").cloned().unwrap_or_default(),
            predefined: p.get("Predefined").cloned().unwrap_or_default(),
            parts: vec![],
            first: None,
        });
        e.parts.push(ent);
        e.first.get_or_insert((k2, id));
    }
    for (g, p) in by {
        let Some(mut a) = post::bare_type(&p.class, crate::ifc::schema_spec::IfcSchema::Ifc4, &g, super::NONE, &p.name) else { continue };
        if a.len() < 9 || !c.g.claim(&g) {
            continue;
        }
        if !p.predefined.is_empty() {
            a[8] = format!(".{}.", p.predefined);
        }
        let obj = c.rooted_as(&p.class, &g, &p.name, &a[4..]);
        if let Some((_, id)) = p.first {
            c.prod.insert((PARENT_KIND.to_string(), id), obj);
        }
        c.rel("IFCRELAGGREGATES", &format!("kept-agg:{g}"), 0, &[r(obj), list(&p.parts)]);
        // the parent stands where its parts stood
        for (_, elems) in storeys.iter_mut() {
            if elems.iter().any(|e| p.parts.contains(e)) {
                elems.retain(|e| !p.parts.contains(e));
                elems.push(obj);
            }
        }
    }
    Ok(())
}
