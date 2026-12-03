// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The browser's autosave must not put a step of its own between the person and their undo.

use ddc_app::editor::Editor;
use ddc_app::link::publish::{package_draft, DraftArgs};
use ddc_geom::v2;

fn autosave(ed: &mut Editor) -> Vec<String> {
    let a = DraftArgs { project_id: "746402cb-14a8-430c-b3b9-9c6908fa75d7".into(), name: "draft".into(), ..Default::default() };
    let mut k: Vec<String> = package_draft(ed, a).unwrap().1.into_iter().map(|r| r.key).collect();
    k.sort();
    k
}

#[test]
fn a_drawn_wall_is_undone_and_redone_after_every_autosave() {
    ddc_app::start::link_all();
    let mut ed = Editor::start_project().unwrap();
    ed.commit_walls(vec![(v2(0.0, 0.0), v2(5.0, 0.0))]);
    assert_eq!(ed.walls.len(), 1);
    let first = autosave(&mut ed);
    assert!(!first.is_empty());
    assert_eq!(autosave(&mut ed), first, "the next draft names the wall the same");
    for round in 0..2 {
        ed.undo();
        assert_eq!(ed.walls.len(), 0, "undo, round {round}");
        autosave(&mut ed);
        ed.redo();
        assert_eq!(ed.walls.len(), 1, "redo, round {round}");
        autosave(&mut ed);
    }
}
