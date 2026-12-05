// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! bSDD classes of elements (`bSDD.<dictionary>.Uri|Code|Name` properties) as an
//! IfcClassificationReference with Location = the class URI, in one IfcClassification per
//! dictionary and one IfcRelAssociatesClassification per element and dictionary.

use std::collections::BTreeMap;

use rusqlite::types::Value;

use super::super::step::{list, r, text};
use super::userprops::target;
use super::{db, s, Ctx, NONE};

#[derive(Default)]
struct Row {
    uri: String,
    code: String,
    name: String,
}

pub(super) fn write(c: &mut Ctx, model: &ddc_model::Model) -> Result<(), String> {
    let prefix = ddc_model::bsdd::PREFIX;
    let mut st = model
        .sql()
        .prepare("SELECT kind, ref, key, value FROM prop WHERE key LIKE 'bSDD.%' ORDER BY kind, ref, key")
        .or_else(db)?;
    let rows = st
        .query_map([], |x| Ok((x.get::<_, String>(0)?, x.get::<_, i64>(1)?, x.get::<_, String>(2)?, x.get::<_, Value>(3)?)))
        .or_else(db)?
        .collect::<Result<Vec<_>, _>>()
        .or_else(db)?;
    let mut by: BTreeMap<(String, i64, String), Row> = BTreeMap::new();
    for (kind, id, key, v) in rows {
        let (Some(rest), Value::Text(t)) = (key.strip_prefix(prefix), v) else { continue };
        let Some((dict, field)) = rest.rsplit_once('.') else { continue };
        let row = by.entry((kind, id, dict.to_string())).or_default();
        match field {
            "Uri" => row.uri = t,
            "Code" => row.code = t,
            "Name" => row.name = t,
            _ => {}
        }
    }
    let mut systems: BTreeMap<String, u32> = BTreeMap::new();
    let mut refs: BTreeMap<(String, String), u32> = BTreeMap::new();
    for ((kind, id, dict), row) in by {
        if row.uri.is_empty() || !c.prod.contains_key(&(kind.clone(), id)) {
            continue;
        }
        let cls = match systems.get(&dict) {
            Some(&x) => x,
            None => {
                let known = ddc_model::bsdd::dictionaries().iter().find(|d| d.name == dict);
                let (publisher, edition, location) = known.map_or((dict.as_str(), "", ""), |d| (d.publisher.as_str(), d.version.as_str(), d.uri.as_str()));
                let opt = |t: &str| if t.is_empty() { s(NONE) } else { text(t) };
                let x = c.s.add(
                    "IFCCLASSIFICATION",
                    &[text(publisher), opt(edition), s(NONE), text(&dict), s(NONE), opt(location), s(NONE)],
                );
                systems.insert(dict.clone(), x);
                x
            }
        };
        let refe = match refs.get(&(dict.clone(), row.uri.clone())) {
            Some(&x) => x,
            None => {
                let opt = |t: &str| if t.is_empty() { s(NONE) } else { text(t) };
                let x = c.s.add(
                    "IFCCLASSIFICATIONREFERENCE",
                    &[text(&row.uri), opt(&row.code), opt(&row.name), r(cls), s(NONE), s(NONE)],
                );
                refs.insert((dict.clone(), row.uri.clone()), x);
                x
            }
        };
        let ent = target(c, &kind, id);
        c.rel(
            "IFCRELASSOCIATESCLASSIFICATION",
            &format!("bsdd-{kind}-{dict}"),
            id,
            &[list(&[ent]), r(refe)],
        );
    }
    Ok(())
}
