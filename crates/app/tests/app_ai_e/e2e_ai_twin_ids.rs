// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Elements that repeat one GlobalId are linked under suffixed keys; every reader of the app
//! shows and finds the bare id of the file.

use crate::e2e_ai_common;

use ddc_ai::fake::ScriptedProvider;
use ddc_ai::Mode;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::json;

const ID: &str = "0twinTwinTwinTwinTwin1";

/// Two walls linked as copies of one GlobalId.
fn twins() -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    let wall_type = ed.model.add_wall_type("Inner 200", &concrete(0.2)).unwrap();
    let level = ed.level;
    let spec = |y: f64| ddc_model::WallSpec { a: (0.0, y), b: (5.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let walls = ed.model.add_walls(&[spec(0.0), spec(4.0)]).unwrap();
    for (n, w) in walls.iter().enumerate() {
        let key = format!("{ID}~00000000000000aa~000000000000000{n}~00000000000000cc");
        ed.model
            .sql()
            .execute("INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('a.ifc',?1,'wall',?2)", rusqlite::params![key, w])
            .unwrap();
    }
    ed.reload().unwrap();
    ed
}

#[test]
fn the_assistant_finds_both_copies_by_the_id_of_the_file() {
    let mut ed = twins();
    let provider = ScriptedProvider::new(script(vec![tool(
        "query_elements",
        json!({"filter": format!("globalid={ID}"), "fields": ["globalid"]}),
    )]));
    let mut s = start(&mut ed, cfg(provider.clone()));
    turn(&mut s, &mut ed, "find the wall by its id", Mode::Propose);
    let results = tool_results(&provider);
    assert!(!results[0].1, "{results:?}");
    let v = parsed(&results[0].0);
    assert_eq!(v["total"], 2, "{v}");
    assert!(!results[0].0.contains('~'), "{v}");
}

#[test]
fn a_linked_model_names_both_copies_by_the_id_of_the_file() {
    let mut ed = twins();
    let model = std::mem::replace(&mut ed.model, ddc_model::Model::open(":memory:").unwrap());
    let data = ddc_app::links_ui::load::build(model).unwrap();
    let ids: Vec<&str> = data.elems.iter().filter(|e| e.kind == "wall").map(|e| e.guid.as_str()).collect();
    assert_eq!(ids, [ID, ID]);
}
