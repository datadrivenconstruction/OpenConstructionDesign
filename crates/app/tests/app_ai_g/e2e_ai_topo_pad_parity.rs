// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The terrain's building pad and subregion tools and the assistant's `elem_set` of a terrain's
//! `pads` / `regions` store the same rows, each as one undo step.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_app::elem::api;
use ddc_app::topo::{arm, handle, Tool};
use ddc_app::wall_tool::{Event, Key};
use ddc_geom::v2;
use ddc_model::{TopoSpec, TypeScope};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

/// A 40 x 40 m terrain rising 2 m to the north.
fn fixture() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    let id = ed
        .model
        .add_toposolid(&TopoSpec {
            name: "Ground".into(),
            thickness: 2.0,
            material: "Earth".into(),
            points: vec![
                (0.0, 0.0, 0.0),
                (40.0, 0.0, 0.0),
                (40.0, 40.0, 2.0),
                (0.0, 40.0, 2.0),
                (20.0, 20.0, 1.0),
            ],
            breaklines: vec![],
            boundary: vec![],
        })
        .unwrap();
    ed.reload().unwrap();
    (ed, id)
}

fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .filter(|t| t.0.starts_with("topo"))
        .map(|t| (t.0, t.1))
        .collect()
}

fn value(ed: &Editor, topo: i64, name: &str) -> String {
    api::own_value(&ed.model, "toposolid", topo, name)
        .and_then(|r| r.value)
        .unwrap_or_else(|| panic!("toposolid.{name}"))
}

const OUTLINE: [(f64, f64); 4] = [(10.0, 10.0), (25.0, 10.0), (25.0, 22.0), (10.0, 22.0)];

/// The tool draws `OUTLINE` and closes it with Enter.
fn draw(ed: &mut Editor, tool: Tool) {
    arm(ed, tool, ddc_app::ui_lang());
    assert_eq!(ed.topo.tool, Some(tool), "the tool is armed on the terrain");
    for p in OUTLINE {
        assert!(handle(ed, Event::Click(v2(p.0, p.1))));
    }
    assert!(handle(ed, Event::Key(Key::Enter)));
}

/// The tool on copy A (one undo step, undone exactly), the assistant on copy B (one item, one
/// Apply); the stored terrain rows are the same and both read back the same value.
fn same(case: &str, name: &str, want: &str, ui: impl FnOnce(&mut Editor)) {
    let (mut a, topo) = fixture();
    let start = stored(&a);
    let (n, ops) = (a.undo_len(), journal_len(&a.model));
    ui(&mut a);
    assert_eq!(a.undo_len(), n + 1, "{case}: one undo step");
    assert_eq!(
        journal_len(&a.model),
        ops + 1,
        "{case}: one model operation"
    );
    let done = stored(&a);
    assert_ne!(done, start, "{case}: the tool changed nothing");
    let read = value(&a, topo, name);
    assert_eq!(
        read, want,
        "{case}: the tool's row reads back as the assistant writes it"
    );
    a.undo();
    assert_eq!(stored(&a), start, "{case}: undo takes it back");

    let (mut b, topo) = fixture();
    let (mut s, provider) = run(
        &mut b,
        vec![tool(
            "elem_set",
            json!({"title": case, "ref": format!("toposolid:{topo}"), "name": name, "value": want}),
        )],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1);
    assert!(!results[0].1, "{case}: {}", results[0].0);
    apply_and_check(&mut s, &mut b);
    assert_eq!(
        stored(&b),
        done,
        "{case}: the assistant stores what the tool stores"
    );
    assert_eq!(value(&b, topo, name), read);
}

#[test]
fn a_building_pad_by_the_tool_and_by_the_assistant_is_the_same() {
    let want = "[[0.5,2,0.4,[[10,10],[25,10],[25,22],[10,22]]]]";
    same("pad", "pads", want, |ed| {
        ed.topo.opts.pad_elevation = 0.5;
        ed.topo.opts.slope = 2.0;
        ed.topo.opts.pad_thickness = 0.4;
        draw(ed, Tool::Pad);
    });
}

#[test]
fn a_subregion_by_the_tool_and_by_the_assistant_is_the_same() {
    let want = r#"[["asphalt",[[10,10],[25,10],[25,22],[10,22]]]]"#;
    same("region", "regions", want, |ed| {
        ed.topo.opts.material = 1;
        draw(ed, Tool::Region);
    });
}

/// Rows read back, the same list writes nothing, a left-out row is deleted, and a wrong list
/// changes nothing.
#[test]
fn pads_and_regions_read_back_and_a_wrong_list_changes_nothing() {
    let (mut ed, topo) = fixture();
    let set = |ed: &mut Editor, name: &str, v: &str| {
        api::set(&mut ed.model, "toposolid", topo, name, v, &TypeScope::Auto)
    };
    assert_eq!(value(&ed, topo, "pads"), "[]");
    assert_eq!(value(&ed, topo, "regions"), "[]");
    let two = "[[0,1.5,0.3,[[5,5],[15,5],[15,15]]],[1,1.5,0.3,[[20,20],[30,20],[30,30],[20,30]]]]";
    set(&mut ed, "pads", two).unwrap();
    assert_eq!(value(&ed, topo, "pads"), two);
    let first: i64 = ed.model.pads(topo).unwrap()[0].0;
    let ops = journal_len(&ed.model);
    set(&mut ed, "pads", two).unwrap();
    assert_eq!(journal_len(&ed.model), ops, "the same pads write nothing");
    set(&mut ed, "pads", "[[0,1.5,0.3,[[5,5],[15,5],[15,15]]]]").unwrap();
    let left = ed.model.pads(topo).unwrap();
    assert_eq!(
        (left.len(), left[0].0),
        (1, first),
        "the kept pad keeps its id, the other is gone"
    );
    let regions = r#"[["grass",[[0,0],[8,0],[8,8]]],["water",[[30,0],[38,0],[38,8]]]]"#;
    set(&mut ed, "regions", regions).unwrap();
    assert_eq!(value(&ed, topo, "regions"), regions);
    let ops = journal_len(&ed.model);
    for (name, bad) in [
        ("pads", "[[0,1.5,0.3,[[5,5],[15,5]]]]"),
        ("pads", "[[0,1.5,[[5,5],[15,5],[15,15]]]]"),
        ("pads", "pad"),
        ("regions", r#"[["lava",[[0,0],[8,0],[8,8]]]]"#),
        ("regions", r#"[["grass"]]"#),
    ] {
        assert!(set(&mut ed, name, bad).is_err(), "{name} {bad} is refused");
        assert_eq!(
            journal_len(&ed.model),
            ops,
            "{name} {bad} changed the model"
        );
    }
    set(&mut ed, "regions", "[]").unwrap();
    assert!(ed.model.topo_regions(topo).unwrap().is_empty());
}

/// A changed row edits its pad in place: the ids, names and materials stay, in one operation;
/// a row left out next to a changed one deletes only the left-out pad.
#[test]
fn an_edited_pad_keeps_its_id() {
    let (mut ed, topo) = fixture();
    let set = |ed: &mut Editor, v: &str| {
        api::set(&mut ed.model, "toposolid", topo, "pads", v, &TypeScope::Auto)
    };
    let two = "[[0,1.5,0.3,[[5,5],[15,5],[15,15]]],[1,1.5,0.3,[[20,20],[30,20],[30,30],[20,30]]]]";
    set(&mut ed, two).unwrap();
    let before = ed.model.pads(topo).unwrap();
    let ops = journal_len(&ed.model);
    let edited = "[[0.5,2,0.3,[[5,5],[16,5],[15,15]]],[1,1.5,0.3,[[20,20],[30,20],[30,30],[20,30]]]]";
    set(&mut ed, edited).unwrap();
    assert_eq!(journal_len(&ed.model), ops + 1, "one model operation");
    assert_eq!(value(&ed, topo, "pads"), edited);
    let after = ed.model.pads(topo).unwrap();
    let key = |p: &[(i64, ddc_model::PadSpec)]| -> Vec<(i64, String, String)> {
        p.iter()
            .map(|(id, s)| (*id, s.name.clone(), s.material.clone()))
            .collect()
    };
    assert_eq!(key(&after), key(&before), "ids, names and materials stay");
    let one = "[[2,1.5,0.3,[[5,5],[16,5],[15,15]]]]";
    set(&mut ed, one).unwrap();
    let left = ed.model.pads(topo).unwrap();
    assert_eq!(
        left.iter().map(|p| p.0).collect::<Vec<_>>(),
        vec![before[0].0],
        "the first pad is edited, the second deleted"
    );
    assert_eq!(value(&ed, topo, "pads"), one);
}
