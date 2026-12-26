// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element counts, levels and warnings of a loaded model.

use ddc_model::Model;
use serde_json::{json, Value};

use crate::load::Loaded;

pub const INFO_SCHEMA: &str = "ddc-cli-info/1";

pub use ddc_model::{category_counts as counts, COUNTED_CATEGORIES as CATEGORIES};

pub fn levels(m: &Model) -> Vec<(String, f64)> {
    let Ok(mut st) = m
        .sql()
        .prepare("SELECT name, elevation FROM level ORDER BY elevation, id")
    else {
        return vec![];
    };
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)));
    rows.map(|it| it.flatten().collect()).unwrap_or_default()
}

/// Per level: the categories it holds with count, length, area and volume (model units).
fn level_rows(m: &Model) -> Vec<Value> {
    let Ok(rows) = m.level_totals() else {
        return levels(m).iter().map(|(n, e)| json!({"name": n, "elevation": e})).collect();
    };
    rows.iter()
        .map(|lv| {
            let cats: serde_json::Map<_, _> = lv
                .categories
                .iter()
                .map(|c| {
                    (
                        c.key.to_string(),
                        json!({"count": c.count, "length": c.length, "area": c.area, "volume": c.volume}),
                    )
                })
                .collect();
            json!({"name": lv.name, "elevation": lv.elevation, "categories": cats})
        })
        .collect()
}

/// Extent of the model's bodies: min, max and size in metres; null when it has no geometry.
fn extent(m: &Model) -> Value {
    let mut bb = ddc_io::meshx::MeshSet::from_model(m).ok().and_then(|(set, _)| set.bbox());
    // placed families are not in the mesh set: their boxes come from their stored quantities
    let ids: Vec<i64> = m
        .sql()
        .prepare("SELECT id FROM comp")
        .ok()
        .map(|mut st| {
            let v = st.query_map([], |r| r.get::<_, i64>(0)).map(|it| it.flatten().collect::<Vec<i64>>()).unwrap_or_default();
            v
        })
        .unwrap_or_default();
    for id in ids {
        let Ok(q) = m.component_quantities(id) else { continue };
        let (lo, hi) = ([q.bbox[0].0, q.bbox[0].1, q.bbox[0].2], [q.bbox[1].0, q.bbox[1].1, q.bbox[1].2]);
        bb = Some(match bb {
            None => (lo, hi),
            Some((a, b)) => (
                [a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])],
                [b[0].max(hi[0]), b[1].max(hi[1]), b[2].max(hi[2])],
            ),
        });
    }
    match bb {
        Some((a, b)) => json!({
            "min": a, "max": b, "size": [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
        }),
        None => Value::Null,
    }
}

/// Rooms without a closed boundary: the editor's and the assistant's `room_open` check. Such a
/// room has no area or volume and exports as an empty IfcSpace, so `info` names it.
fn open_rooms(m: &Model) -> Vec<i64> {
    use ddc_model::checks::{run_all, CheckScope};
    let Ok(found) = run_all(m, Some(&["room_open"]), &CheckScope::All, usize::MAX) else {
        return vec![];
    };
    let mut ids: Vec<i64> = found
        .iter()
        .flat_map(|f| f.elements.iter().filter(|e| e.0 == "room").map(|e| e.1))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub fn document(file: &str, l: &Loaded) -> Value {
    let c = counts(&l.model);
    json!({
        "schema": INFO_SCHEMA,
        "file": file,
        "kind": l.kind,
        "counts": c
            .iter()
            .map(|(k, n)| (k.to_string(), json!(n)))
            .collect::<serde_json::Map<_, _>>(),
        "units": {"length": "m", "area": "m2", "volume": "m3"},
        "bbox": extent(&l.model),
        "levels": level_rows(&l.model),
        "warnings": l.warnings,
        "warnings_total": l.warnings.len(),
        "rooms_open": open_rooms(&l.model),
        "network_faults": l.model.mep_unbuildable().unwrap_or_default(),
    })
}

/// `--verify`: integrity check and content checksum of the file on disk, read-only.
/// `status`: ok, no_checksum (saved before checksums; the integrity check passed), mismatch, damaged.
pub fn verify(file: &std::path::Path) -> Value {
    use ddc_model::Verified;
    match ddc_model::verify_file(file) {
        Ok(Verified::Ok) => json!({"status": "ok"}),
        Ok(Verified::NoChecksum) => json!({"status": "no_checksum"}),
        Ok(Verified::MarksNotChecked) => json!({"status": "ok", "hand_marks": "not_checked"}),
        Ok(Verified::Mismatch { stored, actual }) => json!({"status": "mismatch", "stored": stored, "actual": actual}),
        Err(e) => json!({"status": "damaged", "message": e.to_string()}),
    }
}

/// The line `--verify` prints.
pub fn verify_text(v: &Value) -> String {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    match s("status").as_str() {
        "ok" => "  verify: ok, the content matches the checksum of the last save\n".into(),
        "no_checksum" => "  verify: integrity ok; no checksum (saved by an earlier release)\n".into(),
        "unbuildable" => format!("  verify: BROKEN, a service network cannot be built: {}\n", s("message")),
        "mismatch" => format!("  verify: MISMATCH, the content changed after the last save (checksum {}, content {})\n", s("stored"), s("actual")),
        _ => format!("  verify: DAMAGED, {}\n", s("message")),
    }
}

pub fn text(d: &Value) -> String {
    let mut s = format!(
        "{} ({})\n",
        d["file"].as_str().unwrap_or(""),
        d["kind"].as_str().unwrap_or("")
    );
    if let Some(c) = d["counts"].as_object() {
        for (k, n) in c.iter().filter(|(_, n)| n.as_i64().unwrap_or(0) > 0) {
            s += &format!("  {k}: {n}\n");
        }
    }
    s += "  units: m, m2, m3\n";
    if let Some(size) = d["bbox"]["size"].as_array() {
        let f = |v: &Value| format!("{:.2}", v.as_f64().unwrap_or(0.0));
        let at = |k: &str| {
            d["bbox"][k].as_array().map(|a| a.iter().map(f).collect::<Vec<_>>().join(", ")).unwrap_or_default()
        };
        s += &format!(
            "  bbox: min ({}) max ({}) size {} x {} x {}\n",
            at("min"),
            at("max"),
            f(&size[0]),
            f(&size[1]),
            f(&size[2])
        );
    }
    for l in d["levels"].as_array().into_iter().flatten() {
        s += &format!(
            "  level {} @ {}\n",
            l["name"].as_str().unwrap_or(""),
            l["elevation"]
        );
        for (k, c) in l["categories"].as_object().into_iter().flatten() {
            s += &format!(
                "    {k}: {} (length {:.2}, area {:.2}, volume {:.2})\n",
                c["count"],
                c["length"].as_f64().unwrap_or(0.0),
                c["area"].as_f64().unwrap_or(0.0),
                c["volume"].as_f64().unwrap_or(0.0)
            );
        }
    }
    s += &format!("  warnings: {}\n", d["warnings_total"]);
    for w in d["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        s += &format!("    {w}\n");
    }
    if d["verify"].is_object() {
        s += &verify_text(&d["verify"]);
    }
    if let Some(open) = d["rooms_open"].as_array().filter(|a| !a.is_empty()) {
        let ids: Vec<String> = open.iter().map(Value::to_string).collect();
        s += &format!("  rooms not enclosed (room_open): {} ({})\n", open.len(), ids.join(", "));
    }
    s
}
