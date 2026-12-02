// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `DDC_Facts` (`ddc-facts/1`) in `props`: what the model knows of an element besides its
//! quantities. Only in a project with work wanted or facts, so other packages stay as they are.

use std::collections::{BTreeMap, HashMap};

use ddc_model::Model;
use serde_json::{json, Map, Value as J};

use super::ElementRow;
use crate::takeoff::{f, has_table, i, run};

pub const FACTS_PROP: &str = "DDC_Facts";
pub const FACTS_FORMAT: &str = "ddc-facts/1";

const TYPED: [(&str, &str, &str); 4] = [
    ("wall", "wtype", "wall_type"),
    ("slab", "stype", "slab_type"),
    ("roof", "stype", "slab_type"),
    ("ceiling", "stype", "slab_type"),
];

pub(super) fn add(m: &Model, seen: &HashMap<String, (String, i64)>, rows: &mut [ElementRow]) -> Result<(), String> {
    let e = |x: ddc_model::Error| x.to_string();
    if m.intents().map_err(e)?.is_empty() && m.facts().map_err(e)?.is_empty() {
        return Ok(());
    }
    let key_of: HashMap<(&str, i64), &str> = seen.iter().map(|(k, (t, id))| ((t.as_str(), *id), k.as_str())).collect();
    let mut facts: BTreeMap<(String, i64), Map<String, J>> = BTreeMap::new();
    let mut types: HashMap<(&str, i64), (Option<String>, Option<String>)> = HashMap::new();
    for (table, col, tt) in TYPED {
        if !has_table(m, table) {
            continue;
        }
        for v in run(m, &format!("SELECT id, {col} FROM {table} ORDER BY id"))? {
            let (Some(id), Some(t)) = (i(&v[0]), i(&v[1])) else { continue };
            if !types.contains_key(&(tt, t)) {
                types.insert((tt, t), (m.type_uid(tt, t).map_err(e)?, m.build_hash(tt, t).map_err(e)?));
            }
            let (uid, hash) = &types[&(tt, t)];
            let o = facts.entry((table.into(), id)).or_default();
            for (k, x) in [("type_uid", uid), ("build_hash", hash)] {
                if let Some(x) = x {
                    o.insert(k.into(), json!(x));
                }
            }
        }
    }
    for (w, ext) in crate::ifc::wall_flags(m)? {
        facts.entry(("wall".into(), w)).or_default().insert("is_external".into(), json!(ext));
    }
    let mut holes: BTreeMap<i64, (Vec<J>, f64)> = BTreeMap::new();
    for v in run(m, "SELECT id, wall, width, height FROM opening ORDER BY id")? {
        let (Some(id), Some(wall), Some(w), Some(h)) = (i(&v[0]), i(&v[1]), f(&v[2]), f(&v[3])) else { continue };
        let Some(key) = key_of.get(&("opening", id)) else { continue };
        if let Some(host) = key_of.get(&("wall", wall)) {
            facts.entry(("opening".into(), id)).or_default().insert("host".into(), json!(host));
        }
        let x = holes.entry(wall).or_default();
        x.0.push(json!({ "key": key, "width_m": w, "height_m": h, "area_m2": w * h }));
        x.1 += 2.0 * (w + h);
    }
    for (wall, (mut list, around)) in holes {
        list.sort_by_key(|x| x["key"].to_string());
        let o = facts.entry(("wall".into(), wall)).or_default();
        o.insert("openings".into(), J::Array(list));
        o.insert("openings_perimeter_m".into(), json!(around));
    }
    for r in rows {
        let Some(mut o) = seen.get(&r.key).and_then(|s| facts.remove(s)) else { continue };
        if o.is_empty() {
            continue;
        }
        o.insert("schema".into(), json!(FACTS_FORMAT));
        let mut p = r.props.as_deref().and_then(|p| serde_json::from_str::<Map<String, J>>(p).ok()).unwrap_or_default();
        // text, as DDC_Layers: props hold plain values only
        p.insert(FACTS_PROP.into(), J::String(J::Object(o).to_string()));
        r.props = Some(J::Object(p).to_string());
    }
    Ok(())
}
