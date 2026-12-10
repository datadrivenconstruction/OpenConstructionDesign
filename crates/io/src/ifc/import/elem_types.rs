// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects read back: IfcStairType, IfcRailingType, IfcCurtainWallType, IfcRampType and IfcFootingType (isolated or strip; through
//! IfcRelDefinesByType) give the element a type of `ddc_model::elem_types`; the name of an
//! IfcWallType or IfcSlabType names the wall or slab type made from the layer set.

use std::collections::HashMap;

use super::{PElem, Rd, StepFile};

/// Type name of plan element `kind`[`index`].
#[derive(Debug, Clone, PartialEq)]
pub struct PElemType {
    pub kind: &'static str,
    pub index: usize,
    pub name: String,
}

/// Element kinds a type object of `class` can type (a footing type is isolated or strip).
fn kinds_of(class: &str) -> Option<&'static [&'static str]> {
    Some(match class {
        "IFCSTAIRTYPE" => &["stair"],
        "IFCRAILINGTYPE" => &["railing"],
        "IFCCURTAINWALLTYPE" => &["curtain_wall"],
        "IFCRAMPTYPE" => &["ramp"],
        "IFCFOOTINGTYPE" => &["iso_footing", "strip_footing"],
        _ => return None,
    })
}

/// Name of the type object `t`, when it is of class `class` and named.
fn named(f: &StepFile, t: u32, class: &str) -> Option<String> {
    if f.type_of(t)? != class {
        return None;
    }
    let n = Rd::arg(f.get(t)?, 2).as_str()?;
    let n = n.trim();
    (!n.is_empty()).then(|| n.to_string())
}

/// Name of the wall or slab type object of product `occ` (`class` is IFCWALLTYPE or IFCSLABTYPE).
pub(super) fn type_name(f: &StepFile, typed: &HashMap<u32, u32>, occ: u32, class: &str) -> Option<String> {
    named(f, *typed.get(&occ)?, class)
}

/// Types of the stairs, railings and curtain walls of `elems`, found by their GlobalId.
pub(super) fn collect(f: &StepFile, typed: &HashMap<u32, u32>, elems: &[PElem]) -> Vec<PElemType> {
    let mut by_guid: HashMap<String, (&'static [&'static str], String)> = HashMap::new();
    for (&occ, &t) in typed {
        let Some(kinds) = f.type_of(t).and_then(kinds_of) else { continue };
        let Some(name) = named(f, t, f.type_of(t).unwrap_or_default()) else { continue };
        let Some(guid) = f.get(occ).and_then(|e| Rd::arg(e, 0).as_str().map(str::to_string)) else {
            continue;
        };
        by_guid.insert(guid, (kinds, name));
    }
    elems
        .iter()
        .filter(|e| !e.guid.is_empty())
        .filter_map(|e| {
            let (kinds, name) = by_guid.get(&e.guid)?;
            kinds.contains(&e.kind).then(|| PElemType { kind: e.kind, index: e.index, name: name.clone() })
        })
        .collect()
}
