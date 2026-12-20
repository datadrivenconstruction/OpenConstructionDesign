// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Version history for the assistant: `list_versions` and `compare_versions` read the versions
//! each save keeps beside the project through the functions of the Version history window;
//! `restore_version` only opens that window's restore question, the person confirms.

use std::path::{Path, PathBuf};

use ddc_ai::CallCx;
use ddc_model::versions::{self, Version};
use ddc_model::{DiffKind, VersionDiff};
use serde_json::{json, Value as J};

use super::fmt::Out;
use super::session::{Core, Done, FromWorker, Handler};
use super::view_tools::ViewCmd;
use crate::collab::versions_win::{listing, now_ms, time_text, Listed};

pub const HANDLERS: &[(&str, Handler)] = &[
    ("list_versions", list_versions),
    ("compare_versions", compare_versions),
    ("restore_version", restore_version),
    ("save_version", save_version),
];

/// Longest list of changed elements in one answer.
const MAX_ELEMENTS: usize = ddc_ai::limits::VERSION_DIFF.us();

fn project(c: &Core) -> Result<PathBuf, String> {
    c.view.project.clone().ok_or_else(|| {
        "the project has no saved file yet: versions are kept from its first save on".to_string()
    })
}

pub fn row_json(r: &Listed) -> J {
    let tables: serde_json::Map<String, J> = r.tables.iter().map(|(t, n)| (t.clone(), json!(n))).collect();
    let mut j = json!({
        "id": r.id(),
        "time": time_text(r.id()),
        "bytes": r.version.bytes,
        "tables": tables,
    });
    if let Some(n) = &r.version.note {
        j["name"] = json!(n.name);
        j["author"] = json!(n.author);
        j["message"] = json!(n.message);
    }
    j
}

/// What `list_versions` lists: the rows of the Version history window, newest first.
pub fn list_json(project: &Path) -> Result<Vec<J>, String> {
    Ok(listing(project)?.iter().map(row_json).collect())
}

fn list_versions(c: &mut Core, _a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let p = project(c)?;
    let items = list_json(&p)?;
    let mut o = Out::new(c.max_chars);
    o.put("total", &json!(items.len()));
    if let Some(why) = versions::blocked(&p) {
        o.put_text("cannot_keep", &why);
    }
    o.list("versions", &items);
    Ok(o.finish().into())
}

/// The kept version `field` names by id, or why not, with the ids there are.
fn version_arg(all: &[Version], a: &J, field: &str) -> Result<Option<Version>, String> {
    let Some(v) = a.get(field).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let ids: Vec<String> = all.iter().take(5).map(|v| v.at_ms.to_string()).collect();
    let id = v.as_i64().ok_or_else(|| format!("{field}: got {v}, expected the id of a version from list_versions"))?;
    match all.iter().find(|v| v.at_ms == id) {
        Some(v) => Ok(Some(v.clone())),
        None if all.is_empty() => Err(format!("{field}: got {id}, but the project has no kept versions yet")),
        None => Err(format!(
            "{field}: got {id}, no kept version has that id; the newest are {}",
            ids.join(", ")
        )),
    }
}

fn change(k: DiffKind) -> &'static str {
    match k {
        DiffKind::HereOnly => "added",
        DiffKind::ThereOnly => "removed",
        DiffKind::Differs => "changed",
    }
}

/// The diff as the assistant reads it: changes from the older side to the newer one.
pub fn diff_json(d: &VersionDiff) -> (Vec<J>, Vec<J>) {
    // a table diff counts against the snapshot: its `added` are only in the older side
    let tables = d
        .tables
        .iter()
        .filter(|t| t.added + t.removed + t.changed > 0)
        .map(|t| json!({"table": t.table, "added": t.removed, "removed": t.added, "changed": t.changed}))
        .collect();
    let elements = d
        .elements
        .iter()
        .take(MAX_ELEMENTS)
        .map(|e| {
            let mut o = json!({"table": e.table, "id": e.id, "change": change(e.kind)});
            if !e.fields.is_empty() {
                o["fields"] = json!(e.fields);
            }
            if let Some(s) = &e.spot {
                o["level"] = json!(s.level);
            }
            o
        })
        .collect();
    (tables, elements)
}

fn compare_versions(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let p = project(c)?;
    let all = versions::list(&p).map_err(|e| e.to_string())?;
    let from = version_arg(&all, a, "from")?.ok_or("from: required, the id of a version from list_versions")?;
    let to = version_arg(&all, a, "to")?;
    let work = crate::collab::work_dir("cmp");
    let got = match &to {
        Some(t) => ddc_model::compare_versions(&t.path, &from.path, &work),
        None => ddc_model::prepare_compare(&from.path, &work).and_then(|copy| c.ed.model.compare_version(&copy)),
    };
    let qty = match &to {
        Some(t) => versions::qty::compare_quantities(&from.path, &t.path, &work.join("q")),
        None => ddc_model::Model::open_snapshot(&from.path, &work.join("qty-older.ddc"))
            .and_then(|older| versions::qty::quantity_delta(&older, &c.ed.model)),
    };
    let _ = std::fs::remove_dir_all(&work);
    let d = got.map_err(|e| e.to_string())?;
    let (tables, elements) = diff_json(&d);
    let mut o = Out::new(c.max_chars);
    o.put("from", &json!({"id": from.at_ms, "time": time_text(from.at_ms)}));
    match &to {
        Some(t) => o.put("to", &json!({"id": t.at_ms, "time": time_text(t.at_ms)})),
        None => o.put("to", &json!("the open model")),
    };
    o.put("total", &json!(d.total));
    o.list("tables", &tables);
    o.list("elements", &elements);
    match qty {
        Ok(q) => {
            o.list("quantities", &qty_json(&q));
        }
        Err(e) => {
            o.put_text("quantities", &format!("not read: {e}"));
        }
    }
    Ok(o.finish().into())
}

/// Quantity and cost changes by material, rounded for reading (m3, m2, money of the rates).
pub fn qty_json(q: &[versions::qty::QtyDelta]) -> Vec<J> {
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    q.iter()
        .map(|d| {
            let mut j = json!({
                "material": d.material,
                "volume_m3": [r(d.volume[0]), r(d.volume[1])],
                "area_m2": [r(d.area[0]), r(d.area[1])],
            });
            if let Some(c) = d.cost_change() {
                j["cost"] = json!([r(d.cost[0].unwrap_or(0.0)), r(d.cost[1].unwrap_or(0.0))]);
                j["cost_change"] = json!(r(c));
            }
            j
        })
        .collect()
}

fn restore_version(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let p = project(c)?;
    let all = versions::list(&p).map_err(|e| e.to_string())?;
    let v = version_arg(&all, a, "id")?.ok_or("id: required, the id of a version from list_versions")?;
    if let Some(why) = versions::blocked(&p) {
        return Err(why);
    }
    c.send(FromWorker::View(ViewCmd::AskRestore(v.path.clone())));
    let mut o = Out::new(c.max_chars);
    o.put("asked", &json!(true));
    o.put("id", &json!(v.at_ms));
    o.put("time", &json!(time_text(v.at_ms)));
    o.put_text(
        "note",
        "the Version history window asks the person; nothing is restored until they confirm, and \
         the current file is kept as a version first",
    );
    Ok(o.finish().into())
}

fn text_arg(a: &J, field: &str) -> String {
    a.get(field).and_then(J::as_str).unwrap_or_default().to_string()
}

/// `branch_to` as a new `.ddc` file directly in the project folder.
fn branch_target(project: &Path, name: &str) -> Result<PathBuf, String> {
    let rel = Path::new(name.trim());
    let plain = rel.components().count() == 1
        && matches!(rel.components().next(), Some(std::path::Component::Normal(_)));
    let ddc = rel.extension().is_some_and(|e| e.eq_ignore_ascii_case("ddc"));
    if !plain || !ddc {
        return Err(format!("branch_to: got {name:?}, expected a file name like option-b.ddc"));
    }
    Ok(project.parent().unwrap_or(Path::new(".")).join(rel))
}

fn save_version(c: &mut Core, a: &J, _cx: &CallCx<'_>) -> Result<Done, String> {
    let p = project(c)?;
    let note = versions::Note {
        name: text_arg(a, "name"),
        author: text_arg(a, "author"),
        message: text_arg(a, "message"),
    };
    let all = versions::list(&p).map_err(|e| e.to_string())?;
    let picked = version_arg(&all, a, "id")?;
    let branch = a.get("branch_to").and_then(J::as_str);
    let mut o = Out::new(c.max_chars);
    match (picked, branch) {
        (None, Some(_)) => return Err("branch_to needs id, the version to start from".into()),
        (Some(v), Some(b)) => {
            let target = branch_target(&p, b)?;
            versions::branch(&p, &v.path, &target).map_err(|e| e.to_string())?;
            o.put("branched", &json!(target.display().to_string()));
            o.put("from", &json!(v.at_ms));
        }
        (Some(v), None) => {
            let r = versions::set_note(&p, &v.path, &note).map_err(|e| e.to_string())?;
            o.put("renamed", &json!(r.at_ms));
        }
        (None, None) => {
            if let Some(why) = versions::blocked(&p) {
                return Err(why);
            }
            let v = versions::snapshot(&p, now_ms(), &note, &versions::Keep::default())
                .map_err(|e| e.to_string())?;
            o.put("id", &json!(v.at_ms));
            o.put("time", &json!(time_text(v.at_ms)));
        }
    }
    Ok(o.finish().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_model::versions::{record, Keep};
    use ddc_model::Model;

    #[test]
    fn the_assistant_lists_what_the_window_lists() {
        let d = std::env::temp_dir().join(format!("ddc-ai-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("house.ddc");
        let mut m = Model::open(":memory:").unwrap();
        m.add_level("L1", 0.0).unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        record(&p, 1_800_000_000_000, &Keep::default()).unwrap();
        m.add_level("L2", 3.0).unwrap();
        m.save_project_to(&p, &mut |_, _| Ok(())).unwrap();
        record(&p, 1_800_000_060_000, &Keep::default()).unwrap();
        let ui = listing(&p).unwrap();
        let ai = list_json(&p).unwrap();
        assert_eq!(ui.len(), 2);
        assert_eq!(ai.len(), ui.len());
        for (u, j) in ui.iter().zip(&ai) {
            assert_eq!(j["id"].as_i64(), Some(u.id()));
            assert_eq!(j["bytes"].as_u64(), Some(u.version.bytes));
            assert_eq!(j["time"].as_str(), Some(time_text(u.id()).as_str()));
            let t = j["tables"].as_object().unwrap();
            assert_eq!(t.len(), u.tables.len());
            for (name, n) in &u.tables {
                assert_eq!(t[name].as_u64(), Some(*n), "{name}");
            }
        }
        assert_eq!(ai[0]["tables"]["level"].as_u64(), Some(2), "{ai:?}");
        assert_eq!(ai[1]["tables"]["level"].as_u64(), Some(1));
        assert!(ai[0].get("name").is_none(), "an automatic version has no name");
        let note = versions::Note { name: "Issued".into(), author: "QA".into(), message: "m".into() };
        versions::snapshot(&p, 1_800_000_120_000, &note, &Keep::default()).unwrap();
        let named = list_json(&p).unwrap();
        assert_eq!(named.len(), 2, "unchanged content is named, not copied");
        let first = (named[0]["name"].as_str(), named[0]["author"].as_str());
        assert_eq!(first, (Some("Issued"), Some("QA")));
        // a wrong id is named with the ids there are
        let all = versions::list(&p).unwrap();
        let e = version_arg(&all, &json!({"from": 7}), "from").unwrap_err();
        assert!(e.contains("from: got 7") && e.contains("1800000060000"), "{e}");
        let e = version_arg(&all, &json!({"from": "x"}), "from").unwrap_err();
        assert!(e.contains("expected the id"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn table_counts_read_from_the_older_side_to_the_newer() {
        let d = VersionDiff {
            elements: vec![],
            total: 3,
            tables: vec![ddc_model::TableDiff { table: "wall".into(), added: 1, removed: 2, changed: 0 }],
        };
        let (t, _) = diff_json(&d);
        assert_eq!(t[0]["added"], json!(2));
        assert_eq!(t[0]["removed"], json!(1));
    }

    #[test]
    fn a_branch_goes_to_a_plain_ddc_name_beside_the_project() {
        let p = Path::new("/w/house.ddc");
        assert_eq!(branch_target(p, " option-b.ddc ").unwrap(), Path::new("/w/option-b.ddc"));
        for bad in ["../x.ddc", "sub/x.ddc", "/abs.ddc", "x.txt", "", "."] {
            let e = branch_target(p, bad).unwrap_err();
            assert!(e.starts_with("branch_to: got"), "{bad}: {e}");
        }
    }
}
