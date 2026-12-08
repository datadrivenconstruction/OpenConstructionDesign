// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A zone, a reference plane and a room separator changed by the assistant and by hand end the
//! same: the separator tool, the Move tool, the zone panel and Delete on the selection.

use crate::e2e_ai_common::*;
use crate::e2e_common::{assert_same, dump_except};
use ddc_app::editor::Editor;
use ddc_app::tools::{arm, Kind};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::{RoomSpec, SepSpec, ZoneSpec};
use ddc_ui::i18n::Lang;
use serde_json::{json, Value as J};

/// Room, its zone, a reference plane and a room separator.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ids {
    room: i64,
    zone: i64,
    plane: i64,
    sep: i64,
}

/// Four walls around a 6 x 4 m room in a zone; a plane and a separator beside them.
fn fixture() -> (Editor, Ids) {
    let mut ed = Editor::new_in_memory().unwrap();
    let lv = ed.level;
    for (a, b) in [((0.0, 0.0), (6.0, 0.0)), ((6.0, 0.0), (6.0, 4.0)), ((6.0, 4.0), (0.0, 4.0)), ((0.0, 4.0), (0.0, 0.0))] {
        add_wall(&mut ed, lv, a, b);
    }
    let m = &mut ed.model;
    let spec = RoomSpec { level: lv, name: "R".into(), number: String::new(), point: (3.0, 2.0), height: 2.7 };
    let room = m.add_room(&spec).unwrap();
    let zone = m.add_zone(&ZoneSpec { name: "Z".into(), rooms: vec![room] }).unwrap();
    let plane = m.add_ref_plane("RP", (1.0, 7.0), (5.0, 7.0)).unwrap();
    let sep = m.add_room_sep(&SepSpec { level: lv, a: (10.0, 0.0), b: (10.0, 4.0) }).unwrap();
    ed.reload().unwrap();
    (ed, Ids { room, zone, plane, sep })
}

/// The call is a draft, its Apply one undo step, and the model ends where `hand` leaves a twin.
fn same_as_hand(name: &str, args: impl Fn(Ids) -> J, hand: impl Fn(&mut Editor, Ids)) {
    let (mut ed, ids) = fixture();
    let before = live_hash(&ed.model);
    let (mut s, provider) = run(&mut ed, vec![tool(name, args(ids))]);
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{name}: {results:?}");
    assert!(!results[0].1, "{name}: {}", results[0].0);
    assert_eq!(live_hash(&ed.model), before, "{name}: a draft never touches the model");
    apply_and_check(&mut s, &mut ed);
    let (mut twin, tids) = fixture();
    assert_eq!(ids, tids);
    let untouched = live_hash(&twin.model);
    hand(&mut twin, tids);
    assert_ne!(live_hash(&twin.model), untouched, "{name}: the hand path changed nothing: {:?}", twin.status);
    assert_same(&dump_except(&ed.model, NOT_MODEL), &dump_except(&twin.model, NOT_MODEL), name);
}

fn click(ed: &mut Editor, x: f64, y: f64) {
    ed.handle(Event::Move(v2(x, y)));
    ed.handle(Event::Click(v2(x, y)));
}

fn select(ed: &mut Editor, table: &str, id: i64) {
    let sel = ddc_app::elem::by_table(table).and_then(|f| f.sel(id)).expect("a selectable family");
    ed.selection = vec![sel];
}

fn refs(table: &str, id: i64) -> J {
    json!({"refs": [format!("{table}:{id}")]})
}

/// The Move tool by two clicks far from the model, so neither snaps.
fn moved(ed: &mut Editor, table: &str, id: i64, by: (f64, f64)) {
    select(ed, table, id);
    assert!(ddc_app::interact::script::arm(ed, "MV"), "MV");
    ed.handle(Event::Click(v2(20.0, 20.0)));
    ed.handle(Event::Click(v2(20.0 + by.0, 20.0 + by.1)));
}

#[test]
fn a_room_separator_made_by_the_ai_matches_the_separator_tool() {
    let item = json!({"a": [12.0, 0.0], "b": [12.0, 4.0]});
    let args = move |_| json!({"title": "Sep", "cat": "room_sep", "items": [item.clone()]});
    same_as_hand("create_elements", args, |ed, _| {
        arm(ed, Kind::RoomSep, Lang::En);
        click(ed, 12.0, 0.0);
        click(ed, 12.0, 4.0);
        ed.handle(Event::Key(Key::Escape));
    });
}

#[test]
fn moving_a_zone_a_plane_and_a_separator_matches_the_move_tool() {
    for (table, by) in [("zone", (1.0, 0.0)), ("ref_plane", (0.0, 8.0)), ("room_sep", (0.0, 8.0))] {
        let id = |i: Ids| match table {
            "zone" => i.zone,
            "ref_plane" => i.plane,
            _ => i.sep,
        };
        let args = |i: Ids| json!({"title": "Move", "target": refs(table, id(i)), "by": [by.0, by.1]});
        same_as_hand("move_elements", args, |ed, i| moved(ed, table, id(i), by));
    }
}

#[test]
fn a_zone_renamed_by_the_ai_matches_the_zone_panel() {
    let args = |i: Ids| json!({"title": "Name", "target": refs("zone", i.zone), "set": {"name": "Fire 1"}});
    same_as_hand("update_elements", args, |ed, i| {
        ed.model.update_zone(i.zone, &ZoneSpec { name: "Fire 1".into(), rooms: vec![i.room] }).unwrap();
    });
}

#[test]
fn deleting_a_zone_a_plane_and_a_separator_matches_delete_on_the_selection() {
    for table in ["zone", "ref_plane", "room_sep"] {
        let id = |i: Ids| match table {
            "zone" => i.zone,
            "ref_plane" => i.plane,
            _ => i.sep,
        };
        let args = |i: Ids| json!({"title": "Delete", "target": refs(table, id(i))});
        same_as_hand("delete_elements", args, |ed, i| {
            select(ed, table, id(i));
            assert!(ddc_app::elem::delete_selection(ed), "{table}");
        });
    }
}
