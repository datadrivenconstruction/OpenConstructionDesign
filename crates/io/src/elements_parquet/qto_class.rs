// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities by classification code (`Classification.<system>` of the element row) for the ERP,
//! with the change against the parent revision. Every element counts once per system, by its
//! element key; a key the table repeats is reported, not counted twice. Elements without a code
//! in a system form the line with an empty code, so no quantity is hidden.

use std::collections::{BTreeMap, BTreeSet};

use super::ElementRow;

/// Quantity kinds, in the order of the lines.
pub const KINDS: [&str; 5] = ["area_m2", "volume_m3", "length_m", "count", "weight_kg"];

fn qty(r: &ElementRow, kind: &str) -> Option<f64> {
    match kind {
        "area_m2" => r.area_m2,
        "volume_m3" => r.volume_m3,
        "length_m" => r.length_m,
        "count" => r.count.map(|c| c as f64),
        "weight_kg" => r.weight_kg,
        _ => None,
    }
    .filter(|x| x.is_finite())
}

/// Codes of a row by system, from its `props`.
pub fn codes(r: &ElementRow) -> BTreeMap<String, String> {
    let prefix = ddc_model::CLASSIFICATION_PREFIX;
    let Some(v) = r.props.as_deref().and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok()) else {
        return BTreeMap::new();
    };
    let Some(o) = v.as_object() else { return BTreeMap::new() };
    o.iter()
        .filter_map(|(k, v)| Some((k.strip_prefix(prefix)?.to_string(), v.as_str()?.trim().to_string())))
        .filter(|(s, _)| !s.is_empty())
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct QtoLine {
    pub system: String,
    /// Empty: elements without a code in this system.
    pub code: String,
    pub kind: &'static str,
    pub now: f64,
    pub before: f64,
    pub elements: usize,
    /// Element keys that entered, left or changed their quantity in this line.
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

impl QtoLine {
    pub fn delta(&self) -> f64 {
        self.now - self.before
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QtoByClass {
    pub lines: Vec<QtoLine>,
    /// Keys found more than once in a table (now or parent): counted once.
    pub duplicate_keys: Vec<String>,
}

fn by_key<'a>(rows: &'a [ElementRow], dup: &mut BTreeSet<String>) -> BTreeMap<&'a str, &'a ElementRow> {
    let mut m = BTreeMap::new();
    for r in rows {
        if m.insert(r.key.as_str(), r).is_some() {
            dup.insert(r.key.clone());
        }
    }
    m
}

type Slot = (String, String, &'static str);

fn line(lines: &mut BTreeMap<Slot, QtoLine>, slot: Slot) -> &mut QtoLine {
    lines.entry(slot.clone()).or_insert_with(|| QtoLine {
        system: slot.0,
        code: slot.1,
        kind: slot.2,
        now: 0.0,
        before: 0.0,
        elements: 0,
        added: vec![],
        removed: vec![],
        changed: vec![],
    })
}

/// Lines of `now` against `parent` (empty for the first revision). Systems are those any row
/// of either table names; lines without any quantity on both sides are left out.
pub fn qto_by_class(now: &[ElementRow], parent: &[ElementRow]) -> QtoByClass {
    let mut dup = BTreeSet::new();
    let (a, b) = (by_key(now, &mut dup), by_key(parent, &mut dup));
    let ca: BTreeMap<&str, BTreeMap<String, String>> = a.iter().map(|(k, r)| (*k, codes(r))).collect();
    let cb: BTreeMap<&str, BTreeMap<String, String>> = b.iter().map(|(k, r)| (*k, codes(r))).collect();
    let systems: BTreeSet<String> = ca.values().chain(cb.values()).flat_map(|m| m.keys().cloned()).collect();
    let mut lines: BTreeMap<Slot, QtoLine> = BTreeMap::new();
    for sys in &systems {
        let code_of = |m: &BTreeMap<&str, BTreeMap<String, String>>, k: &str| m.get(k).and_then(|c| c.get(sys)).cloned().unwrap_or_default();
        let keys: BTreeSet<&str> = a.keys().chain(b.keys()).copied().collect();
        for k in keys {
            let (ra, rb) = (a.get(k), b.get(k));
            for kind in KINDS {
                let (qa, qb) = (ra.and_then(|r| qty(r, kind)), rb.and_then(|r| qty(r, kind)));
                if let Some(q) = qa {
                    let l = line(&mut lines, (sys.clone(), code_of(&ca, k), kind));
                    l.now += q;
                    l.elements += 1;
                    match qb.filter(|_| code_of(&cb, k) == l.code) {
                        None => l.added.push(k.to_string()),
                        Some(p) if (p - q).abs() > 1e-9 * p.abs().max(q.abs()).max(1.0) => l.changed.push(k.to_string()),
                        Some(_) => {}
                    }
                }
                if let Some(p) = qb {
                    let l = line(&mut lines, (sys.clone(), code_of(&cb, k), kind));
                    l.before += p;
                    let stays = qa.is_some() && code_of(&ca, k) == l.code;
                    if !stays {
                        l.removed.push(k.to_string());
                    }
                }
            }
        }
    }
    QtoByClass { lines: lines.into_values().collect(), duplicate_keys: dup.into_iter().collect() }
}

/// A quantity as a contract decimal: at most 6 decimals, no trailing zeros, no `-0`.
pub fn decimal(x: f64) -> String {
    if !x.is_finite() {
        return "0".into();
    }
    let t = format!("{x:.6}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    match t {
        "-0" | "" => "0".into(),
        t => t.to_string(),
    }
}

/// `qto.json` (`ddc-qto/1`) of a revision.
pub fn qto_json(q: &QtoByClass, revision_id: &str, parent: Option<&str>) -> serde_json::Value {
    let lines: Vec<serde_json::Value> = q
        .lines
        .iter()
        .map(|l| {
            serde_json::json!({
                "system": l.system, "code": l.code, "kind": l.kind,
                "now": decimal(l.now), "before": decimal(l.before), "delta": decimal(l.delta()),
                "elements": l.elements, "added": l.added, "removed": l.removed, "changed": l.changed,
            })
        })
        .collect();
    serde_json::json!({
        "schema": "ddc-qto/1", "revision_id": revision_id, "parent_revision_id": parent,
        "lines": lines, "duplicate_keys": q.duplicate_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, din: Option<&str>, area: Option<f64>, vol: Option<f64>) -> ElementRow {
        let props = din.map(|c| serde_json::json!({ format!("{}DIN 276", ddc_model::CLASSIFICATION_PREFIX): c }).to_string());
        ElementRow {
            key: key.into(),
            element_type: "wall".into(),
            ifc_class: "IfcWall".into(),
            type_key: String::new(),
            name: key.into(),
            storey: None,
            space: None,
            discipline: "architecture".into(),
            material: None,
            phase: None,
            space_usage: None,
            geometry_hash: String::new(),
            length_m: None,
            area_m2: area,
            area_gross_m2: None,
            volume_m3: vol,
            volume_gross_m3: None,
            weight_kg: None,
            count: None,
            bbox: [0.0; 6],
            props,
        }
    }

    fn get<'a>(q: &'a QtoByClass, code: &str, kind: &str) -> &'a QtoLine {
        q.lines.iter().find(|l| l.code == code && l.kind == kind).unwrap()
    }

    #[test]
    fn first_revision_sums_by_code_and_keeps_unclassified() {
        let now = [row("w1", Some("331"), Some(10.0), Some(2.5)), row("w2", Some("331"), Some(5.0), None), row("s1", Some("351"), Some(40.0), Some(8.0)), row("x", None, Some(1.0), None)];
        let q = qto_by_class(&now, &[]);
        let l = get(&q, "331", "area_m2");
        assert_eq!((l.now, l.before, l.elements, l.added.len()), (15.0, 0.0, 2, 2));
        assert_eq!(get(&q, "331", "volume_m3").now, 2.5);
        assert_eq!(get(&q, "", "area_m2").now, 1.0, "an element without a code is not hidden");
        let total: f64 = q.lines.iter().filter(|l| l.kind == "area_m2").map(|l| l.now).sum();
        assert_eq!(total, 56.0);
    }

    #[test]
    fn delta_against_the_parent_names_added_removed_changed_and_moved() {
        let parent = [row("w1", Some("331"), Some(10.0), None), row("w2", Some("331"), Some(5.0), None), row("w3", Some("331"), Some(3.0), None)];
        let now = [row("w1", Some("331"), Some(12.0), None), row("w2", Some("332"), Some(5.0), None), row("w4", Some("331"), Some(1.0), None)];
        let q = qto_by_class(&now, &parent);
        let l = get(&q, "331", "area_m2");
        assert_eq!((l.now, l.before, l.delta()), (13.0, 18.0, -5.0));
        assert_eq!(l.changed, ["w1"]);
        assert_eq!(l.added, ["w4"]);
        assert_eq!(l.removed, ["w2", "w3"]);
        let moved = get(&q, "332", "area_m2");
        assert_eq!((moved.now, moved.before, moved.added.clone()), (5.0, 0.0, vec!["w2".to_string()]));
    }

    #[test]
    fn a_repeated_key_counts_once_and_is_reported() {
        let now = [row("w1", Some("331"), Some(10.0), None), row("w1", Some("331"), Some(10.0), None)];
        let q = qto_by_class(&now, &[]);
        assert_eq!(get(&q, "331", "area_m2").now, 10.0);
        assert_eq!(q.duplicate_keys, ["w1"]);
    }

    #[test]
    fn unchanged_revision_has_zero_deltas_and_no_named_elements() {
        let rows: Vec<ElementRow> = (0..10_000).map(|i| row(&format!("e{i}"), Some(["331", "351"][i % 2]), Some(1.5), None)).collect();
        let q = qto_by_class(&rows, &rows);
        assert!(q.lines.iter().all(|l| l.delta() == 0.0 && l.added.is_empty() && l.removed.is_empty() && l.changed.is_empty()));
        assert_eq!(get(&q, "331", "area_m2").elements, 5_000);
        assert!(qto_by_class(&[], &[]).lines.is_empty());
    }

    #[test]
    fn qto_json_follows_the_contract() {
        use crate::contract::{validate, Doc};
        let parent = [row("w1", Some("331"), Some(10.0), None), row("w3", Some("331"), Some(3.0), None)];
        let now = [row("w1", Some("331"), Some(12.25), Some(0.1)), row("w2", Some("332"), Some(5.0), None), row("x", None, Some(1.0), None)];
        let (r, p) = ("00000000-0000-4000-8000-000000000002", "00000000-0000-4000-8000-000000000001");
        let v = qto_json(&qto_by_class(&now, &parent), r, Some(p));
        validate(Doc::Qto, &v).unwrap_or_else(|e| panic!("{e:#?}"));
        let first = qto_json(&qto_by_class(&now, &[]), r, None);
        validate(Doc::Qto, &first).unwrap_or_else(|e| panic!("{e:#?}"));
        let ex: serde_json::Value = serde_json::from_str(include_str!("../../contract/examples/qto.json")).unwrap();
        validate(Doc::Qto, &ex).unwrap_or_else(|e| panic!("{e:#?}"));
        let mut bad = v.clone();
        bad["lines"][0]["now"] = serde_json::json!(1.5);
        assert!(validate(Doc::Qto, &bad).is_err(), "numbers travel as decimal strings");
        assert_eq!((decimal(-0.0000001), decimal(12.25), decimal(3.0), decimal(-2.75)), ("0".into(), "12.25".into(), "3".into(), "-2.75".into()));
    }
}
