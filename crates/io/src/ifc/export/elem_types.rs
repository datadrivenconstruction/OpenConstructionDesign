// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects of walls, slabs, ceilings, stairs, railings and curtain walls: one IfcWallType, IfcSlabType,
//! IfcStairType, IfcRailingType, IfcCurtainWallType, IfcRampType, IfcFootingType (isolated and strip) or a raft's IfcSlabType per type that has an exported element,
//! with IfcRelDefinesByType to those elements. Walls and slabs take theirs from `wall_type` and
//! `slab_type`, the others from `elem_type` (`ddc_model::elem_types`). The type name is the
//! model's, so the importer reads it back. Elements whose imported type object had its own
//! GlobalId (`IFC.TypeGlobalId`) get a type under that id, one per id.

use std::collections::{BTreeMap, HashSet};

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
    /// Attributes after PredefinedType (door and window types have three).
    tail: &'static [&'static str],
}

const SPECS: [Spec; 12] = [
    // a ceiling always has a slab type, which is its model type
    Spec {
        kind: "ceiling",
        sql: "SELECT t.id, t.name, e.id FROM ceiling e JOIN slab_type t ON t.id=e.stype ORDER BY t.id, e.id",
        class: "IFCCOVERINGTYPE",
        predefined: ".CEILING.",
        tail: &[],
    },
    Spec {
        kind: "wall",
        sql: "SELECT t.id, t.name, e.id FROM wall e JOIN wall_type t ON t.id=e.wtype ORDER BY t.id, e.id",
        class: "IFCWALLTYPE",
        predefined: ".STANDARD.",
        tail: &[],
    },
    Spec {
        kind: "slab",
        sql: "SELECT t.id, t.name, e.id FROM slab e JOIN slab_type t ON t.id=e.stype ORDER BY t.id, e.id",
        class: "IFCSLABTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[],
    },
    Spec {
        kind: "stair",
        sql: "SELECT t.id, t.name, e.id FROM stair e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCSTAIRTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[],
    },
    Spec {
        kind: "railing",
        sql: "SELECT t.id, t.name, e.id FROM railing e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCRAILINGTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[],
    },
    Spec {
        kind: "curtain_wall",
        sql: "SELECT t.id, t.name, e.id FROM curtain_wall e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCCURTAINWALLTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[],
    },
    Spec {
        kind: "ramp",
        sql: "SELECT t.id, t.name, e.id FROM ramp e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCRAMPTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[],
    },
    // the parts are the products (`Ctx::elem_parts`); the footing's rows are `iso_footing`
    Spec {
        kind: "iso_footing",
        sql: "SELECT t.id, t.name, e.id FROM iso_footing e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCFOOTINGTYPE",
        predefined: ".PAD_FOOTING.",
        tail: &[],
    },
    // the IfcDoor / IfcWindow filling the opening (`prod` key `opening_fill`); OperationType or
    // PartitioningType, ParameterTakesPrecedence, UserDefined... follow PredefinedType, as the
    // generated types of untyped doors and windows have them (a re-export stays the same)
    Spec {
        kind: "opening_fill",
        sql: "SELECT t.id, t.name, e.id FROM opening e JOIN elem_type t ON t.id=e.etype WHERE e.kind='door' ORDER BY t.id, e.id",
        class: "IFCDOORTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[".NOTDEFINED.", ".F.", "$"],
    },
    Spec {
        kind: "opening_fill",
        sql: "SELECT t.id, t.name, e.id FROM opening e JOIN elem_type t ON t.id=e.etype WHERE e.kind='window' ORDER BY t.id, e.id",
        class: "IFCWINDOWTYPE",
        predefined: ".NOTDEFINED.",
        tail: &[".NOTDEFINED.", ".F.", "$"],
    },
    Spec {
        kind: "strip_footing",
        sql: "SELECT t.id, t.name, e.id FROM strip_footing e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCFOOTINGTYPE",
        predefined: ".STRIP_FOOTING.",
        tail: &[],
    },
    // a raft is an IfcSlab BASESLAB
    Spec {
        kind: "raft",
        sql: "SELECT t.id, t.name, e.id FROM raft e JOIN elem_type t ON t.id=e.etype ORDER BY t.id, e.id",
        class: "IFCSLABTYPE",
        predefined: ".BASESLAB.",
        tail: &[],
    },
];

/// `prop` kind of the rows of `kind`: a door or window keeps its values on its opening.
fn prop_kind(kind: &str) -> &str {
    if kind == "opening_fill" {
        "opening"
    } else {
        kind
    }
}

/// GlobalId of the type object element `el` had in the file it was imported from.
pub(super) fn kept_type(model: &Model, kind: &str, el: i64) -> Option<String> {
    model
        .sql()
        .query_row(
            "SELECT value FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
            rusqlite::params![prop_kind(kind), el, crate::ifc::import::TYPE_GID],
            |r| r.get::<_, String>(0),
        )
        .ok()
}

pub(super) fn write(c: &mut Ctx, model: &Model, base: [u32; 4], comp_typed: &HashSet<u32>) -> Result<(), String> {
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
            let key = (sp.kind.to_string(), el);
            let mut ents: Vec<u32> = c
                .elem_parts
                .get(&key)
                .cloned()
                .unwrap_or_else(|| c.prod.get(&key).copied().into_iter().collect());
            // a door or window filled by a component has the component's type
            ents.retain(|e| !comp_typed.contains(e));
            // a pile cannot take the IfcFootingType of its row
            ents.retain(|e| c.class_of.get(e).is_none_or(|k| k != "IFCPILE"));
            if !ents.is_empty() {
                let kept = kept_type(model, sp.kind, el);
                let e = by.entry((ty, kept)).or_insert_with(|| (name, vec![], vec![]));
                e.1.extend(ents);
                e.2.push(el);
            }
        }
        // a kept id another entity already has: those elements join the model type's own
        let mut own: BTreeMap<i64, (String, Vec<u32>)> = BTreeMap::new();
        let mut kept: Vec<(i64, String, String, Vec<u32>, Vec<i64>)> = vec![];
        for ((ty, g), (name, members, els)) in by {
            match g.filter(|g| c.g.claim(g)) {
                Some(g) => kept.push((ty, g, name, members, els)),
                None => own.entry(ty).or_insert_with(|| (name, vec![])).1.extend(members),
            }
        }
        // ApplicableOccurrence, HasPropertySets, RepresentationMaps, Tag, ElementType, PredefinedType
        let mut rest = vec![s(NONE), s(NONE), s(NONE), s(NONE), s(NONE), sp.predefined.to_string()];
        rest.extend(sp.tail.iter().map(|t| t.to_string()));
        for (ty, (name, mut members)) in own {
            members.sort_unstable();
            let file_id = (sp.kind == "wall").then(|| kept_type(model, "wall_type", ty)).flatten();
            let obj = match file_id.filter(|g| c.g.claim(g)) {
                Some(g) => c.rooted_as(sp.class, &g, &name, &rest),
                None => c.rooted(sp.class, &format!("{}-type", sp.kind), ty, &name, &rest),
            };
            c.rel(
                "IFCRELDEFINESBYTYPE",
                &format!("{}-type-rel", sp.kind),
                ty,
                &[list(&members), r(obj)],
            );
        }
        for (k, (ty, g, name, members, els)) in kept.into_iter().enumerate() {
            // the sets the file had on this type, read back from its first element
            let sets = super::userprops::type_sets(c, model, base, prop_kind(sp.kind), els[0]);
            let mut rest = rest.clone();
            if !sets.is_empty() {
                rest[1] = list(&sets);
                c.type_sets_on_type.extend(els.iter().map(|e| (prop_kind(sp.kind).to_string(), *e)));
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
    other_kept(c, model, base, comp_typed)
}

/// Elements of other tables (meshes of a foreign file) keep the type object of the file with
/// the sets only that type had: the type is written here, with the sets, for the elements
/// that carry any; the schema pass writes the others bare. Elements a component type already
/// types (`comp_typed`) keep that one.
fn other_kept(c: &mut Ctx, model: &Model, base: [u32; 4], comp_typed: &HashSet<u32>) -> Result<(), String> {
    let sql = "SELECT t.kind, t.ref, c.value, t.value, COALESCE(n.value, '') FROM prop t          JOIN prop c ON c.kind=t.kind AND c.ref=t.ref AND c.key='IFC.TypeClass'          JOIN prop s ON s.kind=t.kind AND s.ref=t.ref AND s.key=?2          LEFT JOIN prop n ON n.kind=t.kind AND n.ref=t.ref AND n.key='IFC.Type'          WHERE t.key=?1 ORDER BY t.kind, t.ref";
    let rows: Vec<(String, i64, String, String, String)> = {
        let mut q = model.sql().prepare(sql).map_err(|e| e.to_string())?;
        let v = q
            .query_map(
                rusqlite::params![crate::ifc::import::TYPE_GID, crate::ifc::import::TYPE_SETS],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        v
    };
    let mut by: BTreeMap<String, (String, String, Vec<(String, i64, u32)>)> = BTreeMap::new();
    for (kind, el, class, guid, name) in rows {
        if SPECS.iter().any(|sp| prop_kind(sp.kind) == kind) || !crate::ifc::step::is_global_id(&guid) {
            continue;
        }
        if let Some(&ent) = c.prod.get(&(kind.clone(), el)).filter(|e| !comp_typed.contains(*e)) {
            by.entry(guid).or_insert_with(|| (class.to_ascii_uppercase(), name, vec![])).2.push((kind, el, ent));
        }
    }
    for (k, (guid, (class, name, els))) in by.into_iter().enumerate() {
        let Some(mut a) = super::post::bare_type(&class, crate::ifc::schema_spec::IfcSchema::Ifc4, &guid, NONE, &name) else {
            continue;
        };
        let (kind, el, _) = &els[0];
        let sets = super::userprops::type_sets(c, model, base, kind, *el);
        if sets.is_empty() || a.len() < 6 || !c.g.claim(&guid) {
            continue;
        }
        a[5] = list(&sets);
        c.type_sets_on_type.extend(els.iter().map(|(kd, e, _)| (kd.clone(), *e)));
        let obj = c.rooted_as(&class, &guid, &name, &a[4..]);
        let members: Vec<u32> = els.iter().map(|e| e.2).collect();
        c.rel("IFCRELDEFINESBYTYPE", "other-kept-type-rel", 1_000_000 + k as i64, &[list(&members), r(obj)]);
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
