// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Classification of the built-in categories: walls, slabs and roofs get a DIN 276 cost group
//! and a Uniclass 2015 system group (IfcClassification, IfcClassificationReference and one
//! IfcRelAssociatesClassification per code). Other systems come in through bSDD.

use std::collections::BTreeMap;

use super::super::step::{list, r, text};
use super::{s, Ctx, NONE};

const DIN: &str = "DIN 276";
const UNICLASS: &str = "Uniclass 2015";

/// (system, code, name) of the categories by (kind, external).
pub(super) fn codes(kind: &str, external: bool) -> Option<[(&'static str, &'static str, &'static str); 2]> {
    Some(match (kind, external) {
        ("wall", true) => [
            (DIN, "330", "Außenwände / Vertikale Baukonstruktionen, außen"),
            (UNICLASS, "Ss_25", "Wall and barrier systems"),
        ],
        ("wall", false) => [
            (DIN, "340", "Innenwände / Vertikale Baukonstruktionen, innen"),
            (UNICLASS, "Ss_25", "Wall and barrier systems"),
        ],
        ("slab", _) => [
            (DIN, "350", "Decken / Horizontale Baukonstruktionen"),
            (UNICLASS, "Ss_30", "Roof, floor and paving systems"),
        ],
        ("roof", _) => [
            (DIN, "360", "Dächer"),
            (UNICLASS, "Ss_30", "Roof, floor and paving systems"),
        ],
        _ => return None,
    })
}

/// `external`: wall id to IsExternal.
pub(super) fn write(c: &mut Ctx, external: &BTreeMap<i64, bool>) {
    // (system, code, name) -> products
    let mut by: BTreeMap<(&str, &str, &str), Vec<u32>> = BTreeMap::new();
    let keys: Vec<((String, i64), u32)> = c.prod.iter().map(|(k, &e)| (k.clone(), e)).collect();
    for ((kind, id), ent) in keys {
        let ext = kind == "wall" && external.get(&id).copied().unwrap_or(false);
        if let Some(cs) = codes(&kind, ext) {
            for k in cs {
                by.entry(k).or_default().push(ent);
            }
        }
    }
    let mut systems: BTreeMap<&str, u32> = BTreeMap::new();
    for ((sys, code, name), ents) in by {
        let cls = *systems.entry(sys).or_insert_with(|| {
            let (source, edition) = if sys == DIN { ("DIN", "2018-12") } else { ("NBS", "2015") };
            c.s.add(
                "IFCCLASSIFICATION",
                &[text(source), text(edition), s(NONE), text(sys), s(NONE), s(NONE), s(NONE)],
            )
        });
        let refe = c.s.add(
            "IFCCLASSIFICATIONREFERENCE",
            &[s(NONE), text(code), text(name), r(cls), s(NONE), s(NONE)],
        );
        let key = format!("auto-class/{sys}/{code}");
        c.rel("IFCRELASSOCIATESCLASSIFICATION", &key, 0, &[list(&ents), r(refe)]);
    }
}
