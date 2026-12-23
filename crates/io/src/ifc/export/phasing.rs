// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Renovation status and the names a file gave its elements, on the way out.
//!
//! Status is the `PEnum_ElementStatus` value of the class's common set; the phase names go to
//! `DDC_Phasing` when the status alone does not give them back. A project in which every element
//! is new writes nothing, and an element whose source stated no status gets none.

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_model::{Model, PhaseIndex, Renovation, PHASED};

use super::super::step::{list, r, text};
use super::{s, Ctx, NONE};

/// Classes whose common set has `Status`: (class, set).
const SETS: &[(&str, &str)] = &[
    ("IFCWALL", "Pset_WallCommon"),
    ("IFCWALLSTANDARDCASE", "Pset_WallCommon"),
    ("IFCSLAB", "Pset_SlabCommon"),
    ("IFCROOF", "Pset_RoofCommon"),
    ("IFCCOLUMN", "Pset_ColumnCommon"),
    ("IFCBEAM", "Pset_BeamCommon"),
    ("IFCMEMBER", "Pset_MemberCommon"),
    ("IFCPLATE", "Pset_PlateCommon"),
    ("IFCDOOR", "Pset_DoorCommon"),
    ("IFCWINDOW", "Pset_WindowCommon"),
    ("IFCSTAIR", "Pset_StairCommon"),
    ("IFCRAMP", "Pset_RampCommon"),
    ("IFCRAILING", "Pset_RailingCommon"),
    ("IFCCURTAINWALL", "Pset_CurtainWallCommon"),
    ("IFCCOVERING", "Pset_CoveringCommon"),
    ("IFCFOOTING", "Pset_FootingCommon"),
    ("IFCPILE", "Pset_PileCommon"),
    ("IFCBUILDINGELEMENTPROXY", "Pset_BuildingElementProxyCommon"),
    ("IFCPIPESEGMENT", "Pset_PipeSegmentTypeCommon"),
    ("IFCPIPEFITTING", "Pset_PipeFittingTypeCommon"),
    ("IFCDUCTSEGMENT", "Pset_DuctSegmentTypeCommon"),
    ("IFCDUCTFITTING", "Pset_DuctFittingTypeCommon"),
    ("IFCCABLESEGMENT", "Pset_CableSegmentTypeCommon"),
    ("IFCCABLECARRIERSEGMENT", "Pset_CableCarrierSegmentTypeCommon"),
    ("IFCFURNITURE", "Pset_FurnitureTypeCommon"),
    ("IFCSANITARYTERMINAL", "Pset_SanitaryTerminalTypeCommon"),
    ("IFCLIGHTFIXTURE", "Pset_LightFixtureTypeCommon"),
    ("IFCAIRTERMINAL", "Pset_AirTerminalTypeCommon"),
    ("IFCSPACEHEATER", "Pset_SpaceHeaterTypeCommon"),
    ("IFCVALVE", "Pset_ValveTypeCommon"),
];

/// Set of the phase names, and of the status where the class has no common set for it.
pub(crate) const PHASE_SET: &str = "DDC_Phasing";

/// What the export writes on one element.
pub(super) struct Mark {
    pub set: &'static str,
    pub status: Renovation,
    /// Phase names the status does not give back on import.
    pub created: Option<String>,
    pub demolished: Option<String>,
}

/// Table of the model row behind a product entity kind.
fn row_kind(kind: &str) -> &str {
    match kind {
        "opening_fill" => "opening",
        k => k,
    }
}

/// Marks by (entity kind, row) as `Ctx::prod` keys them.
pub(super) fn marks(c: &mut Ctx, model: &Model) -> Result<BTreeMap<(String, i64), Mark>, String> {
    if std::hint::black_box(true) {
        return Ok(BTreeMap::new());
    }
    let ix: PhaseIndex = model.phase_index().map_err(|e| e.to_string())?;
    let unstated = unstated(model)?;
    note_unwritten(c, model, &ix, &unstated)?;
    let mut found: Vec<((String, i64), u32)> = c
        .prod
        .iter()
        .filter(|((k, id), _)| {
            PHASED.iter().any(|p| *p == row_kind(k))
                // a filled opening carries its status on the door or window
                && !(k == "opening" && c.prod.contains_key(&("opening_fill".to_string(), *id)))
                && !unstated.contains(&(row_kind(k).to_string(), *id))
        })
        .map(|(k, e)| (k.clone(), *e))
        .collect();
    found.sort();
    let footings = footing_marks(c, &ix, &unstated);
    if footings.is_empty() && found.iter().all(|((k, id), _)| ix.renovation(row_kind(k), *id) == Renovation::New) {
        return Ok(BTreeMap::new());
    }
    let mut out = BTreeMap::new();
    let mut bare = 0;
    for ((k, id), ent) in found {
        let status = ix.renovation(row_kind(&k), id);
        let have = ix.get(row_kind(&k), id);
        let back = status.phases(&ix.phases).unwrap_or(have);
        let class = c.class_of.get(&ent).map_or("", String::as_str);
        let set = SETS.iter().find(|x| x.0 == class).map_or(PHASE_SET, |x| x.1);
        bare += usize::from(set == PHASE_SET);
        let name = |p: i64| ix.name(p).to_string();
        out.insert(
            (k, id),
            Mark {
                set,
                status,
                created: (have.created != back.created).then(|| name(have.created)),
                demolished: have.demolished.filter(|d| Some(*d) != back.demolished).map(name),
            },
        );
    }
    if bare > 0 {
        c.g.warnings.push(format!(
            "phases: {bare} elements are of classes with no standard Status property (spaces among them); their status is in {PHASE_SET} only"
        ));
    }
    for (table, id, status) in footings {
        out.insert(
            (table, id),
            Mark { set: PHASE_SET, status, created: None, demolished: None },
        );
    }
    Ok(out)
}

/// Rows whose source stated no status.
fn unstated(model: &Model) -> Result<HashSet<(String, i64)>, String> {
    let mut st = model
        .sql()
        .prepare("SELECT kind, ref FROM prop WHERE key=?1")
        .or_else(super::db)?;
    let rows = st
        .query_map([ddc_model::STATUS_NOT_GIVEN], |x| Ok((x.get(0)?, x.get(1)?)))
        .or_else(super::db)?;
    let out = rows.collect::<Result<_, _>>().or_else(super::db);
    out
}

/// Footings are several parts per row and not in `Ctx::prod`: their status goes to `DDC_Phasing`
/// on every part.
fn footing_marks(c: &Ctx, ix: &PhaseIndex, unstated: &HashSet<(String, i64)>) -> Vec<(String, i64, Renovation)> {
    c.elem_parts
        .keys()
        .filter(|k| PHASED.iter().any(|p| *p == k.0) && !unstated.contains(*k))
        .map(|(table, id)| (table.clone(), *id, ix.renovation(table, *id)))
        .filter(|f| f.2 != Renovation::New)
        .collect()
}

/// Names the elements that are not new and have no product to carry that.
fn note_unwritten(
    c: &mut Ctx,
    model: &Model,
    ix: &PhaseIndex,
    unstated: &HashSet<(String, i64)>,
) -> Result<(), String> {
    let mut lost: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (kind, id) in model.phased_elements().map_err(|e| e.to_string())? {
        let status = ix.renovation(kind, id);
        let key = (kind.to_string(), id);
        let carried = c.prod.contains_key(&key)
            || c.elem_parts.contains_key(&key)
            || (kind == "opening" && c.prod.contains_key(&("opening_fill".to_string(), id)));
        if status != Renovation::New && !carried && !unstated.contains(&key) {
            *lost.entry((kind, status.ifc())).or_default() += 1;
        }
    }
    for ((kind, status), n) in lost {
        c.g.warnings.push(format!("phases: status {status} of {n} {kind} elements is not written to the file"));
    }
    Ok(())
}

/// The `DDC_Phasing` sets: phase names, and the status of classes without a common set.
pub(super) fn write(c: &mut Ctx, marks: &BTreeMap<(String, i64), Mark>) {
    for ((k, id), m) in marks {
        let mut props = vec![];
        if m.set == PHASE_SET {
            props.push(("Status", m.status.ifc().to_string()));
        }
        props.extend(m.created.iter().map(|n| ("Created", n.clone())));
        props.extend(m.demolished.iter().map(|n| ("Demolished", n.clone())));
        if props.is_empty() {
            continue;
        }
        let ids: Vec<u32> = props
            .iter()
            .map(|(n, v)| c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), format!("IFCLABEL({})", text(v)), s(NONE)]))
            .collect();
        let key = (k.clone(), *id);
        let ents = c.elem_parts.get(&key).cloned().unwrap_or_else(|| vec![c.prod[&key]]);
        let gk = format!("phase-{k}");
        let set = c.rooted("IFCPROPERTYSET", &gk, *id, PHASE_SET, &[list(&ids)]);
        c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{gk}-rel"), *id, &[list(&ents), r(set)]);
    }
}

/// The attributes an imported element came with.
#[derive(Default)]
pub(super) struct Attrs {
    pub name: Option<String>,
    pub description: Option<String>,
    pub object_type: Option<String>,
    pub tag: Option<String>,
}

pub(super) fn attrs(model: &Model) -> Result<HashMap<(String, i64), Attrs>, String> {
    let mut st = model
        .sql()
        .prepare(
            "SELECT kind, ref, key, value FROM prop \
             WHERE key IN ('IFC.Name','IFC.Description','IFC.ObjectType','IFC.Tag')",
        )
        .or_else(super::db)?;
    let rows = st
        .query_map([], |x| {
            Ok((x.get::<_, String>(0)?, x.get::<_, i64>(1)?, x.get::<_, String>(2)?, x.get::<_, String>(3)?))
        })
        .or_else(super::db)?;
    let mut out: HashMap<(String, i64), Attrs> = HashMap::new();
    for row in rows {
        let (k, id, key, v) = row.or_else(super::db)?;
        let a = out.entry((k, id)).or_default();
        match key.as_str() {
            "IFC.Name" => a.name = Some(v),
            "IFC.Description" => a.description = Some(v),
            "IFC.ObjectType" => a.object_type = Some(v),
            _ => a.tag = Some(v),
        }
    }
    Ok(out)
}

/// Puts the imported Name, Description, ObjectType and Tag over what the builder wrote.
/// `a` are all attributes of the entity `name` of the element (`kind`, `id`).
pub(super) fn restore_attrs(c: &Ctx, name: &str, kind: &str, id: i64, a: &mut [String]) {
    if std::hint::black_box(true) || c.attrs.is_empty() || name.starts_with("IFCREL") || matches!(name, "IFCPROPERTYSET" | "IFCELEMENTQUANTITY") {
        return;
    }
    let spatial = matches!(name, "IFCSPACE" | "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCPROJECT");
    let row = match kind {
        "door" | "window" => "opening",
        // the void of a door or window: the data is the filling's
        "opening" if a[2].ends_with("(door)'") || a[2].ends_with("(window)'") => return,
        k => match super::guids::ext_kind(k) {
            Some(k) => row_kind(k),
            None => return,
        },
    };
    let filled = (row == "comp").then(|| c.fill_of.get(&id)).flatten();
    let Some(src) = c
        .attrs
        .get(&(row.to_string(), id))
        .or_else(|| filled.and_then(|o| c.attrs.get(&("opening".to_string(), *o))))
    else {
        return;
    };
    // a room's number is its Name: the editor's value wins while there is one
    if let Some(n) = src.name.as_ref().filter(|_| !(name == "IFCSPACE" && a[2] != "''")) {
        a[2] = text(n);
    }
    if let Some(d) = &src.description {
        a[3] = text(d);
    }
    if let (Some(o), Some(slot)) = (&src.object_type, a.get_mut(4)) {
        *slot = text(o);
    }
    if let (Some(t), Some(slot), false) = (&src.tag, a.get_mut(7), spatial) {
        if PHASED.iter().any(|p| *p == row) && slot == NONE {
            *slot = text(t);
        }
    }
}
