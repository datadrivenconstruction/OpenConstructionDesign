// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The card's rows of a diff name every element a plan takes, equal rows too.

use std::collections::BTreeSet;
use std::path::PathBuf;

use ddc_model::{Edit, LayerSpec, Model, RowKind, WallSpec};

use crate::ai::plan::{fingerprint, group_diff, Pages, PlanState};
use crate::ai::validate::PlanSize;

struct Base(PathBuf);

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn base(tag: &str) -> Base {
    Base(std::env::temp_dir().join(format!("ddc-pages-{}-{tag}.db", std::process::id())))
}

fn model() -> (Model, impl Fn(usize, f64) -> WallSpec) {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L", 0.0).unwrap();
    let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let spec = move |k: usize, x: f64| {
        let y = k as f64 * 5.0;
        WallSpec { a: (x, y), b: (x + 4.0, y), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }
    };
    (m, spec)
}

fn plan(m: &Model, head: u64) -> PlanState {
    let mut st = PlanState::default();
    st.steps.push((1, vec![]));
    st.retaken.insert(1, (head, m.retaken_since(head)));
    st
}

#[test]
fn the_card_names_equal_and_unequal_elements() {
    let b = base("sizes");
    let (mut m, spec) = model();
    let ids = m.add_walls(&(0..12).map(|k| spec(k, 0.0)).collect::<Vec<_>>()).unwrap();
    m.snapshot_to(&b.0).unwrap();
    let head = m.change_head();
    // the last six: three made again equal, three elsewhere
    let del: Vec<Edit> = ids[6..].iter().map(|id| Edit::Delete { table: "wall", id: *id }).collect();
    m.apply_edits(&del).unwrap();
    let again: Vec<WallSpec> = (6..12).map(|k| spec(k, if k < 9 { 0.0 } else { 50.0 })).collect();
    assert_eq!(m.add_walls(&again).unwrap(), ids[6..], "setup: the ids are taken again");
    let st = plan(&m, head);
    assert_eq!(st.retaken[&1].1.len(), 6, "setup: {:?}", st.retaken);
    let touched = m.changes_since(head);
    let raw = m.diff_from(&b.0, &touched, 1000).unwrap();
    assert!(!raw.truncated, "setup: the whole diff");
    let mut pages = Pages::new(&st, &touched);
    let mut all = pages.page(&raw);
    let rest = pages.rest(&m);
    let halves = |v: &[crate::ai::plan::ElemDiff]| -> BTreeSet<(i64, bool)> {
        let walls = v.iter().filter(|e| e.key.0 == "wall" && e.kind != RowKind::Changed);
        walls.map(|e| (e.key.1, e.kind == RowKind::Deleted)).collect()
    };
    let want = |r: std::ops::Range<usize>| -> BTreeSet<(i64, bool)> {
        ids[r].iter().flat_map(|id| [(*id, true), (*id, false)]).collect()
    };
    assert_eq!(halves(&rest), want(6..9), "the equal rows");
    assert_eq!(rest.len(), 6);
    assert!(fingerprint(&rest).is_empty(), "an equal pair is no row to compare");
    assert_eq!(fingerprint(&all), fingerprint(&group_diff(&raw)), "the comparison with the applied step");
    all.extend(rest);
    assert_eq!(halves(&all), want(6..12));
    let size = PlanSize::of(&all);
    assert_eq!((size.deleted, size.created), (6, 6));
}

#[test]
fn an_element_made_and_made_again_inside_the_plan_is_not_in_the_base() {
    let b = base("inside");
    let (mut m, spec) = model();
    m.snapshot_to(&b.0).unwrap();
    let head = m.change_head();
    let first = m.add_walls(&[spec(0, 0.0)]).unwrap();
    let del = [Edit::Delete { table: "wall", id: first[0] }];
    m.apply_edits(&del).unwrap();
    assert_eq!(m.add_walls(&[spec(0, 0.0)]).unwrap(), first, "setup: the id is taken again");
    for gone in [false, true] {
        if gone {
            m.apply_edits(&del).unwrap();
        }
        let st = plan(&m, head);
        let touched = m.changes_since(head);
        let mut pages = Pages::new(&st, &touched);
        let raw = m.diff_from(&b.0, &touched, 1000).unwrap();
        let deleted = pages.page(&raw).iter().filter(|e| e.kind == RowKind::Deleted).count();
        assert_eq!((deleted, pages.rest(&m).len()), (0, 0), "gone {gone}");
    }
}
