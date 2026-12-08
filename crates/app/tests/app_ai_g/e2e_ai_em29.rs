// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A zone and a reference plane the AI makes without a name get the name their tool gives: the
//! model ends where the zone and reference plane tools leave a twin.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, count, dump_except};
use ddc_app::editor::Editor;
use ddc_app::tools::{arm, Kind};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::RoomSpec;
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

/// Four walls around a 6 x 4 m room; the room id.
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
        add_wall(&mut ed, lv, a, b);
    }
    let spec = RoomSpec { level: lv, name: "R".into(), number: String::new(), point: (3.0, 2.0), height: 2.7 };
    let id = ed.model.add_room(&spec).unwrap();
    ed.reload().unwrap();
    (ed, id)
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
    ed.handle(Event::Click(v2(x, y)));
}

/// create_elements is a draft, its Apply one undo step, and the model ends where `hand` leaves
/// a twin.
fn same_as_tool(cat: &str, item: J, hand: impl Fn(&mut Editor)) {
    let (mut ed, _) = fixture();
    let before = live_hash(&ed.model);
    let args = json!({"title": "New", "cat": cat, "items": [item]});
    let (mut s, provider) = run(&mut ed, vec![tool("create_elements", args)]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{cat}: {results:?}");
    assert!(!results[0].1, "{cat}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{cat}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);

    let (mut twin, _) = fixture();
    let n = count(&twin.model, cat);
    hand(&mut twin);
    assert_eq!(count(&twin.model, cat), n + 1, "{cat}: the tool made nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), cat);
}

#[test]
fn a_zone_the_ai_makes_without_a_name_is_named_as_the_zone_tool_names_it() {
    let (_, room) = fixture();
    same_as_tool("zone", json!({"rooms": [format!("room:{room}")]}), |ed| {
        arm(ed, Kind::Zone, Lang::En);
        click(ed, 3.0, 2.0);
        ed.handle(Event::Key(Key::Enter));
    });
}

#[test]
fn a_ref_plane_the_ai_makes_without_a_name_is_named_as_its_tool_names_it() {
    same_as_tool("ref_plane", json!({"a": [1.0, 7.0], "b": [5.0, 7.0]}), |ed| {
        arm(ed, Kind::RefPlane, Lang::En);
        click(ed, 1.0, 7.0);
        click(ed, 5.0, 7.0);
    });
}
