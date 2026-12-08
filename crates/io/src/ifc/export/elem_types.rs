// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects of walls, slabs, stairs, railings and curtain walls: one IfcWallType, IfcSlabType,
//! IfcStairType, IfcRailingType or IfcCurtainWallType per type that has an exported element,
//! with IfcRelDefinesByType to those elements. Walls and slabs take theirs from `wall_type` and
//! `slab_type`, the others from `elem_type` (`ddc_model::elem_types`). The type name is the
//! model's, so the importer reads it back.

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

const SPECS: [Spec; 5] = [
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

/// Writes the type objects; returns them by (type table, type id) for the classification codes.
pub(super) fn write(c: &mut Ctx, model: &Model) -> Result<BTreeMap<(String, i64), u32>, String> {
    let mut out = BTreeMap::new();
    for sp in &SPECS {
        let table = sp.sql.split(" JOIN ").nth(1).and_then(|t| t.split_whitespace().next()).unwrap_or_default();
        let mut q = model.sql().prepare(sp.sql).map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        // only elements that were exported take part; a type with none is not written
        let mut by: BTreeMap<i64, (String, Vec<u32>)> = BTreeMap::new();
        for (ty, name, el) in rows {
            if let Some(&ent) = c.prod.get(&(sp.kind.to_string(), el)) {
                let e = by.entry(ty).or_insert_with(|| (name, vec![]));
                e.1.push(ent);
            }
        }
        for (ty, (name, members)) in by {
            // ApplicableOccurrence, HasPropertySets, RepresentationMaps, Tag, ElementType, PredefinedType
            let obj = c.rooted(
                sp.class,
                &format!("{}-type", sp.kind),
                ty,
                &name,
                &[s(NONE), s(NONE), s(NONE), s(NONE), s(NONE), sp.predefined.into()],
            );
            c.rel(
                "IFCRELDEFINESBYTYPE",
                &format!("{}-type-rel", sp.kind),
                ty,
                &[list(&members), r(obj)],
            );
            out.insert((table.to_string(), ty), obj);
        }
    }
    Ok(out)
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
