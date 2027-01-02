// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Property edits: only the lines that hold the value change. A property or set shared with other
//! elements is not touched; the edited element gets its own copy instead.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use ddc_model::source::{enc, uparam_slot, SqlValue, UPARAM_FIELD};
use ddc_model::Model;
use rusqlite::OptionalExtension;
use serde_json::Value as J;

use super::lines::{
    join_args, list_items, owned, ref_list, single_ref, split_top, string_arg, upper,
};
use super::refs::{probe, Index, Probe};
use super::{
    doubt, failed, Out, PatchError, PropEdit, Units, DOUBT_STRUCTURE, REASON_MASS, REASON_PROP,
};
use crate::ifc::import::{unfit, OwnUnit, MASS_IN_KG, MEASURES_IN_SI, OWN_SET, PLAIN_SET};
use crate::ifc::step::{real, text};
use crate::ifc::schema_spec::IfcSchema;
use crate::job::Progress;

const DEFINES: &str = "IFCRELDEFINESBYPROPERTIES";
/// Key prefixes the importer derives from something other than a property set.
const DERIVED: [&str; 3] = ["IFC.", "Material.", "type."];

fn is_text_wrapper(w: &str) -> bool {
    matches!(
        w,
        "" | "IFCLABEL" | "IFCTEXT" | "IFCIDENTIFIER" | "IFCDESCRIPTIVEMEASURE"
    )
}

fn wrapper(v: &[u8]) -> String {
    v.iter()
        .position(|c| *c == b'(')
        .map_or_else(String::new, |i| upper(&v[..i]))
}

/// The unit a value of measure `w`, a length, area, volume, mass or angle, is read in.
fn base_label(w: &str) -> Option<&'static str> {
    Some(match w {
        "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => "m",
        "IFCAREAMEASURE" => "m2",
        "IFCVOLUMEMEASURE" => "m3",
        "IFCMASSMEASURE" => "kg",
        "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => "deg",
        _ => return None,
    })
}

/// The unit a quantity is read in.
fn quantity_label(ty: &str) -> &'static str {
    match ty {
        "IFCQUANTITYLENGTH" => "m",
        "IFCQUANTITYAREA" => "m2",
        "IFCQUANTITYVOLUME" => "m3",
        "IFCQUANTITYWEIGHT" => "kg",
        "IFCQUANTITYTIME" => "s",
        _ => "",
    }
}

fn unit_wrapper(unit: &str) -> Option<&'static str> {
    Some(match unit {
        "m" => "IFCLENGTHMEASURE",
        "m2" => "IFCAREAMEASURE",
        "m3" => "IFCVOLUMEMEASURE",
        "deg" => "IFCPLANEANGLEMEASURE",
        _ => return None,
    })
}

fn integral(x: f64) -> Option<i64> {
    (x.fract() == 0.0 && x.abs() < 9e15).then_some(x as i64)
}

/// The value as STEP text, in the file's units, keeping the old wrapper where it fits. `raw`: see
/// [`OwnUnit::number`].
pub(super) fn value_token(prev: Option<&[u8]>, v: &J, unit: &str, u: &Units, raw: bool) -> Option<Vec<u8>> {
    let w = prev.map(wrapper).unwrap_or_default();
    let number = |x: f64, w: &str| -> Option<String> {
        // millimetres given here are not metres
        if !unit.is_empty() && base_label(w).is_some_and(|l| l != unit) {
            return None;
        }
        Some(match w {
            "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => {
                format!("{w}({})", real(x / u.length))
            }
            "IFCAREAMEASURE" => format!("{w}({})", real(x / u.area)),
            "IFCVOLUMEMEASURE" => format!("{w}({})", real(x / u.volume)),
            "IFCMASSMEASURE" => format!("{w}({})", real(x / u.mass)),
            "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => {
                format!("{w}({})", real(x.to_radians() / u.angle))
            }
            "IFCBOOLEAN" | "IFCLOGICAL" => match integral(x)? {
                0 => format!("{w}(.F.)"),
                1 => format!("{w}(.T.)"),
                _ => return None,
            },
            "IFCINTEGER" | "IFCCOUNTMEASURE" => format!("{w}({})", integral(x)?),
            _ => format!("{w}({})", real(u.number(w, x, unit, raw)?)),
        })
    };
    let s = match v {
        J::Bool(b) => match w.as_str() {
            "IFCLOGICAL" => format!("IFCLOGICAL(.{}.)", if *b { 'T' } else { 'F' }),
            _ => format!("IFCBOOLEAN(.{}.)", if *b { 'T' } else { 'F' }),
        },
        J::Number(n) => {
            let x = n.as_f64()?;
            if !x.is_finite() {
                return None;
            }
            if is_text_wrapper(&w) {
                match (unit_wrapper(unit), n.as_i64()) {
                    (Some(m), _) => number(x, m)?,
                    (None, Some(i)) => format!("IFCINTEGER({i})"),
                    (None, None) => format!("IFCREAL({})", real(x)),
                }
            } else {
                number(x, &w)?
            }
        }
        J::String(t) if t.starts_with('\u{0}') => return None,
        J::String(t) if is_text_wrapper(&w) => {
            let name = if w.is_empty() { "IFCLABEL" } else { w.as_str() };
            format!("{name}({})", text(t))
        }
        _ => return None,
    };
    Some(s.into_bytes())
}

/// The value in the unit the property names itself; `None` when it does not fit.
fn own_token(prev: &[u8], x: f64, unit: &str, own: &OwnUnit, raw: bool) -> Option<Vec<u8>> {
    let w = wrapper(prev);
    let x = own.number(x, unit, raw).filter(|x| x.is_finite())?;
    let n = match w.as_str() {
        "IFCINTEGER" | "IFCCOUNTMEASURE" => integral(x)?.to_string(),
        "IFCBOOLEAN" | "IFCLOGICAL" => return None,
        _ => real(x),
    };
    Some(format!("{w}({n})").into_bytes())
}

/// Value `x` of a project parameter over the value `old` of the file.
fn param_token(old: &[u8], x: f64, (ptype, punit): (&str, &str), u: &Units, own: Option<&OwnUnit>, raw: bool) -> Option<Vec<u8>> {
    let w = wrapper(old);
    let base = own.map(|o| o.label).or(base_label(&w));
    let read = base.or_else(|| u.declared(&w).map(|d| d.label)).unwrap_or_default();
    let measured = matches!(read, "" | "m" | "m2" | "m3" | "kg" | "deg");
    match unfit(ptype, punit, x, read).filter(|_| measured || !raw) {
        Some(x) => match own {
            Some(own) => own_token(old, x, read, own, false),
            None => value_token(Some(old), &J::from(x), read, u, false),
        },
        None => own_token(old, x, "", &OwnUnit { k: 1.0, off: 0.0, label: "" }, false),
    }
}

/// New value of a quantity line, in the file's units; `None` when it does not fit.
fn quantity_value(ty: &str, v: &J, unit: &str, u: &Units, raw: bool) -> Option<Vec<u8>> {
    if !unit.is_empty() && unit != quantity_label(ty) {
        return None;
    }
    let x = v.as_f64().filter(|x| x.is_finite())?;
    let k = match ty {
        "IFCQUANTITYLENGTH" => u.length,
        "IFCQUANTITYAREA" => u.area,
        "IFCQUANTITYVOLUME" => u.volume,
        "IFCQUANTITYWEIGHT" => u.mass,
        "IFCQUANTITYTIME" if !raw => u.time(),
        "IFCQUANTITYTIME" | "IFCQUANTITYCOUNT" => 1.0,
        _ => return None,
    };
    Some(real(x / k).into_bytes())
}

/// The argument that names the own unit of a weight quantity or of a mass property.
fn mass_unit_arg(p: &Probe) -> Option<usize> {
    match p.ty.as_str() {
        "IFCQUANTITYWEIGHT" => Some(2),
        "IFCPROPERTYSINGLEVALUE" => {
            let value = split_top(&p.args).get(2).map(|v| wrapper(v));
            (value.as_deref() == Some("IFCMASSMEASURE")).then_some(3)
        }
        _ => None,
    }
}

/// The name of a set or a property from its raw argument.
fn name_of(p: &Probe, at: usize) -> Option<String> {
    split_top(&p.args).get(at).and_then(|a| string_arg(a))
}

fn items_of(p: &Probe) -> Vec<u32> {
    let at = if p.ty == "IFCELEMENTQUANTITY" { 5 } else { 4 };
    split_top(&p.args)
        .get(at)
        .and_then(|a| list_items(a))
        .map(|l| l.iter().filter_map(|t| single_ref(t)).collect())
        .unwrap_or_default()
}

/// Row's filler, whose property sets the importer merged into the opening row.
fn fill_guid(model: &Model, source: &str, id: i64) -> Result<Option<String>, PatchError> {
    model
        .sql()
        .query_row(
            "SELECT guid FROM ext_ref WHERE source=?1 AND kind='opening_fill' AND ref=?2",
            rusqlite::params![source, id],
            |r| r.get(0),
        )
        .optional()
        .map_err(failed)
}

fn unit_of(model: &Model, kind: &str, id: i64, key: &str) -> String {
    model
        .sql()
        .query_row(
            "SELECT unit FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
            rusqlite::params![kind, id, key],
            |r| r.get::<_, String>(0),
        )
        .unwrap_or_default()
}

/// Type and unit of the project parameter an edit is a value of; None: a property of the row.
fn param_of(model: &Model, e: &PropEdit) -> Result<Option<(String, String)>, PatchError> {
    let field = format!("p:{}", e.key);
    let Some(name) = field.strip_prefix(UPARAM_FIELD) else { return Ok(None) };
    let slot = uparam_slot(model.sql(), &e.kind, e.id, name).map_err(failed)?;
    let Some((id, _, _)) = slot else { return Ok(None) };
    let q = "SELECT ptype, unit FROM pparam WHERE id=?1";
    model.sql().query_row(q, [id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(failed)
}

fn plain_name(key: &str) -> Option<&str> {
    key.strip_prefix(PLAIN_SET)?.strip_prefix('.').filter(|k| !k.is_empty() && !k.contains('.'))
}

fn stored(model: &Model, kind: &str, id: i64, key: &str) -> Result<Option<J>, PatchError> {
    let q = "SELECT value FROM prop WHERE kind=?1 AND ref=?2 AND key=?3";
    let mut st = model.sql().prepare_cached(q).map_err(failed)?;
    let v = st.query_row(rusqlite::params![kind, id, key], |r| r.get::<_, SqlValue>(0)).optional().map_err(failed)?;
    Ok(v.map(|v| enc(&v)))
}

/// A new `Properties.X` takes the line a plain `X` may have there: `X` is written again, elsewhere.
fn displaced(model: &Model, edits: &[PropEdit]) -> Result<Vec<PropEdit>, PatchError> {
    let known: HashSet<(&str, i64, &str)> = edits.iter().map(|e| (e.kind.as_str(), e.id, e.key.as_str())).collect();
    let mut out = vec![];
    for e in edits.iter().filter(|e| !e.value.is_null()) {
        let Some(key) = plain_name(&e.key).filter(|k| !known.contains(&(e.kind.as_str(), e.id, *k))) else { continue };
        if let Some(value) = stored(model, &e.kind, e.id, key)? {
            out.push(PropEdit { key: key.to_string(), value, ..e.clone() });
        }
    }
    Ok(out)
}

/// The names the file may have for the key, the one for a new line last. One without a set name
/// stands in [`PLAIN_SET`], or in [`OWN_SET`] when the row has a key of that name too.
fn file_keys(model: &Model, e: &PropEdit, named: &HashSet<(&str, i64, &str)>) -> Result<Vec<String>, PatchError> {
    if e.key.contains('.') {
        return Ok(vec![e.key.clone()]);
    }
    if e.key.is_empty() || e.key.starts_with("DDC_") {
        return Ok(vec![]);
    }
    let mut out = vec![format!("{OWN_SET}.{}", e.key)];
    let key = format!("{PLAIN_SET}.{}", e.key);
    let taken = named.contains(&(e.kind.as_str(), e.id, key.as_str())) || stored(model, &e.kind, e.id, &key)?.is_some();
    if !taken {
        out.push(key);
    }
    Ok(out)
}

/// One change inside a set an owner already has: `None` removes the property.
struct InSet {
    item: u32,
    value: Option<J>,
    unit: String,
    /// Type and unit of the project parameter it is a value of.
    param: Option<(String, String)>,
    kind: String,
    /// The model row and the edited key.
    id: i64,
    key: String,
}

/// A property with no line in the file: a new set of this name on the owner.
struct NewProp {
    name: String,
    value: J,
    unit: String,
    kind: String,
    id: i64,
    key: String,
}

pub(super) fn owner_token(ix: &Index, old: Option<&[u8]>) -> Option<Vec<u8>> {
    match (ix.schema, old) {
        (_, Some(t)) => Some(t.to_vec()),
        (Some(IfcSchema::Ifc2x3), None) => ix.owner.map(|h| format!("#{h}").into_bytes()),
        _ => Some(b"$".to_vec()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply(
    model: &Model,
    source: &str,
    ix: &Index,
    src: &Path,
    u: &Units,
    own: &HashMap<u32, OwnUnit>,
    edits: &[PropEdit],
    o: &mut Out,
    ctl: Option<&Arc<Progress>>,
) -> Result<(), PatchError> {
    let is_cls = |e: &PropEdit| {
        e.key
            .strip_prefix("Classification.")
            .is_some_and(|s| !s.is_empty())
    };
    if edits.iter().any(is_cls) {
        let cls: Vec<&PropEdit> = edits.iter().filter(|e| is_cls(e)).collect();
        classify(model, source, ix, src, &cls, o, ctl)?;
        let rest: Vec<PropEdit> = edits.iter().filter(|e| !is_cls(e)).cloned().collect();
        return apply(model, source, ix, src, u, own, &rest, o, ctl);
    }
    let mut all = edits.to_vec();
    all.extend(displaced(model, edits)?);
    let edits = all.as_slice();
    // who may hold each edited property: the element and, for an opening row, its filler
    let mut owners: Vec<Vec<u32>> = Vec::with_capacity(edits.len());
    let mut psets: HashSet<u32> = HashSet::new();
    for e in edits {
        let mut ids = vec![];
        if let Some(i) = ix.rooted.get(&e.guid) {
            ids.push(*i);
        }
        if e.kind == "opening" {
            if let Some(g) = fill_guid(model, source, e.id)? {
                if let Some(i) = ix.rooted.get(&g) {
                    ids.push(*i);
                }
            }
        }
        ids.retain(|i| !o.remove.contains(i));
        for i in &ids {
            for r in ix.rels_of(*i, DEFINES) {
                if let Some(p) = split_top(&r.args).get(5).and_then(|v| single_ref(v)) {
                    psets.insert(p);
                }
            }
        }
        owners.push(ids);
    }
    let sets = if psets.is_empty() {
        HashMap::new()
    } else {
        probe(src, &psets, ctl)?
    };
    let wanted: HashSet<u32> = sets.values().flat_map(items_of).collect();
    let items = if wanted.is_empty() {
        HashMap::new()
    } else {
        probe(src, &wanted, ctl)?
    };

    let mut groups: BTreeMap<(u32, u32), Vec<InSet>> = BTreeMap::new();
    let mut fresh: BTreeMap<(u32, String), Vec<NewProp>> = BTreeMap::new();
    let named = edits.iter().filter(|e| e.key.starts_with(PLAIN_SET)).map(|e| (e.kind.as_str(), e.id, e.key.as_str())).collect();
    for (e, ids) in edits.iter().zip(&owners) {
        let Some(&first) = ids.first() else {
            o.deny(&e.kind, e.id, &format!("p:{}", e.key), REASON_PROP);
            continue;
        };
        let keys = file_keys(model, e, &named)?;
        let Some(key) = keys.last() else {
            if !e.value.is_null() {
                o.deny(&e.kind, e.id, &format!("p:{}", e.key), REASON_PROP);
            }
            continue;
        };
        let unit = unit_of(model, &e.kind, e.id, &e.key);
        let param = param_of(model, e)?;
        let mut found = false;
        'owners: for (key, &owner) in keys.iter().flat_map(|k| ids.iter().map(move |i| (k, i))) {
            for r in ix.rels_of(owner, DEFINES) {
                let Some(ps) = split_top(&r.args).get(5).and_then(|v| single_ref(v)) else {
                    continue;
                };
                let Some(set) = sets.get(&ps) else { continue };
                let Some(rest) = name_of(set, 2)
                    .and_then(|n| key.strip_prefix(&format!("{n}.")).map(str::to_string))
                else {
                    continue;
                };
                for it in items_of(set) {
                    if items.get(&it).and_then(|p| name_of(p, 0)).as_deref() == Some(rest.as_str())
                    {
                        let value = (!e.value.is_null()).then(|| e.value.clone());
                        groups.entry((owner, ps)).or_default().push(InSet {
                            item: it,
                            value,
                            unit: unit.clone(),
                            param: param.clone(),
                            kind: e.kind.clone(),
                            id: e.id,
                            key: e.key.clone(),
                        });
                        found = true;
                        break 'owners;
                    }
                }
            }
        }
        if found || e.value.is_null() {
            continue;
        }
        let split = key
            .split_once('.')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty());
        match split {
            Some((set, name)) if !DERIVED.iter().any(|d| key.starts_with(d)) => {
                fresh
                    .entry((first, set.to_string()))
                    .or_default()
                    .push(NewProp {
                        name: name.to_string(),
                        value: e.value.clone(),
                        unit,
                        kind: e.kind.clone(),
                        id: e.id,
                        key: e.key.clone(),
                    });
            }
            _ => o.deny(&e.kind, e.id, &format!("p:{}", e.key), REASON_PROP),
        }
    }

    let reader = model.source_info(source).map_err(failed)?.map(|s| s.reader_version).unwrap_or_default();
    // without the mark the model may hold the file's own numbers, not kilograms
    let unmarked = !reader.ends_with(MASS_IN_KG);
    let raw = !reader.contains(MEASURES_IN_SI);
    let guids = ix.guid_by_id();
    for ((owner, ps), list) in groups {
        let Some(set) = sets.get(&ps) else { continue };
        let guid = guids.get(&owner).copied().unwrap_or_default().to_string();
        edit_set(ix, owner, ps, set, &items, list, &guid, u, own, (unmarked, raw), o)?;
    }
    for ((owner, name), list) in fresh {
        let guid = guids.get(&owner).copied().unwrap_or_default().to_string();
        add_set(ix, owner, &name, list, &guid, u, raw, o)?;
    }
    Ok(())
}

/// Takes quantity sets off `owners`. Quantities are measured from a shape the file no longer holds;
/// a set others still use stays for them. Returns how many times a set left an element.
pub(super) fn drop_quantities(
    ix: &Index,
    src: &Path,
    owners: &HashSet<u32>,
    o: &mut Out,
    ctl: Option<&Arc<Progress>>,
) -> Result<u64, PatchError> {
    let mut emptied: HashSet<u32> = HashSet::new();
    let mut dropped = 0;
    for &id in owners {
        if o.remeasured.contains(&id) {
            continue;
        }
        for r in ix.rels_of(id, DEFINES) {
            if o.remove.contains(&r.id) {
                continue;
            }
            let now = o.current_args(r.id, &r.args);
            let a = split_top(&now);
            let Some(set) = a.get(5).and_then(|v| single_ref(v)) else {
                continue;
            };
            if ix.type_name(set) != Some("IFCELEMENTQUANTITY") {
                continue;
            }
            let items = a.get(4).and_then(|v| list_items(v)).unwrap_or_default();
            let ids: Vec<u32> = items.iter().filter_map(|t| single_ref(t)).collect();
            if ids.len() != items.len() || items.is_empty() {
                return Err(doubt(DOUBT_STRUCTURE, format!("relation #{}", r.id)));
            }
            if !ids.contains(&id) {
                continue;
            }
            let left: Vec<u32> = ids.into_iter().filter(|t| *t != id).collect();
            if left.is_empty() {
                o.remove.insert(r.id);
                o.replace.remove(&r.id);
                emptied.insert(set);
            } else {
                let mut args = owned(&a);
                args[4] = ref_list(&left);
                o.swap(r.id, DEFINES, &join_args(&args));
            }
            dropped += 1;
        }
    }
    sweep_sets(src, &emptied, o, ctl)?;
    Ok(dropped)
}

/// Sets of the removed relations: a deleted element's own sets leave with it, shared ones stay.
pub(super) fn drop_sets_of_removed(
    ix: &Index,
    src: &Path,
    o: &mut Out,
    ctl: Option<&Arc<Progress>>,
) -> Result<(), PatchError> {
    let sets: HashSet<u32> = ix
        .rels
        .iter()
        .filter(|r| r.ty == DEFINES && o.remove.contains(&r.id))
        .filter_map(|r| split_top(&r.args).get(5).and_then(|v| single_ref(v)))
        .filter(|s| !o.remove.contains(s))
        .collect();
    sweep_sets(src, &sets, o, ctl)
}

/// A set every user of which is removed goes, and so do its lines nothing else uses.
fn sweep_sets(
    src: &Path,
    sets: &HashSet<u32>,
    o: &mut Out,
    ctl: Option<&Arc<Progress>>,
) -> Result<(), PatchError> {
    if sets.is_empty() {
        return Ok(());
    }
    let mut lines: HashSet<u32> = HashSet::new();
    for (set, p) in probe(src, sets, ctl)? {
        if p.referrers.iter().all(|r| o.remove.contains(r)) {
            o.remove.insert(set);
            o.replace.remove(&set);
            lines.extend(items_of(&p));
        }
    }
    if !lines.is_empty() {
        for (line, p) in probe(src, &lines, ctl)? {
            if p.referrers.iter().all(|r| o.remove.contains(r)) {
                o.remove.insert(line);
                o.replace.remove(&line);
            }
        }
    }
    Ok(())
}

/// A set whose only user is this owner is edited in place; otherwise the owner gets a copy.
#[allow(clippy::too_many_arguments)]
fn edit_set(
    ix: &Index,
    owner: u32,
    ps: u32,
    set: &Probe,
    items: &HashMap<u32, Probe>,
    list: Vec<InSet>,
    guid: &str,
    u: &Units,
    own: &HashMap<u32, OwnUnit>,
    (unmarked, raw): (bool, bool),
    o: &mut Out,
) -> Result<(), PatchError> {
    let at = if set.ty == "IFCELEMENTQUANTITY" { 5 } else { 4 };
    let rel = ix
        .rels_of(owner, DEFINES)
        .find(|r| split_top(&r.args).get(5).and_then(|v| single_ref(v)) == Some(ps))
        .ok_or_else(|| doubt(DOUBT_STRUCTURE, format!("relation of set #{ps}")))?;
    let rel_now = o.current_args(rel.id, &rel.args);
    let ra = split_top(&rel_now);
    let related: Vec<u32> = ra
        .get(4)
        .and_then(|v| list_items(v))
        .map(|l| l.iter().filter_map(|t| single_ref(t)).collect())
        .unwrap_or_default();
    if o.remove.contains(&rel.id) || !related.contains(&owner) {
        // the owner's shape changed and the set left with it; a value in it has nowhere to go
        // a removal is already true then: the quantities left with the shape
        for c in list.into_iter().filter(|c| c.value.is_some()) {
            o.deny(&c.kind, c.id, &format!("p:{}", c.key), REASON_PROP);
        }
        return Ok(());
    }
    let exclusive = set.referrers.len() == 1 && related == [owner];

    let mut members = items_of(set);
    let mut line_swaps: Vec<(u32, String, Vec<u8>)> = vec![];
    let mut changed_list = false;
    let mut done: Vec<(String, i64, String)> = vec![];
    let mut gone: Vec<u32> = vec![];
    for c in list {
        let Some(p) = items.get(&c.item) else {
            continue;
        };
        let Some(v) = c.value.as_ref() else {
            members.retain(|m| *m != c.item);
            gone.push(c.item);
            changed_list = true;
            done.push((c.kind, c.id, c.key));
            continue;
        };
        let pa = split_top(&p.args);
        let mut args = owned(&pa);
        // a weight or mass that names its own unit is written back in that unit
        let unit_ref = mass_unit_arg(p).and_then(|i| pa.get(i)).filter(|x| **x != b"$");
        let mass = match unit_ref {
            Some(x) => single_ref(x).and_then(|id| own.get(&id)).filter(|o| o.label == "kg").map(|o| o.k),
            None => Some(u.mass),
        };
        let Some(mass) = mass else {
            o.deny(&c.kind, c.id, &format!("p:{}", c.key), REASON_PROP);
            continue;
        };
        // a plain property that names its unit was always read in it
        let was_right = p.ty == "IFCPROPERTYSINGLEVALUE" && unit_ref.is_some();
        if unmarked && c.value.is_some() && mass != 1.0 && !was_right && mass_unit_arg(p).is_some()
        {
            o.deny(&c.kind, c.id, &format!("p:{}", c.key), REASON_MASS);
            continue;
        }
        let u = &Units { mass, ..*u };
        let named = pa.get(3).and_then(|x| single_ref(x)).and_then(|id| own.get(&id));
        let param = c.param.as_ref().map(|(t, unit)| (t.as_str(), unit.as_str()));
        let new_value = match p.ty.as_str() {
            "IFCPROPERTYSINGLEVALUE" => pa
                .get(2)
                .and_then(|old| match (named, v.as_f64().filter(|_| !is_text_wrapper(&wrapper(old)))) {
                    (_, Some(x)) if param.is_some_and(|p| p.0 != "yesno") => param_token(old, x, param?, u, named, raw),
                    (Some(own), Some(x)) => own_token(old, x, &c.unit, own, raw),
                    _ => value_token(Some(*old), v, &c.unit, u, raw),
                })
                .map(|t| (2usize, t)),
            t if t.starts_with("IFCQUANTITY")
                && (t == "IFCQUANTITYWEIGHT" || pa.get(2).is_some_and(|x| *x == b"$")) =>
            {
                let read = quantity_label(t);
                let token = match param.zip(v.as_f64()) {
                    Some(((pt, unit), x)) => match unfit(pt, unit, x, read) {
                        Some(x) => quantity_value(t, &J::from(x), read, u, raw),
                        None => quantity_value(t, v, read, u, true),
                    },
                    None => quantity_value(t, v, &c.unit, u, raw),
                };
                token.map(|t| (3usize, t))
            }
            _ => None,
        };
        let Some((i, token)) = new_value.filter(|(i, _)| *i < args.len()) else {
            o.deny(&c.kind, c.id, &format!("p:{}", c.key), REASON_PROP);
            continue;
        };
        args[i] = token;
        let joined = join_args(&args);
        if exclusive && p.referrers.as_slice() == [ps] {
            line_swaps.push((c.item, p.ty.clone(), joined));
        } else {
            let n = o.add(&p.ty, &joined);
            for m in members.iter_mut().filter(|m| **m == c.item) {
                *m = n;
            }
            changed_list = true;
        }
        done.push((c.kind, c.id, c.key));
    }
    if done.is_empty() {
        return Ok(());
    }
    if members.is_empty() {
        // every property of the set is gone: the element leaves the relation, and what nobody
        // else uses goes with it
        let left: Vec<u32> = related.iter().copied().filter(|t| *t != owner).collect();
        if left.is_empty() {
            o.remove.insert(rel.id);
            o.replace.remove(&rel.id);
        } else {
            let mut keep = owned(&ra);
            keep[4] = ref_list(&left);
            o.swap(rel.id, DEFINES, &join_args(&keep));
        }
        if set.referrers.iter().all(|r| o.remove.contains(r)) {
            o.remove.insert(ps);
            o.replace.remove(&ps);
            for it in gone {
                let free = items
                    .get(&it)
                    .is_some_and(|p| p.referrers.iter().all(|r| *r == ps));
                if free {
                    o.remove.insert(it);
                    o.replace.remove(&it);
                }
            }
        }
        for (k, _, _) in done {
            o.edited += 1;
            o.count(&k, guid);
        }
        return Ok(());
    }
    if exclusive {
        for it in &gone {
            if items.get(it).is_some_and(|p| p.referrers.as_slice() == [ps]) {
                o.remove.insert(*it);
                o.replace.remove(it);
            }
        }
    }
    for (id, ty, args) in line_swaps {
        o.swap(id, &ty, &args);
    }
    if changed_list || !exclusive {
        let sa = split_top(&set.args);
        let mut args = owned(&sa);
        if at >= args.len() {
            return Err(doubt(DOUBT_STRUCTURE, format!("set #{ps}")));
        }
        args[at] = ref_list(&members);
        if exclusive {
            o.swap(ps, &set.ty, &join_args(&args));
        } else {
            let g = o.new_guid(&format!("set|{guid}|{ps}"), ix);
            args[0] = format!("'{g}'").into_bytes();
            let new_set = o.add(&set.ty, &join_args(&args));
            let rel_guid = o.new_guid(&format!("rel|{guid}|{ps}"), ix);
            let hist = ra
                .get(1)
                .map(|t| t.to_vec())
                .unwrap_or_else(|| b"$".to_vec());
            let line = join_args(&[
                format!("'{rel_guid}'").into_bytes(),
                hist,
                b"$".to_vec(),
                b"$".to_vec(),
                ref_list(&[owner]),
                format!("#{new_set}").into_bytes(),
            ]);
            o.add(DEFINES, &line);
            let left: Vec<u32> = related.iter().copied().filter(|t| *t != owner).collect();
            if left.is_empty() {
                o.remove.insert(rel.id);
                o.replace.remove(&rel.id);
            } else {
                let mut keep = owned(&ra);
                keep[4] = ref_list(&left);
                o.swap(rel.id, DEFINES, &join_args(&keep));
            }
        }
    }
    for (k, _, _) in done {
        o.edited += 1;
        o.count(&k, guid);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_set(
    ix: &Index,
    owner: u32,
    name: &str,
    list: Vec<NewProp>,
    guid: &str,
    u: &Units,
    raw: bool,
    o: &mut Out,
) -> Result<(), PatchError> {
    let Some(hist) = owner_token(ix, None) else {
        for p in list {
            o.deny(&p.kind, p.id, &format!("p:{}", p.key), REASON_PROP);
        }
        return Ok(());
    };
    let mut ids = vec![];
    let mut kinds = vec![];
    for p in list {
        match value_token(None, &p.value, &p.unit, u, raw) {
            Some(tok) => {
                let line = join_args(&[
                    text(&p.name).into_bytes(),
                    b"$".to_vec(),
                    tok,
                    b"$".to_vec(),
                ]);
                ids.push(o.add("IFCPROPERTYSINGLEVALUE", &line));
                kinds.push(p.kind);
            }
            None => o.deny(&p.kind, p.id, &format!("p:{}", p.key), REASON_PROP),
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    let g = o.new_guid(&format!("newset|{guid}|{name}"), ix);
    let set = join_args(&[
        format!("'{g}'").into_bytes(),
        hist.clone(),
        text(name).into_bytes(),
        b"$".to_vec(),
        ref_list(&ids),
    ]);
    let set_id = o.add("IFCPROPERTYSET", &set);
    let rg = o.new_guid(&format!("newrel|{guid}|{name}"), ix);
    let rel = join_args(&[
        format!("'{rg}'").into_bytes(),
        hist,
        b"$".to_vec(),
        b"$".to_vec(),
        ref_list(&[owner]),
        format!("#{set_id}").into_bytes(),
    ]);
    o.add(DEFINES, &rel);
    for k in kinds {
        o.edited += 1;
        o.count(&k, guid);
    }
    Ok(())
}

const ASSOC: &str = "IFCRELASSOCIATESCLASSIFICATION";
const CREF: &str = "IFCCLASSIFICATIONREFERENCE";

/// A classification reference as the importer shows it: system name and code.
struct Cref {
    id: u32,
    system: String,
    code: String,
    source: Option<u32>,
    args: Vec<Vec<u8>>,
    referrers: Vec<u32>,
}

fn related_of(args: &[u8]) -> Vec<u32> {
    split_top(args)
        .get(4)
        .and_then(|v| list_items(v))
        .map(|l| l.iter().filter_map(|t| single_ref(t)).collect())
        .unwrap_or_default()
}

/// The element leaves a classification relation; the relation goes when nobody is left.
fn leave(o: &mut Out, rel: u32, orig: &[u8], owner: u32) {
    let now = o.current_args(rel, orig);
    let left: Vec<u32> = related_of(&now).into_iter().filter(|t| *t != owner).collect();
    if left.is_empty() {
        o.remove.insert(rel);
        o.replace.remove(&rel);
        return;
    }
    let mut args = owned(&split_top(&now));
    if args.len() > 5 {
        args[4] = ref_list(&left);
        o.swap(rel, ASSOC, &join_args(&args));
    }
}

/// The element joins the relation of `target`, or gets a relation of its own.
fn join_ref(ix: &Index, o: &mut Out, target: u32, owner: u32, guid: &str) -> bool {
    let existing = ix
        .rels_of(target, ASSOC)
        .find(|r| !o.remove.contains(&r.id))
        .map(|r| (r.id, r.args.clone()));
    if let Some((id, orig)) = existing {
        let now = o.current_args(id, &orig);
        let mut list = related_of(&now);
        if !list.contains(&owner) {
            list.push(owner);
        }
        let mut args = owned(&split_top(&now));
        if args.len() < 6 {
            return false;
        }
        args[4] = ref_list(&list);
        o.swap(id, ASSOC, &join_args(&args));
        return true;
    }
    let Some(hist) = owner_token(ix, None) else {
        return false;
    };
    let g = o.new_guid(&format!("clsrel|{guid}|{target}"), ix);
    let line = join_args(&[
        format!("'{g}'").into_bytes(),
        hist,
        b"$".to_vec(),
        b"$".to_vec(),
        ref_list(&[owner]),
        format!("#{target}").into_bytes(),
    ]);
    o.add(ASSOC, &line);
    true
}

/// Classification code edits: one reference per (element, system). A reference only this element
/// uses gets the new code in place; a shared one stays and the element moves to a reference with
/// the code. An empty code takes the element off the system's relation.
fn classify(
    model: &Model,
    source: &str,
    ix: &Index,
    src: &Path,
    edits: &[&PropEdit],
    o: &mut Out,
    ctl: Option<&Arc<Progress>>,
) -> Result<(), PatchError> {
    let wanted: HashSet<u32> = ix
        .rels
        .iter()
        .filter(|r| r.ty == ASSOC)
        .filter_map(|r| split_top(&r.args).get(5).and_then(|v| single_ref(v)))
        .collect();
    let refs = if wanted.is_empty() {
        HashMap::new()
    } else {
        probe(src, &wanted, ctl)?
    };
    let sources: HashSet<u32> = refs
        .values()
        .filter(|p| p.ty == CREF)
        .filter_map(|p| split_top(&p.args).get(3).and_then(|v| single_ref(v)))
        .collect();
    let named = if sources.is_empty() {
        HashMap::new()
    } else {
        probe(src, &sources, ctl)?
    };
    let mut crefs: HashMap<u32, Cref> = HashMap::new();
    for (id, p) in refs.iter().filter(|(_, p)| p.ty == CREF) {
        let a = split_top(&p.args);
        let text_at = |i: usize| a.get(i).and_then(|x| string_arg(x)).unwrap_or_default();
        let source = a.get(3).and_then(|v| single_ref(v));
        let system = source
            .and_then(|s| named.get(&s))
            .and_then(|n| split_top(&n.args).get(3).and_then(|x| string_arg(x)))
            .unwrap_or_else(|| "Classification".into());
        let code = [text_at(1), text_at(2)]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        crefs.insert(
            *id,
            Cref {
                id: *id,
                system,
                code,
                source,
                args: owned(&a),
                referrers: p.referrers.clone(),
            },
        );
    }

    let mut swapped: HashSet<u32> = HashSet::new();
    let mut made: HashMap<(String, String), u32> = HashMap::new();
    for e in edits {
        let system = e.key.strip_prefix("Classification.").unwrap_or_default();
        // an opening row carries its door or window: the classification belongs to the filler
        let filler = if e.kind == "opening" {
            fill_guid(model, source, e.id)?.and_then(|g| ix.rooted.get(&g).copied())
        } else {
            None
        };
        let Some(owner) = filler
            .or_else(|| ix.rooted.get(&e.guid).copied())
            .filter(|i| !o.remove.contains(i))
        else {
            o.will_not.push((e.kind.clone(), REASON_PROP.to_string()));
            continue;
        };
        let code = match &e.value {
            J::String(t) => t.trim().to_string(),
            J::Number(n) => n.to_string(),
            _ => String::new(),
        };
        // relations of an element in this system, as the patch left them so far
        let rels_in = |o: &Out, who: u32| -> Vec<(u32, Vec<u8>, u32)> {
            ix.rels_of(who, ASSOC)
                .filter(|r| !o.remove.contains(&r.id))
                .filter(|r| related_of(&o.current_args(r.id, &r.args)).contains(&who))
                .filter_map(|r| {
                    let rf = split_top(&r.args).get(5).and_then(|v| single_ref(v))?;
                    (crefs.get(&rf)?.system == system).then(|| (r.id, r.args.clone(), rf))
                })
                .collect()
        };
        let cur = rels_in(o, owner);
        let mut done = false;
        if code.is_empty() {
            // the row shows the opening's own code when its filler has none: both leave
            let opening = filler.and(ix.rooted.get(&e.guid).copied()).filter(|i| *i != owner);
            for who in std::iter::once(owner).chain(opening) {
                for (rel, orig, _) in rels_in(o, who) {
                    leave(o, rel, &orig, who);
                    done = true;
                }
            }
        } else if cur.iter().any(|(_, _, rf)| crefs[rf].code == code) {
            continue;
        } else {
            if let Some((rel, orig, rf)) = cur.first() {
                let c = &crefs[rf];
                let alone = c.referrers == [*rel]
                    && related_of(&o.current_args(*rel, orig)) == [owner]
                    && c.args.len() >= 3
                    && !swapped.contains(rf);
                if alone {
                    let mut args = c.args.clone();
                    args[1] = text(&code).into_bytes();
                    args[2] = b"$".to_vec();
                    o.swap(*rf, CREF, &join_args(&args));
                    swapped.insert(*rf);
                    o.edited += 1;
                    o.count(&e.kind, &e.guid);
                    continue;
                }
            }
            let key = (system.to_string(), code.clone());
            let found = crefs
                .values()
                .filter(|c| c.system == system && c.code == code && !swapped.contains(&c.id))
                .map(|c| c.id)
                .min()
                .or_else(|| made.get(&key).copied());
            let target = match found {
                Some(t) => Some(t),
                None => {
                    let proto = cur
                        .first()
                        .and_then(|(_, _, rf)| crefs.get(rf))
                        .or_else(|| {
                            crefs
                                .values()
                                .filter(|c| c.system == system && c.source.is_some())
                                .min_by_key(|c| c.id)
                        });
                    proto.and_then(|p| {
                        let mut args = vec![b"$".to_vec(); p.args.len().max(4)];
                        args[0] = p.args.first().cloned().unwrap_or_else(|| b"$".to_vec());
                        args[1] = text(&code).into_bytes();
                        args[3] = format!("#{}", p.source?).into_bytes();
                        Some(o.add(CREF, &join_args(&args)))
                    })
                }
            };
            let Some(target) = target else {
                o.will_not.push((e.kind.clone(), REASON_PROP.to_string()));
                continue;
            };
            made.insert(key, target);
            // join first: a refused join must not take the element off its old reference
            if !join_ref(ix, o, target, owner, &e.guid) {
                o.will_not.push((e.kind.clone(), REASON_PROP.to_string()));
                continue;
            }
            for (rel, orig, _) in &cur {
                leave(o, *rel, orig, owner);
            }
            done = true;
        }
        if done {
            o.edited += 1;
            o.count(&e.kind, &e.guid);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: Units = Units {
        length: 1e-3,
        angle: 1.0,
        area: 1e-6,
        volume: 1e-9,
        mass: 1.0,
        other: [None; 19],
    };

    fn tok(prev: Option<&str>, v: J, unit: &str) -> Option<String> {
        value_token(prev.map(str::as_bytes), &v, unit, &MM, false).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn a_length_goes_back_into_file_units_under_its_wrapper() {
        assert_eq!(
            tok(Some("IFCLENGTHMEASURE(2500.)"), J::from(3.5), "m").as_deref(),
            Some("IFCLENGTHMEASURE(3500.)")
        );
    }

    #[test]
    fn text_keeps_its_wrapper_and_a_number_does_not_fit_a_text_slot_as_text() {
        assert_eq!(
            tok(Some("IFCTEXT('a')"), J::from("b"), "").as_deref(),
            Some("IFCTEXT('b')")
        );
        assert_eq!(
            tok(Some("IFCLABEL('a')"), J::from(5), "").as_deref(),
            Some("IFCINTEGER(5)")
        );
    }

    #[test]
    fn text_does_not_go_into_a_measure() {
        assert_eq!(tok(Some("IFCLENGTHMEASURE(1.)"), J::from("wide"), ""), None);
    }

    #[test]
    fn a_boolean_stays_a_boolean() {
        assert_eq!(
            tok(Some("IFCBOOLEAN(.F.)"), J::from(1), "").as_deref(),
            Some("IFCBOOLEAN(.T.)")
        );
        assert_eq!(tok(Some("IFCBOOLEAN(.F.)"), J::from(7), ""), None);
    }

    #[test]
    fn a_new_length_takes_its_measure_from_the_unit() {
        assert_eq!(
            tok(None, J::from(2.0), "m").as_deref(),
            Some("IFCLENGTHMEASURE(2000.)")
        );
    }

    #[test]
    fn a_flow_rate_goes_back_into_the_unit_the_file_declares() {
        let mut u = MM;
        // litres a second
        u.other[3] = Some((1e-3, 0.0));
        let put = |unit: &str, raw| value_token(Some(b"IFCVOLUMETRICFLOWRATEMEASURE(300.)"), &J::from(0.25), unit, &u, raw);
        assert_eq!(put("m3/s", false).as_deref(), Some(&b"IFCVOLUMETRICFLOWRATEMEASURE(250.)"[..]));
        assert_eq!(put("m3/s", true).as_deref(), Some(&b"IFCVOLUMETRICFLOWRATEMEASURE(250.)"[..]));
        // read before the conversion: the number is the file's
        assert_eq!(put("", true).as_deref(), Some(&b"IFCVOLUMETRICFLOWRATEMEASURE(0.25)"[..]));
        assert_eq!(put("", false), None);
    }

    #[test]
    fn a_value_in_another_unit_than_the_file_is_not_written_as_it_stands() {
        assert_eq!(tok(Some("IFCLENGTHMEASURE(2500.)"), J::from(50.0), "cm"), None);
        assert_eq!(quantity_value("IFCQUANTITYTIME", &J::from(7200.0), "s", &hours(), false).as_deref(), Some(&b"2."[..]));
        assert_eq!(quantity_value("IFCQUANTITYTIME", &J::from(2.0), "s", &hours(), true).as_deref(), Some(&b"2."[..]));
    }

    #[test]
    fn a_quantity_in_another_unit_than_the_file_is_not_written_as_it_stands() {
        let put = |unit: &str| quantity_value("IFCQUANTITYLENGTH", &J::from(2.5), unit, &MM, false);
        assert_eq!(put("m").as_deref(), Some(&b"2500."[..]));
        assert_eq!(put("cm"), None);
    }

    fn hours() -> Units {
        let mut u = MM;
        u.other[1] = Some((3600.0, 0.0));
        u
    }

    #[test]
    fn a_value_goes_back_into_the_unit_it_names() {
        let mm = OwnUnit { k: 1e-3, off: 0.0, label: "m" };
        assert_eq!(own_token(b"IFCLENGTHMEASURE(2500.)", 3.5, "m", &mm, false).as_deref(), Some(&b"IFCLENGTHMEASURE(3500.)"[..]));
        let fahrenheit = OwnUnit { k: 5.0 / 9.0, off: 459.67 * 5.0 / 9.0 - 273.15, label: "\u{b0}C" };
        let t = own_token(b"IFCTHERMODYNAMICTEMPERATUREMEASURE(68.)", 25.0, "\u{b0}C", &fahrenheit, false);
        assert_eq!(t.as_deref(), Some(&b"IFCTHERMODYNAMICTEMPERATUREMEASURE(77.)"[..]));
    }
}
