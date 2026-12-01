// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Equal rows of a transaction the change log folds into a whole table.

use ddc_model::{Edit, LayerSpec, Model, RowKind, Target, WallSpec};

use crate::ai::plan::{Pages, PlanState};
use crate::ai::validate::{mass_issues_of, Tally};

const N: usize = 4200;

#[test]
fn equal_walls_of_a_large_copy_are_a_mass_deletion() {
    let path = std::env::temp_dir().join(format!("ddc-large-copy-{}.db", std::process::id()));
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let specs: Vec<WallSpec> = (0..N)
        .map(|k| {
            let y = k as f64 * 5.0;
            WallSpec { a: (0.0, y), b: (4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
        })
        .collect();
    let stay: Vec<Target> = m.add_walls(&specs).unwrap().into_iter().map(Target::Wall).collect();
    let gone = m.copy_elements(&stay, &[(100.0, 0.0)]).unwrap();
    m.snapshot_to(&path).unwrap();
    let head = m.change_head();
    let del: Vec<Edit> = gone
        .iter()
        .map(|t| match t {
            Target::Wall(id) => Edit::Delete { table: "wall", id: *id },
            _ => panic!("setup: not a wall"),
        })
        .collect();
    m.apply_edits(&del).unwrap();
    let again = m.copy_elements(&stay, &[(100.0, 0.0)]).unwrap();
    assert!(again == gone, "setup: the ids are taken again");
    let mut st = PlanState::default();
    st.steps.push((1, vec![]));
    st.retaken.insert(1, (head, m.retaken_since(head)));
    assert_eq!(st.retaken[&1].1.len(), N, "setup: the journal");
    let touched = m.changes_since(head);
    assert!(touched.whole("wall") && !touched.all, "setup: the change log has the rows or lost the window");
    let mut pages = Pages::new(&st, &touched);
    let (mut tally, mut differ) = (Tally::default(), 0);
    m.diff_pages(&path, &touched, 200_000, &mut |raw| {
        let page = pages.page(&raw);
        differ += page.iter().filter(|e| e.key.0 == "wall").count();
        tally.add(&page);
    })
    .unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(differ, 0, "setup: the rows are equal");
    let rest = pages.rest(&m);
    tally.add(&rest);
    assert_eq!(rest.iter().filter(|e| e.kind == RowKind::Deleted).count(), N, "the card");
    assert_eq!((tally.size.deleted, tally.size.created), (N, N), "the count");
    let issues = mass_issues_of(&m, &tally, false);
    assert!(issues.iter().any(|i| i.text_key == "ai.issue.mass_delete"), "the gate");
}
