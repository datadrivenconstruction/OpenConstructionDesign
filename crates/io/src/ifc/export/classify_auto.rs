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
fn codes(kind: &str, external: bool) -> Option<[(&'static str, &'static str, &'static str); 2]> {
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

/// `Classification.<system>` properties of the project: (kind, id) -> system -> (code, name).
fn user_codes(model: &ddc_model::Model) -> BTreeMap<(String, i64), BTreeMap<String, (String, String)>> {
    let mut out: BTreeMap<(String, i64), BTreeMap<String, (String, String)>> = BTreeMap::new();
    let Ok(mut st) = model.sql().prepare("SELECT kind, ref, key, value FROM prop WHERE key LIKE 'Classification.%'") else {
        return out;
    };
    let rows = st.query_map([], |r| {
        let v = match r.get::<_, rusqlite::types::Value>(3)? {
            rusqlite::types::Value::Text(t) => t,
            _ => String::new(),
        };
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, v))
    });
    for (kind, id, key, v) in rows.into_iter().flatten().flatten() {
        let v = v.trim();
        let (code, name) = v.split_once(char::is_whitespace).unwrap_or((v, ""));
        if let (Some(sys), false) = (key.strip_prefix("Classification."), code.is_empty()) {
            out.entry((kind, id)).or_default().insert(sys.to_string(), (code.to_string(), name.trim().to_string()));
        }
    }
    out
}

/// `external`: wall id to IsExternal. A `Classification.<system>` property of an element wins
/// over the built-in code of that system: the element carries one reference per system.
pub(super) fn write(c: &mut Ctx, model: &ddc_model::Model, external: &BTreeMap<i64, bool>) {
    let user = user_codes(model);
    // (system, code, name) -> products
    let mut by: BTreeMap<(String, String, String), Vec<u32>> = BTreeMap::new();
    let keys: Vec<((String, i64), u32)> = c.prod.iter().map(|(k, &e)| (k.clone(), e)).collect();
    for ((kind, id), ent) in keys {
        let ext = kind == "wall" && external.get(&id).copied().unwrap_or(false);
        let mut mine: BTreeMap<String, (String, String)> = user.get(&(kind.clone(), id)).cloned().unwrap_or_default();
        for (sys, code, name) in codes(&kind, ext).into_iter().flatten() {
            mine.entry(sys.to_string()).or_insert_with(|| (code.to_string(), name.to_string()));
        }
        for (sys, (code, name)) in mine {
            by.entry((sys, code, name)).or_default().push(ent);
        }
    }
    let mut systems: BTreeMap<String, u32> = BTreeMap::new();
    for ((sys, code, name), ents) in by {
        let cls = *systems.entry(sys.clone()).or_insert_with(|| {
            let (source, edition) = match sys.as_str() {
                DIN => ("DIN", "2018-12"),
                UNICLASS => ("NBS", "2015"),
                other => (other, ""),
            };
            c.s.add(
                "IFCCLASSIFICATION",
                &[text(source), if edition.is_empty() { s(NONE) } else { text(edition) }, s(NONE), text(&sys), s(NONE), s(NONE), s(NONE)],
            )
        });
        let refe = c.s.add(
            "IFCCLASSIFICATIONREFERENCE",
            &[s(NONE), text(&code), if name.is_empty() { s(NONE) } else { text(&name) }, r(cls), s(NONE), s(NONE)],
        );
        let key = format!("auto-class/{sys}/{code}");
        c.rel("IFCRELASSOCIATESCLASSIFICATION", &key, 0, &[list(&ents), r(refe)]);
    }
}
