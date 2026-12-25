// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser's autosaved draft: a `.ddcrev` built in memory from the open editor must pass the
//! same checks as `ddc publish` (manifest, hashes, rows, diff against the chain tip).

use std::collections::BTreeSet;

use ddc_app::editor::delete_deps::collect_exact;
use ddc_app::editor::{Editor, Sel};
use ddc_app::link::package;
use ddc_app::link::publish::{package_draft, rows_of_model, DraftArgs};
use ddc_io::contract::{validate, Doc};
use ddc_io::elements_parquet::{read_parquet, ElementRow};
use serde_json::Value;

const PROJECT: &str = "746402cb-14a8-430c-b3b9-9c6908fa75d7";
const TIP: &str = "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f";
const DRAFT: &str = "5b0c7e21-9d3f-4a8e-b6c1-2f4d8a9e0c13";

fn example() -> Editor {
    let brief: Value = serde_json::from_str(include_str!("../../io/contract/examples/brief.de-residential.json")).unwrap();
    ddc_app::link::gen::build(&brief).unwrap().0
}

fn keys(rows: &[ElementRow]) -> BTreeSet<String> {
    rows.iter().map(|r| r.key.clone()).collect()
}

fn draft(ed: &mut Editor, parent: Option<(String, Vec<ElementRow>)>) -> (Value, std::collections::BTreeMap<String, Vec<u8>>) {
    let a = DraftArgs { project_id: PROJECT.into(), name: "Entwurf".into(), revision_id: Some(DRAFT.into()), parent, ..Default::default() };
    let (zip, rows) = package_draft(ed, a).unwrap();
    let m = package::verify_bytes(&zip).unwrap();
    validate(Doc::Revision, &m).unwrap();
    let files = package::read_all_bytes(&zip).unwrap();
    // the rows handed back (the page's ifc_class/type_key per key) are the package's
    let ids = |r: &[ElementRow]| r.iter().map(|x| (x.key.clone(), x.ifc_class.clone(), x.type_key.clone())).collect::<BTreeSet<_>>();
    assert_eq!(ids(&read_parquet(files["elements.parquet"].clone()).unwrap()), ids(&rows));
    (m, files)
}

/// Keyed walls in key order: on the open storey, or on the others.
fn walls(ed: &Editor, here: bool) -> Vec<(String, i64)> {
    let open: BTreeSet<i64> = ed.walls.iter().map(|w| w.id).collect();
    let mut v: Vec<(String, i64)> = ed
        .model
        .element_keys()
        .unwrap()
        .into_iter()
        .filter(|((t, id), _)| t == "wall" && open.contains(id) == here)
        .map(|((_, id), k)| (k, id))
        .collect();
    v.sort();
    v
}

#[test]
fn a_draft_built_in_memory_passes_the_contract_and_diffs_against_the_tip() {
    let mut ed = example();
    let (m, files) = draft(&mut ed, None);
    assert_eq!(m["project_ref"]["erp_project_id"], PROJECT);
    assert_eq!(m["revision_id"], DRAFT);
    assert!(m["parent_revision_id"].is_null());
    assert!(!files.contains_key("diff.json"));
    let tip_rows = read_parquet(files["elements.parquet"].clone()).unwrap();
    assert!(!tip_rows.is_empty());

    // a tip the page holds as a model gives the rows its package carries
    assert_eq!(keys(&rows_of_model(&files["model.ddc"]).unwrap()), keys(&tip_rows));
    // the model in the package opens again and keeps the keys minted for it
    assert_eq!(keys(&read_parquet(draft(&mut ed, None).1["elements.parquet"].clone()).unwrap()), keys(&tip_rows));

    // an edit, then the draft against the tip: diff.json names the removed wall
    // the first one that goes without a question (few dependents)
    let quiet = |id: i64| !collect_exact(&ed.model, &[("wall".to_string(), id)], ed.level).needs_confirm();
    let (key, wall) = walls(&ed, true).into_iter().find(|w| quiet(w.1)).expect("a wall with few dependents");
    ed.selection = vec![Sel::Wall(wall)];
    ed.delete_selection();
    let (m, files) = draft(&mut ed, Some((TIP.into(), tip_rows)));
    assert_eq!(m["parent_revision_id"], TIP);
    let diff: Value = serde_json::from_slice(&files["diff.json"]).unwrap();
    validate(Doc::Diff, &diff).unwrap();
    assert!(diff["removed"].as_array().unwrap().iter().any(|k| k == key.as_str()), "{key} in {}", diff["removed"]);
}

#[test]
fn no_column_or_property_of_the_package_names_a_price() {
    use ddc_model::MaterialRate;
    fn names(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => o.iter().for_each(|(k, x)| {
                out.push(k.to_lowercase());
                names(x, out);
            }),
            Value::Array(a) => a.iter().for_each(|x| names(x, out)),
            Value::String(t) if t.starts_with(['{', '[']) => {
                if let Ok(x) = serde_json::from_str(t) {
                    names(&x, out);
                }
            }
            _ => {}
        }
    }
    let mut ed = example();
    let material = ed.model.sql().query_row("SELECT material FROM wall_type_layer LIMIT 1", [], |r| r.get::<_, String>(0)).unwrap();
    let rate = MaterialRate { value: 200.0, unit: "m3".into() };
    ed.model.set_material_rate(&material, Some(&rate)).unwrap();
    let (manifest, files) = draft(&mut ed, None);
    let mut n = vec![];
    names(&manifest, &mut n);
    for r in read_parquet(files["elements.parquet"].clone()).unwrap() {
        names(&ddc_app::link::publish::row_json(&r), &mut n);
    }
    let glb = &files["geometry.glb"];
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    names(&serde_json::from_slice(&glb[20..20 + len]).unwrap(), &mut n);
    assert!(n.iter().any(|k| k == "ddc_layers"), "the layers are read");
    let bad: Vec<_> = n.iter().filter(|k| k.contains("price") || k.contains("cost") || k.split('_').any(|p| p == "rate")).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn a_wall_of_another_storey_goes_after_the_question_and_is_listed_as_removed() {
    let mut ed = example();
    let tip_rows = read_parquet(draft(&mut ed, None).1["elements.parquet"].clone()).unwrap();
    let (key, wall) = walls(&ed, false).remove(0);
    let removed = |ed: &mut Editor| -> Vec<String> {
        let (_, files) = draft(ed, Some((TIP.into(), tip_rows.clone())));
        let diff: Value = serde_json::from_slice(&files["diff.json"]).unwrap();
        validate(Doc::Diff, &diff).unwrap();
        diff["removed"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect()
    };
    let there = |ed: &Editor| -> bool {
        ed.model.sql().query_row("SELECT count(*) FROM wall WHERE id=?1", [wall], |r| r.get::<_, i64>(0)).unwrap() == 1
    };

    ed.selection = vec![Sel::Wall(wall)];
    ed.delete_selection();
    let asked = ed.pending_delete.as_ref().expect("asks first");
    assert!(asked.deps.other_level > 0);
    assert!(there(&ed), "nothing goes before the answer");
    assert!(!removed(&mut ed).contains(&key), "{key} is listed before the answer");

    // the draft taken while the question is open must not void the answer
    assert!(ed.confirm_delete());
    assert!(!there(&ed));
    let gone = removed(&mut ed);
    assert!(gone.contains(&key), "{key} in {gone:?}");
}

/// The publish checks refuse the package; the page then keeps the plain model as its local copy.
#[test]
fn a_model_the_checks_refuse_gives_no_package_but_comes_back_from_its_bytes() {
    use ddc_model::{OpeningSpec, WallSpec};
    let mut ed = Editor::new_in_memory().unwrap();
    let (level, wall_type) = (ed.level, ed.types[1].id);
    let w = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let wall = ed.model.add_wall(&w).unwrap();
    let door = OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() };
    ed.model.add_opening(wall, &door).unwrap();
    let args = || DraftArgs { project_id: PROJECT.into(), name: "Entwurf".into(), revision_id: Some(DRAFT.into()), ..Default::default() };
    assert!(package_draft(&mut ed, args()).is_ok(), "the same wall passes before its top is lowered");

    ed.model.set_wall_top_profile(wall, Some(&[(0.0, 1.0), (6.0, 1.0)])).unwrap();
    let refused = package_draft(&mut ed, args()).err().expect("the door is above the lowered top");
    assert_eq!(refused.kind, "qa", "{}", refused.msg);

    let copy = ddc_model::Model::from_bytes(&ed.model.to_bytes().unwrap()).unwrap();
    let mut again = Editor::new_in_memory().unwrap();
    again.replace_model(copy).unwrap();
    assert_eq!(again.model.wall_top_profile(wall).unwrap(), ed.model.wall_top_profile(wall).unwrap());
    let refused = package_draft(&mut again, args()).err().expect("the restored model holds the same finding");
    assert_eq!(refused.kind, "qa", "{}", refused.msg);
}

/// The demo stand's tip revision: the DE example's package, written to `DDC_DEMO_DDCREV`.
/// `cargo test -p ddc-app --features link --test web_draft -- --ignored demo`
#[test]
#[ignore]
fn demo_package() {
    let mut ed = example();
    let a = DraftArgs { project_id: PROJECT.into(), name: "Wohnhaus München".into(), ..Default::default() };
    let (zip, rows) = package_draft(&mut ed, a).unwrap();
    validate(Doc::Revision, &package::verify_bytes(&zip).unwrap()).unwrap();
    assert!(rows.iter().any(|r| r.ifc_class.starts_with("IfcWall")));
    std::fs::write(std::env::var("DDC_DEMO_DDCREV").unwrap(), zip).unwrap();
}
