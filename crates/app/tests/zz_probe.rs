// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Probe: which deleted walls the draft's diff names, wall by wall, in key order.

use std::collections::BTreeSet;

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

#[test]
fn probe_removed_walls_by_key() {
    let mut ed = example();
    let mut walls: Vec<(String, i64)> =
        ed.model.element_keys().unwrap().into_iter().filter(|((t, _), _)| t == "wall").map(|((_, id), k)| (k, id)).collect();
    walls.sort();
    let (_, files) = draft(&mut ed, None);
    let tip = read_parquet(files["elements.parquet"].clone()).unwrap();
    println!("WALLS {}", walls.len());
    for (key, _) in walls.iter().step_by(6) {
        let mut ed = example();
        let id = ed.model.element_keys().unwrap().into_iter().find(|(_, k)| k == key).map(|((_, id), _)| id).unwrap();
        ed.selection = vec![Sel::Wall(id)];
        ed.delete_selection();
        let (_, files) = draft(&mut ed, Some((TIP.into(), tip.clone())));
        let diff: Value = serde_json::from_slice(&files["diff.json"]).unwrap();
        let hit = diff["removed"].as_array().unwrap().iter().any(|k| k == key.as_str());
        println!("PROBE {key} {hit}");
    }
}
