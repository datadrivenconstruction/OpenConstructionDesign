// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Type objects read back: IfcStairType, IfcRailingType, IfcCurtainWallType, IfcRampType, IfcFootingType (isolated or
//! strip), IfcDoorType and IfcWindowType (through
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
        // the door or window filling an opening; IFC2X3 writes styles
        "IFCDOORTYPE" | "IFCWINDOWTYPE" | "IFCDOORSTYLE" | "IFCWINDOWSTYLE" => &["opening_fill"],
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
    // of two products with one GlobalId the later in the file counts
    let mut in_order: Vec<(u32, u32)> = typed.iter().map(|(&occ, &t)| (occ, t)).collect();
    in_order.sort_unstable();
    for (occ, t) in in_order {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_two_products_with_one_global_id_the_later_names_the_type() {
        let g = "0aB_$9zZ0aB_$9zZ0aB_$9";
        let text = format!(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\n\
             FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
             #1=IFCSTAIR('{g}',$,'S',$,$,$,$,$,$);\n#2=IFCSTAIR('{g}',$,'S',$,$,$,$,$,$);\n\
             #3=IFCSTAIRTYPE('1aB_$9zZ0aB_$9zZ0aB_$9',$,'First',$,$,$,$,$,$,.NOTDEFINED.);\n\
             #4=IFCSTAIRTYPE('2aB_$9zZ0aB_$9zZ0aB_$9',$,'Second',$,$,$,$,$,$,.NOTDEFINED.);\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        let f = StepFile::parse(text.as_bytes()).unwrap();
        let elems = [PElem { kind: "stair", index: 0, guid: g.into(), props: vec![], parts: vec![], mark: None }];
        for _ in 0..64 {
            let typed: HashMap<u32, u32> = [(1, 3), (2, 4)].into();
            let names: Vec<String> = collect(&f, &typed, &elems).into_iter().map(|t| t.name).collect();
            assert_eq!(names, ["Second"]);
        }
    }
}
