// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A door arrayed by the assistant and by the Array tool ends the same: the call is a draft, its
//! Apply one undo step, the model equals a twin arrayed by hand, and every copy stays on its wall.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::{Editor, Sel};
use ddc_app::wall_tool::Event;
use ddc_geom::v2;
use serde_json::json;

/// One 10 m wall and a door on it; the ids are the same in every fixture.
fn fixture() -> (Editor, i64, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let level = ed.level;
    let wall = add_wall(&mut ed, level, (0.0, 0.0), (10.0, 0.0));
    let door = add_door(&mut ed, wall, 1.0);
    (ed, wall, door)
}

fn hosts(ed: &Editor) -> Vec<i64> {
    let sql = ed.model.sql();
    let mut st = sql.prepare("SELECT wall FROM opening ORDER BY id").unwrap();
    let v = st.query_map([], |r| r.get(0)).unwrap();
    v.collect::<Result<_, _>>().unwrap()
}

#[test]
fn arraying_an_opening_matches_the_array_tool_and_stays_on_its_wall() {
    let (mut ed, wall, door) = fixture();
    let before = live_hash(&ed.model);
    let args = json!({"title": "Row", "target": {"refs": [format!("opening:{door}")]},
        "mode": "linear", "count": 4, "step": [2.0, 0.0]});
    let (mut s, provider) = run(&mut ed, vec![tool("array_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, twall, tdoor) = fixture();
    assert_eq!((wall, door), (twall, tdoor));
    let untouched = live_hash(&twin.model);
    twin.selection = vec![Sel::Opening(tdoor)];
    assert!(ddc_app::interact::script::arm(&mut twin, "AR"));
    twin.handle(Event::Click(v2(1.0, 2.0)));
    twin.handle(Event::Click(v2(3.0, 2.0)));
    assert_ne!(live_hash(&twin.model), untouched, "the hand path changed nothing");

    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), "array");
    for e in [&ed, &twin] {
        assert_eq!(hosts(e), vec![wall; 4], "every copy stays on the host wall");
    }
}
