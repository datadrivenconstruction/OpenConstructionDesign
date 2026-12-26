// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What every tool call gets before and after its own handler: references of queued elements
//! made real, and a word about lengths that look like millimetres.

use super::plan::SlotRefs;
use serde_json::Value as J;

/// Sizes of an element, metres, above which the caller most likely sent millimetres.
const LARGE_SIZE: f64 = ddc_ai::limits::LARGE_SIZE.n() as f64;
/// Distance between the two ends of one element above which the same holds.
const LARGE_SPAN: f64 = ddc_ai::limits::LARGE_SPAN.n() as f64;

/// `cat:nK` anywhere in `v` becomes `cat:ID` of the row slot K made; a range `cat:nA..nB` in a
/// list becomes its members. A slot that made another kind stays as written. True: something changed.
pub(crate) fn real_refs(v: &mut J, slots: &SlotRefs<'_>) -> bool {
    refs_by(v, &|cat, n| slots.row(cat, n))
}

fn refs_by(v: &mut J, slots: &dyn Fn(&str, u32) -> Option<i64>) -> bool {
    match v {
        J::String(s) => {
            let real = super::plan::with_slot_ids(s, slots);
            let changed = real != *s;
            *s = real;
            changed
        }
        J::Array(a) => {
            let mut changed = false;
            let mut out = Vec::with_capacity(a.len());
            for mut x in a.drain(..) {
                match x.as_str().and_then(|s| range(s, slots)) {
                    Some(ids) => {
                        changed = true;
                        out.extend(ids.into_iter().map(J::String));
                    }
                    None => {
                        changed |= refs_by(&mut x, slots);
                        out.push(x);
                    }
                }
            }
            *a = out;
            changed
        }
        J::Object(o) => o.values_mut().fold(false, |c, x| refs_by(x, slots) | c),
        _ => false,
    }
}

fn range(s: &str, slots: &dyn Fn(&str, u32) -> Option<i64>) -> Option<Vec<String>> {
    let (cat, rest) = s.split_once(":n")?;
    let (a, b) = rest.split_once("..n")?;
    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    (a..=b).map(|n| slots(cat, n).map(|id| format!("{cat}:{id}"))).collect()
}

/// A length in `args` that only makes sense in millimetres, said once. Keys that name their unit
/// (`thickness_mm`) are left alone.
pub(crate) fn units_warning(args: &J) -> Option<String> {
    let (what, value) = large(args)?;
    Some(format!("{what} {value} m: lengths are metres, not millimetres ({value} mm = {} m); correct it if millimetres were meant", value / 1000.0))
}

fn large(v: &J) -> Option<(String, f64)> {
    match v {
        J::Object(o) => {
            for k in ["height", "width", "thickness", "sill", "depth"] {
                if let Some(x) = o.get(k).and_then(J::as_f64).filter(|x| *x > LARGE_SIZE) {
                    return Some((k.to_string(), x));
                }
            }
            let point = |k: &str| {
                let a = o.get(k)?.as_array()?;
                Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
            };
            if let (Some(a), Some(b)) = (point("a"), point("b")) {
                let d = (a.0 - b.0).hypot(a.1 - b.1);
                if d > LARGE_SPAN {
                    return Some(("a to b".to_string(), d.round()));
                }
            }
            o.values().find_map(large)
        }
        J::Array(a) => a.iter().find_map(large),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    #[test]
    fn millimetres_are_named_and_metres_pass() {
        let mm = json!({"items": [{"a": [0, 10000], "b": [8000, 10000], "height": 3000}]});
        assert!(units_warning(&mm).unwrap().contains("height 3000 m"));
        assert!(units_warning(&json!({"items": [{"a": [0, 0], "b": [8000, 0]}]})).unwrap().contains("a to b 8000 m"));
        let metres = json!({"items": [{"a": [500000, 0], "b": [500008, 0], "height": 3}], "layers": [{"thickness_mm": 200}]});
        assert_eq!(units_warning(&metres), None);
    }

    #[test]
    fn queued_refs_and_ranges_become_ids() {
        let slots: HashMap<u32, i64> = [(0, 7), (1, 8), (2, 9)].into();
        let mut v = json!({"created": ["wall:n0..n2", "door:n1"], "note": "roof:n9"});
        assert!(refs_by(&mut v, &|_, n| slots.get(&n).copied()));
        assert_eq!(v, json!({"created": ["wall:7", "wall:8", "wall:9", "door:8"], "note": "roof:n9"}));
    }
}
