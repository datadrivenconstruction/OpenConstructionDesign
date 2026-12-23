// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Renovation status on the way out.
//!
//! Status is the `PEnum_ElementStatus` value of the class's common set; the phase names go to
//! `DDC_Phasing` when the status alone does not give them back. A project in which every element
//! is new writes nothing.

use std::collections::{BTreeMap, HashMap};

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
    let ix: PhaseIndex = model.phase_index().map_err(|e| e.to_string())?;
    let mut found: Vec<((String, i64), u32)> = c
        .prod
        .iter()
        .filter(|((k, id), _)| {
            PHASED.iter().any(|p| *p == row_kind(k))
                // a filled opening carries its status on the door or window
                && !(k == "opening" && c.prod.contains_key(&("opening_fill".to_string(), *id)))
        })
        .map(|(k, e)| (k.clone(), *e))
        .collect();
    found.sort();
    if found.iter().all(|((k, id), _)| ix.renovation(row_kind(k), *id) == Renovation::New) {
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
    Ok(out)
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
        let ent = c.prod[&(k.clone(), *id)];
        let gk = format!("phase-{k}");
        let set = c.rooted("IFCPROPERTYSET", &gk, *id, PHASE_SET, &[list(&ids)]);
        c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{gk}-rel"), *id, &[list(&[ent]), r(set)]);
    }
}
