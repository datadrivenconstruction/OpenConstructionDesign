// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A project read by a version that kept some measures as the file's own numbers (300 for
//! 300 l/s, 21.5 "K" for 21.5 °C), read again: see [`ddc_model::source::Restate`].

use std::collections::{HashMap, HashSet};

use ddc_model::source::{enc, Merge, Restate};
use ddc_model::{Error, Snapshots};
use rusqlite::{params, Connection, OptionalExtension};

use super::commit::sql_value;
use super::{PProp, MASS_IN_KG, MEASURES_IN_SI};

/// Puts the values of the linked elements `elems` (GlobalId, properties of the file) into today's
/// units; the GlobalIds of the rows it rewrote.
pub(super) fn run<'a>(
    db: &Connection,
    snaps: &mut Snapshots,
    merge: &mut Merge,
    elems: impl Iterator<Item = (&'a str, &'a [PProp])>,
    linked: &HashMap<String, (String, i64)>,
) -> Result<HashSet<String>, Error> {
    let mut out = HashSet::new();
    let version: Option<String> = db
        .query_row("SELECT reader_version FROM src_file WHERE source=?1 AND format='ifc'", [merge.source()], |r| r.get(0))
        .optional()?;
    let Some(version) = version.filter(|v| !v.contains(MEASURES_IN_SI)) else { return Ok(out) };
    let in_kg = version.ends_with(MASS_IN_KG);
    let mut seen: HashSet<&str> = HashSet::new();
    // (GlobalId, key) of the file's temperatures; whether some are kelvin, and some are not
    let mut warm: HashSet<(&str, &str)> = HashSet::new();
    let (mut kelvin, mut other) = (false, false);
    for (guid, props) in elems {
        for p in props {
            let then = p.was.as_deref().map(|w| w.unit);
            if then == Some("K") || p.unit == "K" {
                warm.insert((guid, p.key.as_str()));
                other |= then == Some("K");
                kelvin |= then.is_none();
            }
        }
        let Some((kind, id)) = linked.get(guid).filter(|_| !guid.is_empty() && seen.insert(guid)) else { continue };
        let mut list = vec![];
        for p in props {
            let Some(w) = p.was.as_deref().filter(|w| !(w.before_kg && in_kg)) else { continue };
            // a parameter keeps the file's number in its own unit (`uparams`)
            if *id > 0 && super::uparams::is_param(&p.key) && super::uparams::held(db, kind, *id, p)? {
                continue;
            }
            list.push(Restate {
                key: p.key.clone(),
                was: enc(&sql_value(&w.value)),
                was_unit: w.unit.to_string(),
                now: enc(&sql_value(&p.value)),
                now_unit: p.unit.clone(),
                k: w.k,
                off: w.off,
            });
        }
        if !list.is_empty() && merge.restate(db, snaps, (guid, kind.as_str(), *id), &list)? {
            out.insert(guid.to_string());
        }
    }
    // a "K" the file no longer has a temperature for was one only if all of the file's are
    if other || !kelvin {
        let of: HashMap<(&str, i64), &str> = linked.iter().map(|(g, (kind, id))| ((kind.as_str(), *id), g.as_str())).collect();
        let rows: Vec<(String, i64, String)> = db
            .prepare("SELECT kind, ref, key FROM prop WHERE unit='K'")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        for (kind, id, key) in rows {
            let Some(guid) = of.get(&(kind.as_str(), id)).filter(|g| !warm.contains(&(**g, key.as_str()))) else { continue };
            snaps.save(db, "prop", "ref", id)?;
            db.prepare_cached("UPDATE prop SET unit='' WHERE kind=?1 AND ref=?2 AND key=?3")?.execute(params![kind, id, key])?;
            out.insert((*guid).to_string());
        }
    }
    Ok(out)
}
