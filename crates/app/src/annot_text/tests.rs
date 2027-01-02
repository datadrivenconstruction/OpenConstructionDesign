// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use ddc_model::{LayerSpec, WallSpec};

fn editor() -> Editor {
    with(|s| *s = State::default());
    Editor::new_in_memory().unwrap()
}

fn plan(e: &Editor) -> Vec<Anno> {
    e.model.annos(AnnoView::Plan(e.level)).unwrap()
}

fn clicks(e: &mut Editor, pts: &[(f64, f64)]) {
    for p in pts {
        e.handle(Event::Click(v2(p.0, p.1)));
    }
}

/// Node line (0,0)-(4,0), tool released.
fn with_line(e: &mut Editor) -> i64 {
    arm(e, Kind::DetailLine, Lang::En);
    clicks(e, &[(0.0, 0.0), (4.0, 0.0)]);
    e.handle(Event::Key(Key::Enter));
    e.set_mode(Mode::Select);
    plan(e)[0].id
}

#[test]
fn bullets_are_set_and_taken_off_the_lines_of_the_cursor() {
    let text = "Walls\nBrick\n\nD\u{E4}mmung";
    // the cursor in the second line
    assert_eq!(toggle_bullets(text, 7, 7), ("Walls\n\u{2022} Brick\n\nD\u{E4}mmung".into(), 13));
    // a selection over all, the empty line stays empty
    let (all, end) = toggle_bullets(text, 20, 0);
    assert_eq!(all, "\u{2022} Walls\n\u{2022} Brick\n\n\u{2022} D\u{E4}mmung");
    assert_eq!(end, all.chars().count());
    assert_eq!(toggle_bullets(&all, 0, end), (text.to_string(), text.chars().count()));
    // one of two has it: the other gets it
    assert_eq!(toggle_bullets("\u{2022} A\nB", 0, 5).0, "\u{2022} A\n\u{2022} B");
    // a new list begins on an empty line
    assert_eq!(toggle_bullets("", 0, 0), ("\u{2022} ".into(), 2));
}

/// Every language names the button.
#[test]
fn the_bullet_button_has_a_name() {
    for l in Lang::ALL {
        let name = Catalog::new(*l).t("annot_text.opt.bullets");
        assert!(!name.is_empty() && name != "annot_text.opt.bullets", "{l:?}");
    }
}

#[test]
fn text_is_typed_in_place_and_placed_as_one_undo_step() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    assert!(with(|s| s.edit.is_some()));
    assert!(plan(&e).is_empty());
    with(|s| s.edit.as_mut().unwrap().buf = "Line 1\nLine 2\n".into());
    // a click outside the field commits, rather than placing the next text
    clicks(&mut e, &[(9.0, 9.0)]);
    assert!(with(|s| s.edit.is_none()));
    let all = plan(&e);
    assert_eq!(all.len(), 1);
    match &all[0].shape {
        AnnoShape::Text(n) => assert_eq!(n.text, "Line 1\nLine 2"),
        s => panic!("{s:?}"),
    }
    e.undo();
    assert!(plan(&e).is_empty());
}

#[test]
fn empty_new_text_is_not_placed_and_cancel_keeps_the_tool() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0), (2.0, 2.0)]);
    assert!(plan(&e).is_empty());
    clicks(&mut e, &[(1.0, 1.0)]);
    e.handle(Event::Key(Key::Escape));
    assert!(with(|s| s.edit.is_none() && s.draft.is_some()));
    e.handle(Event::Key(Key::Escape));
    assert!(!busy());
    assert_eq!(e.wall_mode(), Mode::Select);
}

#[test]
fn a_note_opened_and_left_unchanged_adds_no_undo_step() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    test_buffer("Old");
    clicks(&mut e, &[(9.0, 9.0)]);
    e.set_mode(Mode::Select);
    let steps = e.undo_len();
    clicks(&mut e, &[(1.0, 1.0), (1.0, 1.0)]);
    assert_eq!(with(|s| s.edit.as_ref().unwrap().buf.clone()), "Old");
    clicks(&mut e, &[(9.0, 9.0)]);
    assert_eq!(e.undo_len(), steps);
}

#[test]
fn second_click_edits_existing_text_and_clearing_deletes_it() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Old".into());
    clicks(&mut e, &[(9.0, 9.0)]);
    e.set_mode(Mode::Select);
    let id = plan(&e)[0].id;
    clicks(&mut e, &[(1.0, 1.0)]);
    assert_eq!(single(&e), Some(id));
    assert!(with(|s| s.edit.is_none()));
    clicks(&mut e, &[(1.0, 1.0)]);
    assert_eq!(with(|s| s.edit.as_ref().unwrap().buf.clone()), "Old");
    with(|s| s.edit.as_mut().unwrap().buf = "New".into());
    clicks(&mut e, &[(9.0, 9.0)]);
    match &e.model.anno(id).unwrap().shape {
        AnnoShape::Text(n) => assert_eq!(n.text, "New"),
        s => panic!("{s:?}"),
    }
    e.undo();
    match &e.model.anno(id).unwrap().shape {
        AnnoShape::Text(n) => assert_eq!(n.text, "Old"),
        s => panic!("{s:?}"),
    }
    e.selection = vec![Sel::Anno(id)];
    edit_existing(&e, id);
    with(|s| s.edit.as_mut().unwrap().buf = "  ".into());
    commit_edit(&mut e);
    assert!(plan(&e).is_empty());
}

#[test]
fn leader_collects_tip_then_text_position() {
    let mut e = editor();
    arm(&mut e, Kind::Leader, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (3.0, 3.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Note".into());
    commit_edit(&mut e);
    let all = plan(&e);
    assert_eq!(all.len(), 1);
    match &all[0].shape {
        AnnoShape::Text(n) => {
            assert_eq!(n.leaders.len(), 1);
            assert_ne!(n.leaders[0].to, n.pos);
        }
        s => panic!("{s:?}"),
    }
}

#[test]
fn second_leader_is_added_to_selected_text_and_ends_the_tool() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Note".into());
    commit_edit(&mut e);
    let id = plan(&e)[0].id;
    let v = AnnoView::Plan(e.level);
    apply(&mut e, v, Some(Act::AddLeader(id)));
    clicks(&mut e, &[(5.0, 5.0)]);
    assert_eq!(e.wall_mode(), Mode::Select);
    match &e.model.anno(id).unwrap().shape {
        AnnoShape::Text(n) => assert_eq!(n.leaders.len(), 1),
        s => panic!("{s:?}"),
    }
}

/// The clicked leader goes, a click beside them asks again, the last one goes with the button.
#[test]
fn a_leader_is_taken_off_a_text_by_a_click_on_it() {
    let mut e = editor();
    let v = AnnoView::Plan(e.level);
    let mut n = TextNote::new((0.0, 0.0), "Note");
    let (a, b) = ((-20.0, 20.0), (20.0, 20.0));
    n.leaders = vec![Leader { to: a, elbow: None }, Leader { to: b, elbow: None }];
    let shape = AnnoShape::Text(n);
    e.run_op(OpFn(Arc::new(move |m| m.add_anno(v, &shape, None, None).map(|_| ())))).unwrap();
    let id = plan(&e)[0].id;
    let tips = |e: &Editor| match e.model.anno(id).unwrap().shape {
        AnnoShape::Text(n) => n.leaders.iter().map(|l| l.to).collect::<Vec<_>>(),
        s => panic!("{s:?}"),
    };
    apply(&mut e, v, Some(Act::DropLeader(id)));
    clicks(&mut e, &[(0.0, 40.0)]);
    assert_eq!(tips(&e), [a, b]);
    assert_eq!(e.status, Some(cat().t("annot_text.hint.drop_leader")));
    clicks(&mut e, &[a]);
    assert_eq!(tips(&e), [b]);
    assert_eq!(e.wall_mode(), Mode::Select);
    apply(&mut e, v, Some(Act::DropLeader(id)));
    assert!(tips(&e).is_empty());
    e.undo();
    assert_eq!(tips(&e), [b], "one undo step");
}

#[test]
fn detail_line_finishes_on_enter_or_close_as_one_step() {
    let mut e = editor();
    arm(&mut e, Kind::DetailLine, Lang::En);
    clicks(&mut e, &[(0.0, 0.0)]);
    e.handle(Event::Key(Key::Enter));
    assert!(plan(&e).is_empty(), "one point is not a line");
    clicks(&mut e, &[(4.0, 0.0), (4.0, 4.0)]);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(plan(&e).len(), 1);
    clicks(&mut e, &[(0.0, 8.0), (4.0, 8.0), (4.0, 12.0)]);
    e.handle(Event::Key(Key::Close));
    let all = plan(&e);
    assert_eq!(all.len(), 2);
    assert!(matches!(all[1].shape, AnnoShape::Line { closed: true, .. }));
    e.undo();
    assert_eq!(plan(&e).len(), 1);
}

#[test]
fn backspace_and_undo_take_back_draft_points_only() {
    let mut e = editor();
    let first = with_line(&mut e);
    arm(&mut e, Kind::Region, Lang::En);
    clicks(&mut e, &[(0.0, 2.0), (4.0, 2.0), (4.0, 6.0)]);
    e.handle(Event::Key(Key::Backspace));
    assert_eq!(with(|s| s.draft.as_ref().unwrap().pts.len()), 2);
    e.undo();
    assert_eq!(with(|s| s.draft.as_ref().unwrap().pts.len()), 0);
    assert_eq!(plan(&e)[0].id, first, "the placed line stays");
}

#[test]
fn region_takes_fill_options_and_a_second_contour() {
    let mut e = editor();
    with(|s| s.opts.fill = 0);
    arm(&mut e, Kind::Region, Lang::En);
    clicks(
        &mut e,
        &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
    );
    let v = AnnoView::Plan(e.level);
    apply(&mut e, v, Some(Act::NextRing));
    clicks(&mut e, &[(2.0, 2.0), (4.0, 2.0), (4.0, 4.0)]);
    e.handle(Event::Key(Key::Enter));
    let all = plan(&e);
    assert_eq!(all.len(), 1);
    match &all[0].shape {
        AnnoShape::Region { rings, fill, .. } => {
            assert_eq!(rings.len(), 2);
            assert!(matches!(fill, RegionFill::Solid { .. }));
        }
        s => panic!("{s:?}"),
    }
    e.undo();
    assert!(plan(&e).is_empty());
}

#[test]
fn region_fill_does_not_catch_clicks_but_its_outline_does() {
    let mut e = editor();
    arm(&mut e, Kind::Region, Lang::En);
    clicks(
        &mut e,
        &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
    );
    e.handle(Event::Key(Key::Enter));
    e.set_mode(Mode::Select);
    let v = AnnoView::Plan(e.level);
    assert_eq!(hit(&e, v, v2(5.0, 5.0), 0.1), None);
    assert_eq!(hit(&e, v, v2(5.0, 0.0), 0.1), Some(plan(&e)[0].id));
}

#[test]
fn spots_cloud_and_details_place_with_their_click_counts() {
    let mut e = editor();
    arm(&mut e, Kind::SpotElev, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    assert!(plan(&e).is_empty());
    clicks(&mut e, &[(2.0, 2.0)]);
    assert_eq!(plan(&e).len(), 1);
    arm(&mut e, Kind::SpotCoord, Lang::En);
    clicks(&mut e, &[(3.0, 3.0), (4.0, 4.0)]);
    assert!(matches!(
        plan(&e)[1].shape,
        AnnoShape::Spot {
            kind: SpotKind::Coordinate,
            ..
        }
    ));
    // a cloud names a revision of the project's list: none issued yet, it is refused in words
    arm(&mut e, Kind::Cloud, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(plan(&e).len(), 2);
    assert!(e.status.as_deref().is_some_and(|s| s.contains("no revisions yet")), "{:?}", e.status);
    e.run_op(OpFn(Arc::new(|m| {
        let s = m.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan"))?;
        let r = |k: &str| ddc_model::Revision { mark: k.into(), ..Default::default() };
        m.set_revisions(s, &[r("A"), r("B")])
    })))
    .unwrap();
    arm(&mut e, Kind::Cloud, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(plan(&e).len(), 3);
    assert!(
        plan(&e).iter().any(|a| matches!(&a.shape, AnnoShape::Cloud { mark, .. } if mark == "B")),
        "no revision picked: the latest of the list"
    );
    let defs = e.model.detail_defs().unwrap();
    let fixed = defs.iter().find(|d| d.fit == DetailFit::Fixed).unwrap().id;
    let long = defs.iter().find(|d| d.fit != DetailFit::Fixed).unwrap().id;
    with(|s| s.opts.def = Some(fixed));
    arm(&mut e, Kind::Detail, Lang::En);
    clicks(&mut e, &[(6.0, 6.0)]);
    assert_eq!(plan(&e).len(), 4);
    with(|s| s.opts.def = Some(long));
    clicks(&mut e, &[(0.0, 8.0)]);
    assert_eq!(plan(&e).len(), 4);
    clicks(&mut e, &[(3.0, 8.0)]);
    // the list is in drawing order (details first): the long one is the second detail
    let details: Vec<Anno> = plan(&e)
        .into_iter()
        .filter(|a| matches!(a.shape, AnnoShape::Detail { .. }))
        .collect();
    assert_eq!(details.len(), 2);
    match &details[1].shape {
        AnnoShape::Detail { length, .. } => assert!(length.is_some()),
        s => panic!("{s:?}"),
    }
    e.undo();
    assert_eq!(plan(&e).len(), 4);
}

#[test]
fn line_is_selected_dragged_by_grip_and_body_then_deleted() {
    let mut e = editor();
    let id = with_line(&mut e);
    let pts = |e: &Editor| match e.model.anno(id).unwrap().shape {
        AnnoShape::Line { pts, .. } => pts,
        s => panic!("{s:?}"),
    };
    clicks(&mut e, &[(2.0, 0.0)]);
    assert_eq!(single(&e), Some(id));
    let (a, b) = (pts(&e)[0], pts(&e)[1]);
    e.handle(Event::Press(v2(b.0, b.1)));
    e.handle(Event::Move(v2(5.0, 1.0)));
    assert!(dragging());
    e.handle(Event::Release(v2(5.0, 1.0)));
    assert!(!dragging());
    assert_eq!(pts(&e), vec![a, (5.0, 1.0)]);
    e.undo();
    assert_eq!(pts(&e), vec![a, b]);

    e.handle(Event::Press(v2(2.0, 0.0)));
    e.handle(Event::Release(v2(2.0, 3.0)));
    assert_eq!(pts(&e), vec![(a.0, a.1 + 3.0), (b.0, b.1 + 3.0)]);

    e.selection = vec![Sel::Anno(id)];
    assert!(delete_selected(&mut e));
    assert!(plan(&e).is_empty());
    e.undo();
    assert_eq!(plan(&e).len(), 1);
}

#[test]
fn dragging_text_leaves_leader_tips_in_place() {
    let mut e = editor();
    arm(&mut e, Kind::Leader, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (3.0, 3.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Note".into());
    commit_edit(&mut e);
    e.set_mode(Mode::Select);
    let a = plan(&e)[0].clone();
    let AnnoShape::Text(before) = a.shape.clone() else {
        panic!()
    };
    e.handle(Event::Press(v2(before.pos.0, before.pos.1)));
    e.handle(Event::Release(v2(before.pos.0 + 2.0, before.pos.1)));
    let AnnoShape::Text(after) = e.model.anno(a.id).unwrap().shape else {
        panic!()
    };
    assert_eq!(after.pos.0, before.pos.0 + 2.0);
    assert_eq!(after.leaders[0].to, before.leaders[0].to);
}

#[test]
fn model_selection_takes_over_and_delete_is_not_ours() {
    let mut e = editor();
    let id = with_line(&mut e);
    clicks(&mut e, &[(2.0, 0.0)]);
    e.selection = vec![Sel::Wall(1)];
    assert!(!delete_selected(&mut e));
    assert_eq!(e.model.anno(id).unwrap().id, id);
    assert_eq!(single(&e), None);
}

#[test]
fn annotation_and_wall_go_in_one_delete() {
    let mut e = editor();
    let id = with_line(&mut e);
    crate::modify_tools::tests::walls(&mut e, &[((0.0, 5.0), (4.0, 5.0))]);
    let wall = e.walls[0].id;
    e.selection = vec![Sel::Anno(id), Sel::Wall(wall)];
    let steps = e.undo_len();
    e.delete_selection();
    assert!(plan(&e).is_empty());
    assert!(e.walls.is_empty());
    assert_eq!(e.undo_len(), steps + 1);
    e.undo();
    assert_eq!(plan(&e).len(), 1);
    assert_eq!(e.walls.len(), 1);
}

#[test]
fn delete_and_enter_never_touch_an_annotation_of_another_view() {
    let mut e = editor();
    let id = with_line(&mut e);
    let other = e.model.add_level("L2", 3.0).unwrap();
    let home = e.level;
    e.level = other;
    e.selection = vec![Sel::Anno(id)];
    assert!(!delete_selected(&mut e));
    assert!(e.model.anno(id).is_ok());
    assert!(e.selection.is_empty());

    e.selection = vec![Sel::Anno(id)];
    e.handle(Event::Key(Key::Enter));
    assert!(with(|s| s.edit.is_none()));

    // plan L1, but the screen shows 3D or a sheet
    e.level = home;
    e.selection = vec![Sel::Anno(id)];
    sync_view(&mut e, true, None);
    assert!(!delete_selected(&mut e));
    assert!(e.model.anno(id).is_ok());
    sync_view(&mut e, false, None);
    e.selection = vec![Sel::Anno(id)];
    assert!(delete_selected(&mut e));
    assert!(e.model.anno(id).is_err());
}

#[test]
fn switching_tool_or_view_commits_typed_text() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Typed".into());
    e.set_mode(Mode::Select);
    assert_eq!(plan(&e).len(), 1);

    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(5.0, 5.0)]);
    with(|s| s.edit.as_mut().unwrap().buf = "Second".into());
    sync_view(&mut e, true, None);
    assert_eq!(plan(&e).len(), 2);
    assert!(with(|s| s.edit.is_none()));
}

fn line_pts(e: &Editor, id: i64) -> Vec<P> {
    match e.model.anno(id).unwrap().shape {
        AnnoShape::Line { pts, .. } => pts,
        s => panic!("{s:?}"),
    }
}

#[test]
fn modify_tools_move_and_copy_annotations_as_one_undo_step() {
    use crate::modify_tools::{ModTool, Op};
    let mut e = editor();
    let id = with_line(&mut e);
    e.selection = vec![Sel::Anno(id)];
    let was = line_pts(&e, id);

    let mut t = ModTool::new(Op::Move, &plan_targets(&e));
    t.click(&mut e, v2(0.0, 0.0));
    t.click(&mut e, v2(0.0, 2.0));
    let moved: Vec<P> = was.iter().map(|p| (p.0, p.1 + 2.0)).collect();
    assert_eq!(line_pts(&e, id), moved);
    assert_eq!(e.selection, vec![Sel::Anno(id)]);
    e.undo();
    assert_eq!(line_pts(&e, id), was);

    let mut t = ModTool::new(Op::Copy, &plan_targets(&e));
    t.click(&mut e, v2(0.0, 0.0));
    t.click(&mut e, v2(0.0, 2.0));
    assert_eq!(plan(&e).len(), 2);
    e.undo();
    assert_eq!(plan(&e).len(), 1);
}

#[test]
fn tool_steps_cover_rotate_mirror_and_arrays() {
    let mut e = editor();
    let id = with_line(&mut e);
    let sel = [Sel::Anno(id)];
    let run = |e: &mut Editor, xfs: Vec<AnnoXf>, copy: bool| {
        let step = tool_step(&sel, xfs, copy).unwrap();
        step(&mut e.model).unwrap();
    };
    let rot = AnnoXf::Rotate {
        o: (0.0, 0.0),
        a: std::f64::consts::FRAC_PI_2,
    };
    let q = line_pts(&e, id)[1];
    run(&mut e, vec![rot], false);
    let p = line_pts(&e, id);
    assert!(
        (p[1].0 + q.1).abs() < 1e-9 && (p[1].1 - q.0).abs() < 1e-9,
        "{p:?}"
    );
    let mir = AnnoXf::Mirror {
        a: (0.0, 0.0),
        b: (1.0, 0.0),
    };
    run(&mut e, vec![mir], false);
    assert!((line_pts(&e, id)[1].1 + q.0).abs() < 1e-9);
    run(&mut e, linear_xfs(v2(3.0, 0.0), 3, false), true);
    assert_eq!(plan(&e).len(), 3);
    assert!(tool_step(&[Sel::Wall(1)], vec![rot], false).is_none());

    assert_eq!(
        linear_xfs(v2(4.0, 0.0), 3, true),
        vec![AnnoXf::Move((2.0, 0.0)), AnnoXf::Move((4.0, 0.0))]
    );
    let full = radial_xfs(v2(0.0, 0.0), std::f64::consts::TAU, 4);
    assert_eq!(full.len(), 3);
    assert!(
        matches!(full[0], AnnoXf::Rotate { a, .. } if (a - std::f64::consts::FRAC_PI_2).abs() < 1e-9)
    );
}

#[test]
fn selection_box_and_candidates_see_annotations() {
    use crate::selection::{candidates, in_box, BoxMode};
    let mut e = editor();
    let id = with_line(&mut e);
    let c = candidates(&e, v2(2.0, 0.0), 0.1, |_| true);
    assert_eq!(c.first(), Some(&vec![Sel::Anno(id)]));
    let got = in_box(&e, v2(-1.0, -1.0), v2(5.0, 1.0), BoxMode::Window, |_| true);
    assert!(got.contains(&Sel::Anno(id)));
    let got = in_box(&e, v2(1.0, -1.0), v2(2.0, 1.0), BoxMode::Window, |_| true);
    assert!(!got.contains(&Sel::Anno(id)));
    let got = in_box(&e, v2(1.0, -1.0), v2(2.0, 1.0), BoxMode::Crossing, |_| true);
    assert!(got.contains(&Sel::Anno(id)));
}

#[test]
fn undo_of_placement_drops_the_selection() {
    let mut e = editor();
    let id = with_line(&mut e);
    e.selection = vec![Sel::Anno(id)];
    e.undo();
    assert!(e.selection.is_empty());
}

#[test]
fn unselected_annotation_over_a_wall_leaves_the_press_to_the_wall() {
    let mut e = editor();
    let wt = e
        .model
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "Brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let lv = e.level;
    e.model
        .add_walls(&[WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        }])
        .unwrap();
    e.reload().unwrap();
    let id = with_line(&mut e);
    let view = AnnoView::Plan(lv);
    assert!(press_target(&e, view, v2(2.0, 0.0), 0.1, true).is_none());
    e.selection = vec![Sel::Anno(id)];
    assert!(press_target(&e, view, v2(2.0, 0.0), 0.1, true).is_some());
}

#[test]
fn even_odd_cells_leave_the_hole_empty() {
    let area = |c: &[P; 4]| {
        (0..4)
            .map(|i| {
                let (a, b) = (c[i], c[(i + 1) % 4]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum::<f64>()
            .abs()
            / 2.0
    };
    let outer = vec![(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
    let hole = vec![(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)];
    let cells = even_odd_cells(&[outer, hole]);
    let sum: f64 = cells.iter().map(area).sum();
    assert!((sum - 12.0).abs() < 1e-9, "{sum}");
}

#[test]
fn font_size_is_quantized_and_capped() {
    assert!((font_step(16.0) - 16.0).abs() < 1e-3);
    assert_eq!(font_step(16.2), font_step(16.3));
    assert_eq!(font_step(5000.0), TEXT_MAX_PX);
}

#[test]
fn view_scale_is_one_undo_step() {
    let mut e = editor();
    let v = AnnoView::Plan(e.level);
    let before = e.model.anno_scale(v).unwrap();
    apply(&mut e, v, Some(Act::Scale(50.0)));
    assert_eq!(items(&e, v).scale, 50.0);
    e.undo();
    assert_eq!(items(&e, v).scale, before);
}

#[test]
fn dim_chain_click_dimensions_the_wall_as_one_step() {
    let mut e = editor();
    let lv = e.level;
    let wt = e
        .model
        .add_wall_type(
            "W",
            &[LayerSpec {
                material: "Brick".into(),
                thickness: 0.2,
            }],
        )
        .unwrap();
    let ids = e
        .model
        .add_walls(&[WallSpec {
            a: (0.0, 0.0),
            b: (6.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: wt,
            offset0: Some(0.0),
        }])
        .unwrap();
    e.reload().unwrap();
    assert!(!ids.is_empty());
    arm(&mut e, Kind::DimChain, Lang::En);
    clicks(&mut e, &[(3.0, 0.0)]);
    assert!(!e.model.dims(lv).unwrap().is_empty());
    e.undo();
    assert!(e.model.dims(lv).unwrap().is_empty());
}

#[test]
fn hint_strings_exist_in_both_languages() {
    for lang in [Lang::Ru, Lang::En] {
        let c = Catalog::new(lang);
        for k in [
            Kind::Text,
            Kind::Leader,
            Kind::DetailLine,
            Kind::Region,
            Kind::Detail,
            Kind::SpotElev,
            Kind::SpotCoord,
            Kind::Cloud,
            Kind::DimChain,
            Kind::AddLeader,
            Kind::DropLeader,
        ] {
            let key = format!("annot_text.hint.{}", k.key());
            assert_ne!(c.t(&key), key);
            assert_ne!(c.t(k.cmd()), k.cmd());
        }
    }
}

#[test]
fn detail_line_in_drafting_not_in_plan() {
    let mut e = editor();
    e.run_op(OpFn(Arc::new(|m| m.add_drafting("Detail", 10.0).map(|_| ()))))
        .unwrap();
    let d = e.model.draftings().unwrap()[0].id;
    let view = AnnoView::Drafting(d);
    let vw = Vw {
        view,
        snap: false,
        r: 0.05,
    };
    sync_drafting(&mut e, d);
    arm(&mut e, Kind::DetailLine, Lang::En);
    for p in [(0.0, 0.0), (2.0, 0.0)] {
        dispatch(&mut e, Event::Click(v2(p.0, p.1)), vw);
    }
    dispatch(&mut e, Event::Key(Key::Enter), vw);
    e.set_mode(Mode::Select);
    let drawn = e.model.annos(view).unwrap();
    assert_eq!(drawn.len(), 1);
    assert!(matches!(drawn[0].shape, AnnoShape::Line { .. }));
    let id = drawn[0].id;
    // the plan neither lists nor hits it
    assert!(plan(&e).is_empty());
    assert!(hits(&e, v2(1.0, 0.0), 0.1).is_empty());
    assert!(!plan_ids(&e).contains(&id));
    // Delete on the drafting tab removes it as one undo step
    e.selection = vec![Sel::Anno(id)];
    assert!(delete_selected(&mut e));
    assert!(e.model.annos(view).unwrap().is_empty());
    e.undo();
    assert_eq!(e.model.annos(view).unwrap().len(), 1);
    // with the plan on screen it is out of reach of Delete
    sync_view(&mut e, false, None);
    e.selection = vec![Sel::Anno(id)];
    assert!(!delete_selected(&mut e));
    assert_eq!(e.model.annos(view).unwrap().len(), 1);
    // placing the line was one step
    e.undo();
    assert!(e.model.annos(view).unwrap().is_empty());
    assert!(e.model.drafting(d).is_ok());
}

#[test]
fn straight_line_outline_is_its_segment_and_its_middle_selects_it() {
    let mut e = editor();
    let id = with_line(&mut e);
    let o = outlines(&e, id);
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].len(), 2, "{o:?}");
    let mid = (o[0][0] + o[0][1]) * 0.5;
    e.selection.clear();
    e.handle(Event::Click(mid));
    assert_eq!(e.selection, vec![Sel::Anno(id)]);
}

#[test]
fn generic_move_rotate_copy_of_an_annotation_are_one_undo_each() {
    let mut e = editor();
    let id = with_line(&mut e);
    let before = e.model.anno(id).unwrap().shape;
    let g0 = before.grips();
    let t = ddc_model::Target::Anno(id);
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;

    e.run_op(OpFn(Arc::new(move |m: &mut Model| m.move_elements(&[t], (1.0, 2.0)))))
        .unwrap();
    let g = e.model.anno(id).unwrap().shape.grips();
    assert!(close(g[0], (g0[0].0 + 1.0, g0[0].1 + 2.0)), "{g:?}");
    e.undo();
    assert_eq!(e.model.anno(id).unwrap().shape, before);

    e.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.rotate_elements(&[t], (0.0, 0.0), std::f64::consts::PI, false).map(|_| ())
    })))
    .unwrap();
    let g = e.model.anno(id).unwrap().shape.grips();
    assert!(close(g[1], (-g0[1].0, -g0[1].1)), "{g:?}");
    e.undo();
    assert_eq!(e.model.anno(id).unwrap().shape, before);

    e.run_op(OpFn(Arc::new(move |m: &mut Model| {
        m.copy_elements(&[t], &[(0.0, 5.0)]).map(|_| ())
    })))
    .unwrap();
    assert_eq!(plan(&e).len(), 2);
    e.undo();
    assert_eq!(plan(&e).len(), 1);
    assert_eq!(e.model.anno(id).unwrap().shape, before);
}

/// A plan line and a drafting-view line; the drafting view is on screen.
fn plan_and_drafting(e: &mut Editor) -> (i64, i64, i64) {
    let pid = with_line(e);
    e.run_op(OpFn(Arc::new(|m| m.add_drafting("Detail", 10.0).map(|_| ()))))
        .unwrap();
    let d = e.model.draftings().unwrap()[0].id;
    let view = AnnoView::Drafting(d);
    let vw = Vw {
        view,
        snap: false,
        r: 0.05,
    };
    sync_drafting(e, d);
    arm(e, Kind::DetailLine, Lang::En);
    for p in [(0.0, 0.0), (4.0, 0.0)] {
        dispatch(e, Event::Click(v2(p.0, p.1)), vw);
    }
    dispatch(e, Event::Key(Key::Enter), vw);
    e.set_mode(Mode::Select);
    let did = e.model.annos(view).unwrap()[0].id;
    (pid, did, d)
}

#[test]
fn drafting_tools_target_only_the_drafting_view_items() {
    let mut e = editor();
    let (pid, did, _) = plan_and_drafting(&mut e);
    e.selection = vec![Sel::Anno(pid), Sel::Anno(did), Sel::Wall(1)];
    assert_eq!(plan_targets(&e), vec![Sel::Anno(did)]);
    assert_eq!(outlines(&e, did).len(), 1);
    assert!(outlines(&e, pid).is_empty());
    sync_view(&mut e, false, None);
    assert_eq!(
        plan_targets(&e),
        vec![Sel::Anno(pid), Sel::Wall(1)],
        "plan on screen: the plan items"
    );
}

#[test]
fn drafting_move_rotate_copy_change_only_that_view_one_undo_each() {
    use crate::modify_tools::{ModTool, Op};
    let mut e = editor();
    let (pid, did, d) = plan_and_drafting(&mut e);
    let view = AnnoView::Drafting(d);
    e.selection = vec![Sel::Anno(did)];
    let plan_was = line_pts(&e, pid);
    let was = line_pts(&e, did);
    let tool = |e: &Editor, op| {
        let mut t = ModTool::new(op, &plan_targets(e));
        t.free = true;
        t
    };

    // move
    let steps = e.undo_len();
    let mut t = tool(&e, Op::Move);
    t.click_snapped(&mut e, v2(0.0, 0.0));
    t.click_snapped(&mut e, v2(0.0, 2.0));
    assert_eq!(e.undo_len(), steps + 1);
    let moved: Vec<P> = was.iter().map(|p| (p.0, p.1 + 2.0)).collect();
    assert_eq!(line_pts(&e, did), moved);
    assert_eq!(line_pts(&e, pid), plan_was, "the plan is untouched");
    e.undo();
    assert_eq!(e.undo_len(), steps);
    assert_eq!(line_pts(&e, did), was);

    // rotate a quarter turn about the origin
    let mut t = tool(&e, Op::Rotate);
    t.click_snapped(&mut e, v2(0.0, 0.0));
    t.click_snapped(&mut e, v2(1.0, 0.0));
    t.click_snapped(&mut e, v2(0.0, 1.0));
    assert_eq!(e.undo_len(), steps + 1);
    let p = line_pts(&e, did);
    assert!((p[1].0).abs() < 1e-9 && (p[1].1 - 4.0).abs() < 1e-9, "{p:?}");
    assert_eq!(line_pts(&e, pid), plan_was);
    e.undo();
    assert_eq!(line_pts(&e, did), was);

    // copy: the copy stays in the drafting view
    let mut t = tool(&e, Op::Copy);
    t.click_snapped(&mut e, v2(0.0, 0.0));
    t.click_snapped(&mut e, v2(0.0, 3.0));
    assert_eq!(e.model.annos(view).unwrap().len(), 2);
    assert_eq!(plan(&e).len(), 1, "no copy lands on the plan");
    assert_eq!(line_pts(&e, pid), plan_was);
    e.undo();
    assert_eq!(e.model.annos(view).unwrap().len(), 1);
    assert_eq!(e.undo_len(), steps);
}

#[test]
fn drafting_lane_start_takes_drafting_items_without_plan_snaps() {
    use crate::modify_tools::{Lane, Op};
    let mut e = editor();
    let (_, did, _) = plan_and_drafting(&mut e);
    e.selection = vec![Sel::Anno(did)];
    let mut lane = Lane::default();
    lane.start(Op::Move, &mut e);
    let t = crate::interact::sessions::modify::tool(&e).expect("tool started");
    assert_eq!(t.targets, vec![Sel::Anno(did)]);
    assert!(t.free);
}

#[test]
fn plan_tool_targets_are_not_in_the_drafting_tool_view() {
    // a tool started on the plan keeps plan targets: the drafting tab must not edit them unseen
    let mut e = editor();
    let (pid, did, d) = plan_and_drafting(&mut e);
    assert!(in_tool_view(&e, Sel::Anno(did)));
    assert!(!in_tool_view(&e, Sel::Anno(pid)));
    assert!(!in_tool_view(&e, Sel::Wall(1)));
    sync_view(&mut e, false, None);
    assert!(in_tool_view(&e, Sel::Anno(pid)) && in_tool_view(&e, Sel::Wall(1)));
    assert!(!in_tool_view(&e, Sel::Anno(did)));
    sync_drafting(&mut e, d);
    assert!(in_tool_view(&e, Sel::Anno(did)));
}

#[test]
fn detail_line_takes_typed_lengths_like_the_wall_tool() {
    let mut e = editor();
    arm(&mut e, Kind::DetailLine, Lang::En);
    clicks(&mut e, &[(0.0, 0.0)]);
    e.handle(Event::Move(v2(1.0, 0.0)));
    let typed = |e: &mut Editor, s: &str| {
        for c in s.chars() {
            e.handle(Event::Char(c));
        }
        e.handle(Event::Key(Key::Enter));
    };
    typed(&mut e, "3000");
    typed(&mut e, "2000<90");
    e.handle(Event::Key(Key::Enter));
    let all = plan(&e);
    assert_eq!(all.len(), 1, "typed points finish into one line");
    let AnnoShape::Line { pts, .. } = &all[0].shape else { panic!("{:?}", all[0].shape) };
    assert_eq!(pts.len(), 3);
    assert!((pts[1].0 - 3.0).abs() < 1e-6 && pts[1].1.abs() < 1e-6, "{pts:?}");
    assert!((pts[2].0 - 3.0).abs() < 1e-6 && (pts[2].1 - 2.0).abs() < 1e-6, "{pts:?}");
    assert!(e.wall_draft().input.is_empty());
}

#[test]
fn select_all_takes_the_annotations_of_the_view_on_screen() {
    let mut e = editor();
    let (pid, did, _) = plan_and_drafting(&mut e);
    let notes = |a: &crate::shell::EditorApp| -> Vec<i64> {
        a.ed.selection.iter().filter_map(|s| match s { Sel::Anno(i) => Some(*i), _ => None }).collect()
    };
    let view = e.model.draftings().unwrap()[0].id;
    let mut a = crate::shell::EditorApp::new(e, None, "test".into());
    sync_view(&mut a.ed, false, None);
    assert!(a.run("edit.select_all"));
    assert_eq!(notes(&a), vec![pid], "the plan");
    sync_drafting(&mut a.ed, view);
    assert!(a.run("edit.select_all"));
    assert_eq!(a.ed.selection, vec![Sel::Anno(did)], "the drafting view alone");
    sync_view(&mut a.ed, false, Some(1));
    assert!(a.run("edit.select_all"));
    assert!(notes(&a).is_empty(), "no plan text in a section");
    sync_view(&mut a.ed, true, None);
    a.view3d = true;
    assert!(a.run("edit.select_all"));
    assert!(notes(&a).is_empty(), "none in 3D");
    a.view3d = false;
    sync_view(&mut a.ed, false, None);
    let other = a.ed.model.add_level("Upper", 9.0).unwrap();
    a.ed.reload().unwrap();
    a.ed.set_level(other);
    assert!(a.run("edit.select_all"));
    assert!(notes(&a).is_empty(), "another level's text is not taken");
}

#[test]
#[ignore = "release figure: --release --ignored --nocapture"]
fn select_all_time_with_5000_annotations() {
    let mut e = editor();
    let id = with_line(&mut e);
    let view = AnnoView::Plan(e.level);
    let shape = items(&e, view).list.iter().find(|i| i.anno.id == id).unwrap().anno.shape.clone();
    for _ in 1..5000 {
        e.model.add_anno(view, &shape, None, None).unwrap();
    }
    e.reload().unwrap();
    let mut a = crate::shell::EditorApp::new(e, None, "test".into());
    sync_view(&mut a.ed, false, None);
    let _ = items(&a.ed, view);
    let start = std::time::Instant::now();
    assert!(a.run("edit.select_all"));
    println!("select all of 5000: {:?}", start.elapsed());
    assert_eq!(a.ed.selection.len(), 5000);
}

#[test]
fn select_all_on_a_section_leaves_the_hidden_plan_alone() {
    let mut e = editor();
    let spec = ddc_model::RoomSpec { level: e.level, name: "Study".into(), number: "7".into(), point: (2.0, 2.0), height: 3.0 };
    e.model.add_room(&spec).unwrap();
    e.reload().unwrap();
    let mut a = crate::shell::EditorApp::new(e, None, "test".into());
    let count = |a: &crate::shell::EditorApp| a.ed.model.sql().query_row("SELECT count(*) FROM room", [], |r| r.get::<_, i64>(0)).unwrap();
    // a section, then a sheet: the plan is behind both
    for (other, section) in [(false, Some(1)), (true, None)] {
        sync_view(&mut a.ed, other, section);
        a.run("edit.select_all");
        assert!(a.ed.selection.is_empty(), "{:?}", a.ed.selection);
        a.run("mod.delete");
        a.ed.delete_selection();
        assert_eq!(count(&a), 1);
    }
}

#[test]
fn select_all_on_a_section_takes_what_it_draws() {
    let mut e = editor();
    // the first wall crosses the cut, the second lies behind it
    crate::modify_tools::tests::walls(&mut e, &[((0.0, 2.0), (6.0, 2.0)), ((40.0, 0.0), (40.0, 4.0))]);
    let (cut, behind) = (e.walls[0].id, e.walls[1].id);
    let spec = ddc_model::SectionSpec { kind: ddc_model::ViewKind::Section, name: "1-1".into(), a: (3.0, -1.0), b: (3.0, 5.0), depth: 10.0, far_clip: true, steps: vec![] };
    let sec = e.model.add_view_def(&spec).unwrap();
    e.reload().unwrap();
    let mut a = crate::shell::EditorApp::new(e, None, "test".into());
    a.section = Some(sec);
    sync_view(&mut a.ed, false, Some(sec));
    assert!(a.run("edit.select_all"));
    assert!(a.ed.selection.contains(&Sel::Wall(cut)), "{:?}", a.ed.selection);
    assert!(!a.ed.selection.contains(&Sel::Wall(behind)), "beyond the view depth: {:?}", a.ed.selection);
}

#[test]
fn deleting_a_room_with_an_annotation_takes_both_in_one_step() {
    let mut e = editor();
    let id = with_line(&mut e);
    let spec = ddc_model::RoomSpec { level: e.level, name: "Study".into(), number: "7".into(), point: (2.0, 2.0), height: 3.0 };
    let room = e.model.add_room(&spec).unwrap();
    e.reload().unwrap();
    e.selection = vec![Sel::Room(room), Sel::Anno(id)];
    assert!(crate::elem::delete_selection(&mut e));
    assert!(plan(&e).is_empty(), "the annotation goes too");
    assert!(e.selection.is_empty(), "{:?}", e.selection);
    let kind: String = e.model.sql().query_row("SELECT kind FROM op ORDER BY seq DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(kind, "elem_delete");
    assert!(e.status.as_deref().unwrap_or("").contains('2'), "both are counted: {:?}", e.status);
    e.undo();
    assert_eq!(plan(&e).len(), 1, "one undo brings both back");
    assert_eq!(e.model.sql().query_row("SELECT count(*) FROM room", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
#[ignore = "release figure: --release --ignored --nocapture"]
fn delete_time_with_a_room_and_5000_annotations() {
    let mut e = editor();
    let id = with_line(&mut e);
    let view = AnnoView::Plan(e.level);
    let shape = items(&e, view).list.iter().find(|i| i.anno.id == id).unwrap().anno.shape.clone();
    let mut all = vec![Sel::Anno(id)];
    for _ in 1..5000 {
        all.push(Sel::Anno(e.model.add_anno(view, &shape, None, None).unwrap()));
    }
    let spec = ddc_model::RoomSpec { level: e.level, name: "Study".into(), number: "7".into(), point: (2.0, 2.0), height: 3.0 };
    all.push(Sel::Room(e.model.add_room(&spec).unwrap()));
    e.reload().unwrap();
    sync_view(&mut e, false, None);
    e.selection = all;
    let start = std::time::Instant::now();
    assert!(crate::elem::delete_selection(&mut e));
    println!("delete of a room and 5000: {:?}", start.elapsed());
}

/// Nothing drawn is lost to a refusal: the outline waits until the project has a revision.
#[test]
fn a_refused_cloud_keeps_its_outline() {
    let mut e = editor();
    arm(&mut e, Kind::Cloud, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
    e.handle(Event::Key(Key::Enter));
    assert!(plan(&e).is_empty());
    assert_eq!(with(|s| s.draft.as_ref().map(|d| d.pts.len())), Some(3));
    e.run_op(OpFn(Arc::new(|m| {
        let s = m.add_sheet(&ddc_model::SheetDef::new("A-101", "Plan"))?;
        m.set_revisions(s, &[ddc_model::Revision { mark: "A".into(), ..Default::default() }])
    })))
    .unwrap();
    e.handle(Event::Key(Key::Enter));
    assert_eq!(plan(&e).len(), 1);
    assert_eq!(with(|s| s.draft.as_ref().map(|d| d.pts.len())), Some(0));
}

#[test]
fn enter_on_too_few_points_says_what_is_missing() {
    let mut e = editor();
    for (kind, pts) in [(Kind::DetailLine, 1), (Kind::Region, 2), (Kind::Cloud, 2)] {
        arm(&mut e, kind, Lang::En);
        clicks(&mut e, &[(0.0, 0.0), (5.0, 0.0)][..pts]);
        e.status = None;
        e.handle(Event::Key(Key::Enter));
        assert_eq!(e.status, Some(cat().t(&format!("annot_text.hint.{}", kind.key()))));
        assert_eq!(with(|s| s.draft.as_ref().map(|d| d.pts.len())), Some(pts), "the points stay");
    }
}

/// A text the model does not take stays in its box; another view neither drops nor retries it.
#[test]
fn a_refused_text_stays_in_its_box() {
    let mut e = editor();
    arm(&mut e, Kind::Text, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    test_buffer("Long note");
    with(|s| s.edit.as_mut().unwrap().note.rot_deg = f64::NAN);
    commit_typed(&mut e);
    assert!(plan(&e).is_empty());
    assert_eq!(with(|s| s.edit.as_ref().map(|t| (t.buf.clone(), t.refused))), Some(("Long note".into(), true)));
    assert!(e.status.is_some());
    with(|s| s.edit.as_mut().unwrap().note.rot_deg = 0.0);
    commit_typed(&mut e);
    assert_eq!(plan(&e).len(), 1);
}

/// A refused text of another view, a deleted one too, takes no click and no Esc here; back in
/// its view it is still there.
#[test]
fn a_refused_text_of_another_view_leaves_the_clicks_alone() {
    let mut e = editor();
    let view = AnnoView::Drafting(77);
    let note = TextNote::new((1.0, 1.0), "");
    begin_edit(None, view, note, None, None);
    test_buffer("Long note");
    commit_typed(&mut e);
    assert!(with(|s| s.edit.as_ref().is_some_and(|t| t.refused)), "the view does not exist");
    arm(&mut e, Kind::DetailLine, Lang::En);
    clicks(&mut e, &[(0.0, 0.0), (4.0, 0.0)]);
    e.handle(Event::Key(Key::Enter));
    assert_eq!(plan(&e).len(), 1, "the clicks draw the line");
    e.handle(Event::Key(Key::Escape));
    assert!(!busy(), "Esc ends the tool");
    settle_edit(view);
    assert_eq!(with(|s| s.edit.as_ref().map(|t| t.buf.clone())), Some("Long note".into()));
    with(|s| *s = State::default());
}

/// One frame of a drafting view of 100 px a metre.
fn view_frame(ctx: &egui::Context, e: &mut Editor, view: AnnoView, events: Vec<egui::Event>) {
    drawn_frame(ctx, e, view, &[], events);
}

/// [`view_frame`] of a view that draws `prims`.
fn drawn_frame(ctx: &egui::Context, e: &mut Editor, view: AnnoView, prims: &[ddc_model::ViewPrim], events: Vec<egui::Event>) {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1000.0));
    let raw = egui::RawInput { screen_rect: Some(rect), events, ..Default::default() };
    let _ = ctx.run(raw, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let resp = ui.interact(ui.max_rect(), egui::Id::new("view"), egui::Sense::click_and_drag());
            let to_w = |p: Pos2| v2(f64::from(p.x) / 100.0, f64::from(p.y) / 100.0);
            view_input(ui, &resp, e, view, prims, &to_w);
        });
    });
}

fn view_click(ctx: &egui::Context, e: &mut Editor, view: AnnoView, at: (f32, f32)) {
    drawn_click(ctx, e, view, &[], at);
}

fn drawn_click(ctx: &egui::Context, e: &mut Editor, view: AnnoView, prims: &[ddc_model::ViewPrim], at: (f32, f32)) {
    let pos = egui::pos2(at.0 * 100.0, at.1 * 100.0);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for ev in [egui::Event::PointerMoved(pos), button(true), button(false)] {
        drawn_frame(ctx, e, view, prims, vec![ev]);
    }
}

fn view_keys(ctx: &egui::Context, e: &mut Editor, view: AnnoView, typed: &str) {
    for c in typed.chars() {
        view_frame(ctx, e, view, vec![egui::Event::Text(c.to_string())]);
    }
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    view_frame(ctx, e, view, vec![enter]);
}

/// The detail line in a drafting view: a click near the end of a drawn line starts exactly there,
/// and lengths are typed as on the plan.
#[test]
fn a_line_in_a_drafting_view_snaps_and_takes_typed_lengths() {
    let mut e = editor();
    // the view holds a line from (0,0) to (4,0)
    let (_, did, d) = plan_and_drafting(&mut e);
    let view = AnnoView::Drafting(d);
    let ctx = egui::Context::default();
    view_frame(&ctx, &mut e, view, vec![]);
    arm(&mut e, Kind::DetailLine, Lang::En);
    view_click(&ctx, &mut e, view, (4.05, 0.03));
    view_frame(&ctx, &mut e, view, vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0))]);
    view_keys(&ctx, &mut e, view, "2000");
    view_keys(&ctx, &mut e, view, "");
    let new = e.model.annos(view).unwrap().into_iter().find(|a| a.id != did).expect("a second line");
    let AnnoShape::Line { pts, .. } = new.shape else { panic!("{:?}", new.shape) };
    assert_eq!(pts.len(), 2);
    assert!((pts[0].0 - 4.0).abs() < 1e-9 && pts[0].1.abs() < 1e-9, "starts on the end of the line: {pts:?}");
    assert!((pts[1].0 - 4.0).abs() < 1e-6 && (pts[1].1 - 2.0).abs() < 1e-6, "{pts:?}");
}

/// A concrete slab 0.2 thick with its top at +3.500 of an upper level, over (0,0)-(6,4).
fn slab_on_top(e: &mut Editor) -> i64 {
    let lv = e.model.add_level("Upper", 3.0).unwrap();
    let st = e.model.add_slab_type("S", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    e.model.add_slab(&ddc_model::SlabSpec { level: lv, slab_type: st, offset: 0.5, outer, holes: vec![] }).unwrap();
    e.reload().unwrap();
    lv
}

#[test]
fn a_spot_elevation_reads_the_slab_under_its_point() {
    let mut e = editor();
    let lv = slab_on_top(&mut e);
    e.set_level(lv);
    e.tool.no_snap = true;
    arm(&mut e, Kind::SpotElev, Lang::En);
    clicks(&mut e, &[(2.0, 2.0), (3.0, 3.0), (9.0, 9.0), (10.0, 10.0)]);
    let read = |a: &Anno| {
        let AnnoShape::Spot { kind, at, head } = &a.shape else { panic!("{:?}", a.shape) };
        assert_eq!(*kind, SpotKind::Elevation);
        (*at, *head, a.spot.unwrap())
    };
    let all = plan(&e);
    assert_eq!(all.len(), 2);
    let (at, head, v) = read(&all[0]);
    assert_eq!((at, head), ((2.0, 2.0), (3.0, 3.0)));
    assert!((v.z - 3.5).abs() < 1e-9 && !v.free, "the top of the slab: {v:?}");
    let (_, _, v) = read(&all[1]);
    assert!((v.z - 3.0).abs() < 1e-9 && v.free, "beside it the level: {v:?}");
}

/// A click near a drawn line of a section lands on its middle or its end.
#[test]
fn a_spot_in_a_section_stands_on_the_drawn_line() {
    use ddc_model::{LineClass, SectionSpec, ViewKind, ViewPrim};
    let mut e = editor();
    slab_on_top(&mut e);
    let spec = SectionSpec { kind: ViewKind::Section, name: "1-1".into(), a: (0.0, 1.0), b: (6.0, 1.0), depth: 10.0, far_clip: false, steps: vec![] };
    let sec = e.model.add_view_def(&spec).unwrap();
    e.reload().unwrap();
    sync_view(&mut e, false, Some(sec));
    let view = AnnoView::Section(sec);
    let top = [ViewPrim::Edge { table: "slab", element: 1, class: LineClass::Projection, a: (0.0, 3.5), b: (6.0, 3.5) }];
    let ctx = egui::Context::default();
    drawn_frame(&ctx, &mut e, view, &top, vec![]);
    arm(&mut e, Kind::SpotElev, Lang::En);
    for at in [(3.04, 3.53), (4.0, 5.0), (5.96, 3.47), (7.0, 5.0)] {
        drawn_click(&ctx, &mut e, view, &top, at);
    }
    let all = e.model.annos(view).unwrap();
    assert_eq!(all.len(), 2);
    for (a, want) in all.iter().zip([(3.0, 3.5), (6.0, 3.5)]) {
        let AnnoShape::Spot { at, .. } = a.shape else { panic!("{:?}", a.shape) };
        assert!((at.0 - want.0).abs() < 1e-9 && (at.1 - want.1).abs() < 1e-9, "{at:?}, not {want:?}");
    }
    let v = all[0].spot.unwrap();
    assert!((v.z - 3.5).abs() < 1e-9 && !v.free, "{v:?}");
}

/// A fixed detail component is turned as the tool bar says; a long one runs from click to click.
#[test]
fn detail_components_take_their_turn_and_length_from_the_tool() {
    let mut e = editor();
    let defs = e.model.detail_defs().unwrap();
    let fixed = defs.iter().find(|d| d.fit == DetailFit::Fixed).unwrap().id;
    let long = defs.iter().find(|d| d.fit != DetailFit::Fixed).unwrap().id;
    e.tool.no_snap = true;
    test_opts(Some(fixed), 30.0, true);
    arm(&mut e, Kind::Detail, Lang::En);
    clicks(&mut e, &[(1.0, 1.0)]);
    test_opts(Some(long), 30.0, false);
    clicks(&mut e, &[(2.0, 2.0), (2.0, 2.0)]);
    assert_eq!(plan(&e).len(), 1, "no length");
    assert_eq!(e.status.as_deref(), Some(crate::tr("drafting_tools.free.zero", &[]).as_str()));
    // the start is kept: the next click ends it
    clicks(&mut e, &[(2.0, 5.0)]);
    let all = plan(&e);
    assert_eq!(all.len(), 2);
    let of = |id: i64| {
        let found = all.iter().find_map(|a| match a.shape {
            AnnoShape::Detail { def, at, rot_deg, length, flip } if def == id => Some((at, rot_deg, length, flip)),
            _ => None,
        });
        found.expect("placed")
    };
    assert_eq!(of(fixed), ((1.0, 1.0), 30.0, None, true));
    let (at, rot, length, flip) = of(long);
    assert_eq!((at, flip), ((2.0, 2.0), false));
    assert!((rot - 90.0).abs() < 1e-9 && (length.unwrap() - 3.0).abs() < 1e-9, "{rot} {length:?}");
}

/// Esc in a drafting view: one point back, then the tool.
#[test]
fn esc_in_a_drafting_view_takes_back_a_point_then_ends_the_tool() {
    let mut e = editor();
    let (_, did, d) = plan_and_drafting(&mut e);
    let view = AnnoView::Drafting(d);
    let ctx = egui::Context::default();
    let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    view_frame(&ctx, &mut e, view, vec![]);
    arm(&mut e, Kind::DetailLine, Lang::En);
    for at in [(1.0, 1.0), (2.0, 1.0), (3.0, 2.0)] {
        view_click(&ctx, &mut e, view, at);
    }
    view_frame(&ctx, &mut e, view, vec![key(egui::Key::Escape)]);
    view_frame(&ctx, &mut e, view, vec![key(egui::Key::Enter)]);
    let new = e.model.annos(view).unwrap().into_iter().find(|a| a.id != did).expect("the line");
    let AnnoShape::Line { pts, .. } = new.shape else { panic!("{:?}", new.shape) };
    assert_eq!(pts.len(), 2, "without the point taken back: {pts:?}");
    view_click(&ctx, &mut e, view, (5.0, 5.0));
    view_frame(&ctx, &mut e, view, vec![key(egui::Key::Escape)]);
    assert!(armed(), "only the point went");
    view_frame(&ctx, &mut e, view, vec![key(egui::Key::Escape)]);
    assert!(!armed());
    assert_eq!(e.model.annos(view).unwrap().len(), 2);
}

/// The bar of a placed note switches its wrapping on, as the bar of the tool does before it is placed.
#[test]
fn a_placed_note_takes_a_width_from_its_bar() {
    fn find(s: &egui::Shape, want: &str) -> Option<Rect> {
        match s {
            egui::Shape::Vec(v) => v.iter().find_map(|x| find(x, want)),
            egui::Shape::Text(t) if t.galley.text() == want => Some(Rect::from_min_size(t.pos, t.galley.size())),
            _ => None,
        }
    }
    let mut e = editor();
    let view = AnnoView::Plan(e.level);
    op(&mut e, move |m| {
        m.add_anno(view, &AnnoShape::Text(TextNote::new((0.0, 0.0), "Long note")), None, None).map(|_| ())
    });
    let a = plan(&e)[0].clone();
    let c = cat();
    let l = cached_lists(&e, &c);
    let ctx = egui::Context::default();
    ddc_ui::theme::install_fonts(&ctx);
    let mut frame = |events: Vec<egui::Event>| {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(3000.0, 200.0));
        let mut act = None;
        let out = ctx.run(egui::RawInput { screen_rect: Some(rect), events, ..Default::default() }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| selected_opts(ui, &ddc_ui::theme::of(ui.ctx()), &c, &a, &l, &mut act));
            });
        });
        (act, out.shapes)
    };
    frame(vec![]);
    let label = c.t("annot_text.opt.wrap");
    let (_, shapes) = frame(vec![]);
    let pos = shapes.iter().find_map(|s| find(&s.shape, &label)).expect("the wrap box is in the bar").center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut got = None;
    for ev in [egui::Event::PointerMoved(pos), button(true), button(false)] {
        got = frame(vec![ev]).0.or(got);
    }
    let Some(Act::Shape(id, AnnoShape::Text(n))) = got else { panic!("the note was not changed") };
    assert_eq!((id, n.wrap_mm), (a.id, Some(with(|s| s.opts.wrap_mm))));
}

/// A dragged end of a line in a drafting view lands on the end of the other line near it.
#[test]
fn a_dragged_end_in_a_drafting_view_snaps() {
    let mut e = editor();
    let (_, did, d) = plan_and_drafting(&mut e);
    let view = AnnoView::Drafting(d);
    op(&mut e, move |m| {
        let other = AnnoShape::Line { pts: vec![(0.0, 2.0), (3.0, 2.0)], closed: false };
        m.add_anno(view, &other, None, None).map(|_| ())
    });
    e.selection = vec![Sel::Anno(did)];
    let ctx = egui::Context::default();
    view_frame(&ctx, &mut e, view, vec![]);
    let button = |x: f32, y: f32, pressed| egui::Event::PointerButton {
        pos: egui::pos2(x, y),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let moved = |x: f32, y: f32| egui::Event::PointerMoved(egui::pos2(x, y));
    // the drag begins 7 px from the press, still on the grip
    let way = [
        moved(400.0, 1.0),
        button(400.0, 1.0, true),
        moved(393.0, 1.0),
        moved(350.0, 100.0),
        moved(304.0, 203.0),
        button(304.0, 203.0, false),
    ];
    for ev in way {
        view_frame(&ctx, &mut e, view, vec![ev]);
    }
    let AnnoShape::Line { pts, .. } = e.model.anno(did).unwrap().shape else { panic!() };
    assert!((pts[1].0 - 3.0).abs() < 1e-9 && (pts[1].1 - 2.0).abs() < 1e-9, "{pts:?}");
    assert_eq!(pts[0], (0.0, 0.0));
}
