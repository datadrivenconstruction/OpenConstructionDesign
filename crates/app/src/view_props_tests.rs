// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::editor::Editor;
use ddc_model::{ViewGfx, ViewKind};

fn ed() -> Editor {
    Editor::new_in_memory().unwrap()
}

#[test]
fn a_plan_reads_scale_detail_and_range() {
    let e = ed();
    let p = read(&e.model, ViewKey::Plan(e.level)).unwrap();
    assert_eq!(p.scale, Some(100.0), "1:100 when nothing is set");
    assert_eq!(p.detail, DetailLevel::Medium);
    assert_eq!(p.range.map(|r| r.cut), Some(ViewRange::DEFAULT_CUT));
    assert!(p.section.is_none() && p.template.is_none());
    let three = read(&e.model, ViewKey::ThreeD).unwrap();
    assert!(three.scale.is_none() && three.range.is_none(), "3D has no drawing scale or range");
}

#[test]
fn one_change_of_several_fields_is_one_undo_step() {
    let mut e = ed();
    let v = ViewKey::Plan(e.level);
    let before = read(&e.model, v).unwrap();
    let undo = e.undo_len();
    let p = Patch { scale: Some(50.0), detail: Some(DetailLevel::Fine), cut: Some(1.5), ..Default::default() };
    assert!(apply(&mut e, v, p));
    assert_eq!(e.undo_len(), undo + 1, "one undo step");
    let now = read(&e.model, v).unwrap();
    assert_eq!(now.scale, Some(50.0));
    assert_eq!(now.detail, DetailLevel::Fine);
    assert_eq!(now.range.unwrap().cut, 1.5);
    assert_eq!(e.model.anno_scale(AnnoView::Plan(e.level)).unwrap(), 50.0, "the plan chip reads it");
    e.undo();
    assert_eq!(read(&e.model, v).unwrap(), before, "undo brings all of it back");
    e.redo();
    assert_eq!(read(&e.model, v).unwrap(), now);
}

#[test]
fn refusals_change_nothing() {
    let mut e = ed();
    let v = ViewKey::Plan(e.level);
    let undo = e.undo_len();
    // a cut under the bottom, a 3D scale, a range on a section: refused whole
    let bad = Patch { detail: Some(DetailLevel::Fine), cut: Some(-5.0), ..Default::default() };
    assert!(!apply(&mut e, v, bad));
    assert!(e.status.as_deref().is_some_and(|s| !s.is_empty()), "the reason is said");
    assert!(!apply(&mut e, ViewKey::ThreeD, Patch { scale: Some(50.0), ..Default::default() }));
    assert_eq!(e.undo_len(), undo, "nothing half-applied");
    assert_eq!(read(&e.model, v).unwrap().detail, DetailLevel::Medium);
    assert!(!apply(&mut e, v, Patch::default()), "an empty patch is no step");
    assert_eq!(e.undo_len(), undo);
}

#[test]
fn a_template_locks_its_fields_and_unlinking_frees_them() {
    let mut e = ed();
    let v = ViewKey::Plan(e.level);
    let spec = ViewGfx { detail: DetailLevel::Coarse, ..Default::default() };
    let t = e.model.add_view_template("Working", &[TemplateField::Detail], &spec).unwrap();
    assert!(apply(&mut e, v, Patch { template: Some(Some(t)), ..Default::default() }));
    let p = read(&e.model, v).unwrap();
    assert_eq!((p.template, p.detail), (Some(t), DetailLevel::Coarse));
    assert!(p.locked.contains(&TemplateField::Detail));
    let undo = e.undo_len();
    assert!(!apply(&mut e, v, Patch { detail: Some(DetailLevel::Fine), ..Default::default() }), "locked");
    assert_eq!(e.undo_len(), undo);
    // unlink and change in one step
    let p = Patch { template: Some(None), detail: Some(DetailLevel::Fine), ..Default::default() };
    assert!(apply(&mut e, v, p));
    assert_eq!(e.undo_len(), undo + 1);
    let p = read(&e.model, v).unwrap();
    assert_eq!((p.template, p.detail), (None, DetailLevel::Fine));
}

#[test]
fn a_section_takes_its_scale_and_far_clip() {
    let mut e = ed();
    let s = SectionSpec {
        kind: ViewKind::Section,
        name: "A".into(),
        a: (0.0, 0.0),
        b: (6.0, 0.0),
        depth: 4.0,
        far_clip: false,
        steps: vec![],
    };
    let id = e.model.add_view_def(&s).unwrap();
    let v = ViewKey::Section(id);
    let p = Patch { scale: Some(20.0), far_clip: Some(true), far_depth: Some(2.5), ..Default::default() };
    let undo = e.undo_len();
    assert!(apply(&mut e, v, p));
    assert_eq!(e.undo_len(), undo + 1);
    let now = read(&e.model, v).unwrap();
    assert_eq!(now.scale, Some(20.0));
    let sec = now.section.unwrap();
    assert!(sec.far_clip && sec.depth == 2.5 && sec.a == s.a && sec.name == "A");
    assert!(now.range.is_none());
    assert!(!apply(&mut e, v, Patch { cut: Some(1.0), ..Default::default() }), "a section has no plan range");
    let plan = ViewKey::Plan(e.level);
    assert!(!apply(&mut e, plan, Patch { far_clip: Some(true), ..Default::default() }));
}

#[test]
fn zoom_is_100_percent_at_paper_size() {
    let paper = 1000.0 / (100.0 * crate::plan_hud::PX_MM);
    assert_eq!(zoom_pct(100.0, paper), 100);
    assert_eq!(zoom_pct(100.0, 1.22 * paper), 122);
    assert_eq!(zoom_pct(50.0, paper), 50);
}
