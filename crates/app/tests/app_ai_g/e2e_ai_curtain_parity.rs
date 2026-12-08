// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A curtain wall panel kind and a mullion section, set by the editor and by update_elements on
//! a twin: the stored wall is the same. The editor writes one undo step per edit; the AI item,
//! all its fields, is one undo step at Apply.

use crate::{e2e_ai_common, e2e_common};

use ddc_app::editor::Editor;
use ddc_geom::v2;
use ddc_model::{MullionSection, PanelKind};
use e2e_ai_common::*;
use e2e_common::{dump_except, journal_len};
use serde_json::json;

fn wall() -> (Editor, i64) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.add_curtains(&[(v2(0.0, 0.0), v2(6.0, 0.0), 0.0)]);
    ed.reload().unwrap();
    let id = ed.curtains[0].id;
    (ed, id)
}

/// The stored rows of the wall and of its panels.
fn stored(ed: &Editor) -> Vec<(String, Vec<String>)> {
    dump_except(&ed.model, NOT_MODEL)
        .into_iter()
        .filter(|t| t.0 == "curtain_wall" || t.0 == "curtain_panel")
        .map(|t| (t.0, t.1))
        .collect()
}

fn cell(ed: &Editor, id: i64, k: usize) -> (usize, usize) {
    let c = &ed.curtain(id).unwrap().layout.layout.cells[k];
    (c.i, c.j)
}

fn by_ai(ed: &mut Editor, id: i64, set: serde_json::Value) {
    let (mut s, provider) = run(
        ed,
        vec![tool(
            "update_elements",
            json!({"title": "Curtain wall", "target": {"refs": [format!("curtain:{id}")]}, "set": set}),
        )],
    );
    let results = tool_results(&provider);
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(!results[0].1, "{}", results[0].0);
    apply_and_check(&mut s, ed);
}

#[test]
fn a_panel_kind_set_by_the_editor_and_by_the_ai_is_the_same() {
    let (mut a, id) = wall();
    let (i, j) = cell(&a, id, 1);
    let ops = journal_len(&a.model);
    a.set_panel_kind(id, 1, PanelKind::Solid);
    assert_eq!(journal_len(&a.model), ops + 1, "one undo step: {:?}", a.status);
    assert_eq!(a.curtain(id).unwrap().layout.panels[1].kind, PanelKind::Solid);

    let (mut b, twin) = wall();
    assert_eq!(id, twin);
    by_ai(&mut b, id, json!({"panels": [[i, j, "solid"]]}));
    assert_eq!(b.curtain(id).unwrap().layout.panels[1].kind, PanelKind::Solid);
    assert_eq!(stored(&b), stored(&a), "the AI stores what the editor stores");
}

#[test]
fn a_panel_keeps_its_name_when_the_ai_changes_its_kind() {
    let (mut a, id) = wall();
    a.set_panel(id, 2, |p| p.name = "Entry".into());
    let (i, j) = cell(&a, id, 2);
    a.set_panel_kind(id, 2, PanelKind::Window);

    let (mut b, _) = wall();
    b.set_panel(id, 2, |p| p.name = "Entry".into());
    by_ai(&mut b, id, json!({"panels": [[i, j, "window"]]}));
    assert_eq!(b.curtain(id).unwrap().layout.panels[2].name, "Entry");
    assert_eq!(stored(&b), stored(&a));
}

#[test]
fn a_mullion_section_set_by_the_editor_and_by_the_ai_is_the_same() {
    let (mut a, id) = wall();
    let ops = journal_len(&a.model);
    a.edit_curtain(id, |s| {
        s.lines.u.push((1, None, MullionSection::Rect { w: 0.08, d: 0.2 }));
        s.lines.u.push((0, Some(0), MullionSection::Circle { d: 0.1 }));
        s.lines.v.push((1, Some(0), MullionSection::None));
    });
    assert_eq!(journal_len(&a.model), ops + 1, "one undo step: {:?}", a.status);
    assert_eq!(a.curtain(id).unwrap().spec().lines.u.len(), 2);

    let (mut b, twin) = wall();
    assert_eq!(id, twin);
    by_ai(&mut b, id, json!({"mullions": [["u", 1, null, [0.08, 0.2]], ["u", 0, 0, 0.1], ["v", 1, 0, "none"]]}));
    assert_eq!(b.curtain(id).unwrap().spec().lines, a.curtain(id).unwrap().spec().lines);
    assert_eq!(stored(&b), stored(&a), "the AI stores what the editor stores");
}

#[test]
fn a_mullion_override_the_ai_sets_to_default_is_dropped() {
    let (mut a, id) = wall();
    a.edit_curtain(id, |s| s.lines.u.push((1, None, MullionSection::Circle { d: 0.1 })));
    let plain = wall().0;
    by_ai(&mut a, id, json!({"mullions": [["u", 1, null, "default"]]}));
    assert!(a.curtain(id).unwrap().spec().lines.is_empty());
    assert_eq!(stored(&a), stored(&plain));
}
