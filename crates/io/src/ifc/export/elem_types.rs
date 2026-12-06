// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects of walls, slabs, ceilings, stairs, railings and curtain walls: one IfcWallType, IfcSlabType,
//! IfcStairType, IfcRailingType or IfcCurtainWallType per type that has an exported element,
//! with IfcRelDefinesByType to those elements. Walls and slabs take theirs from `wall_type` and
//! `slab_type`, the others from `elem_type` (`ddc_model::elem_types`). The type name is the
//! model's, so the importer reads it back. Elements whose imported type object had its own
//! GlobalId (`IFC.TypeGlobalId`) get a type under that id, one per id.

use std::collections::BTreeMap;

use ddc_model::Model;

use super::super::step::{list, r};
use super::{s, Ctx, NONE};

/// One element table with types: the `prod` key of its elements, the query of
/// (type id, type name, element id), the type class and its PredefinedType, the GlobalId kind.
struct Spec {
    kind: &'static str,
    sql: &'static str,
    class: &'static str,
    predefined: &'static str,
}

const SPECS: [Spec; 6] = [
    // a ceiling always has a slab type, which is its model type
    Spec {
        kind: "ceiling",
        sql: "SELECT t.id, t.name, e.id FROM ceiling e JOIN slab_type t ON t.id=e.stype ORDER BY t.id, e.id",
        class: "IFCCOVERINGTYPE",
        predefined: ".CEILING.",
    },
    Spec {
        kind: "wall",
        sql: "SELECT t.id, t.name, e.id FROM wall e JOIN wall_type t ON t.id=e.wtype ORDER BY t.id, e.id",
        class: "IFCWALLTYPE",
        predefined: ".STANDARD.",
    },
    Spec {
        kind: "slab",
        sql: "SELECT t.id, t.name, e.id FROM slab e JOIN slab_type t ON t.id=e.stype ORDER BY t.id, e.id",
        class: "IFCSLABTYPE",
        predefined: ".NOTDEFINED.",
    },
    Spec {
        kind: "stair",
        sql: "SELECT t.id, t.name, e.id FROM stair e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCSTAIRTYPE",
        predefined: ".NOTDEFINED.",
    },
    Spec {
        kind: "railing",
        sql: "SELECT t.id, t.name, e.id FROM railing e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCRAILINGTYPE",
        predefined: ".NOTDEFINED.",
    },
    Spec {
        kind: "curtain_wall",
        sql: "SELECT t.id, t.name, e.id FROM curtain_wall e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCCURTAINWALLTYPE",
        predefined: ".NOTDEFINED.",
    },
];

/// GlobalId of the type object element `el` had in the file it was imported from.
fn kept_type(model: &Model, kind: &str, el: i64) -> Option<String> {
    model
        .sql()
        .query_row(
            "SELECT value FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
            rusqlite::params![kind, el, crate::ifc::import::TYPE_GID],
            |r| r.get::<_, String>(0),
        )
        .ok()
}

pub(super) fn write(c: &mut Ctx, model: &Model, base: [u32; 4]) -> Result<(), String> {
    for sp in &SPECS {
        let mut q = model.sql().prepare(sp.sql).map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        // only elements that were exported take part; a type with none is not written
        let mut by: BTreeMap<(i64, Option<String>), (String, Vec<u32>, Vec<i64>)> = BTreeMap::new();
        for (ty, name, el) in rows {
            if let Some(&ent) = c.prod.get(&(sp.kind.to_string(), el)) {
                let kept = kept_type(model, sp.kind, el);
                let e = by.entry((ty, kept)).or_insert_with(|| (name, vec![], vec![]));
                e.1.push(ent);
                e.2.push(el);
            }
        }
        // a kept id another entity already has: those elements join the model type's own
        let mut own: BTreeMap<i64, (String, Vec<u32>, Vec<(i64, String)>)> = BTreeMap::new();
        let mut kept: Vec<(i64, String, String, Vec<u32>, Vec<i64>)> = vec![];
        for ((ty, g), (name, members, els)) in by {
            match g.clone().filter(|g| c.g.claim(g)) {
                Some(g) => kept.push((ty, g, name, members, els)),
                None => {
                    let e = own.entry(ty).or_insert_with(|| (name, vec![], vec![]));
                    e.1.extend(members);
                    e.2.extend(g.into_iter().flat_map(|g| els.iter().map(move |el| (*el, g.clone()))));
                }
            }
        }
        // ApplicableOccurrence, HasPropertySets, RepresentationMaps, Tag, ElementType, PredefinedType
        let rest = [s(NONE), s(NONE), s(NONE), s(NONE), s(NONE), sp.predefined.into()];
        for (ty, (name, mut members, kept_els)) in own {
            members.sort_unstable();
            // the model type kept the file's type id (ext_ref): its elements' type sets go on it
            let gid = c.g.get(&format!("{}-type", sp.kind), ty);
            let els: Vec<i64> = kept_els.iter().filter(|x| gid == format!("'{}'", x.1)).map(|x| x.0).collect();
            let mut rest = rest.clone();
            if let Some(first) = els.first() {
                let sets = super::userprops::type_sets(c, model, base, sp.kind, *first);
                if !sets.is_empty() {
                    rest[1] = list(&sets);
                    c.type_sets_on_type.extend(els.iter().map(|e| (sp.kind.to_string(), *e)));
                }
            }
            let obj = c.rooted(sp.class, &format!("{}-type", sp.kind), ty, &name, &rest);
            c.rel(
                "IFCRELDEFINESBYTYPE",
                &format!("{}-type-rel", sp.kind),
                ty,
                &[list(&members), r(obj)],
            );
        }
        for (k, (ty, g, name, members, els)) in kept.into_iter().enumerate() {
            // the sets the file had on this type, read back from its first element
            let sets = super::userprops::type_sets(c, model, base, sp.kind, els[0]);
            let mut rest = rest.clone();
            if !sets.is_empty() {
                rest[1] = list(&sets);
                c.type_sets_on_type.extend(els.iter().map(|e| (sp.kind.to_string(), *e)));
            }
            let obj = c.rooted_as(sp.class, &g, &name, &rest);
            c.rel(
                "IFCRELDEFINESBYTYPE",
                &format!("{}-kept-type-rel", sp.kind),
                ty * 1_000 + k as i64,
                &[list(&members), r(obj)],
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spec_names_a_known_table_pair() {
        let m = Model::open(":memory:").unwrap();
        for sp in &SPECS {
            m.sql().prepare(sp.sql).unwrap_or_else(|e| panic!("{}: {e}", sp.kind));
            assert!(sp.class.ends_with("TYPE"));
        }
    }
}
