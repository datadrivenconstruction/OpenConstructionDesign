// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A cancelled group edit leaves the project as it was when the edit began; a copy that is no
//! instance is named.
use super::*;
use ddc_model::Target;

/// Two instances of a group of one 5 m wall; the first is selected.
fn two(a: &mut EditorApp) -> (i64, i64) {
    let lay = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let wall_type = a.ed.model.add_wall_type("Cut wall", &[lay]).unwrap();
    let level = a.ed.level;
    let wall = |y: f64| ddc_model::WallSpec {
        a: (0.0, y),
        b: (5.0, y),
        level,
        base_offset: 0.0,
        height: 3.0,
        wall_type,
        offset0: Some(0.0),
    };
    let w = a.ed.model.add_wall(&wall(0.0)).unwrap();
    let (grp, inst) = a.ed.model.group_create("G", &[("wall", w)]).unwrap();
    a.ed.model.group_place(grp, level, 2.5, 8.0).unwrap();
    a.ed.model.guard_groups(true);
    a.ed.reload().unwrap();
    a.ed.selection = vec![Sel::Wall(w)];
    (w, inst)
}

fn op(a: &mut EditorApp, f: impl Fn(&mut Model) -> Result<(), Error> + Send + Sync + 'static) {
    a.ed.run_op(OpFn(Arc::new(f))).unwrap();
}

fn parts(m: &Model) -> i64 {
    m.sql().query_row("SELECT count(*) FROM group_member WHERE key<0", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_cancelled_group_edit_leaves_the_project_as_it_was() {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let (w, inst) = two(&mut a);
    // a step of before the edit stays
    op(&mut a, |m| m.add_level("Upper", 9.0).map(|_| ()));
    let (hash, seq, depth) =
        (a.ed.model.content_hash().unwrap(), a.ed.model.last_op_seq().unwrap(), a.ed.undo_len());
    assert!(a.run("mod.group_edit"));
    op(&mut a, move |m| m.split_wall_at(w, (2.0, 0.0)).map(|_| ()));
    op(&mut a, move |m| m.move_elements(&[Target::Wall(w)], (0.0, 1.0)).map(|_| ()));
    assert_eq!((a.ed.model.group_members(inst).unwrap().len(), parts(&a.ed.model)), (2, 1));
    assert_ne!(a.ed.model.content_hash().unwrap(), hash);
    assert!(a.run("mod.group_cancel"));
    assert_eq!(a.ed.status, Some(t("clip.group_cancelled")));
    assert_eq!(a.ed.model.content_hash().unwrap(), hash, "a row differs");
    assert_eq!((a.ed.model.last_op_seq().unwrap(), a.ed.undo_len()), (seq, depth));
    assert_eq!((a.ed.model.group_members(inst).unwrap(), parts(&a.ed.model)), (vec![("wall".to_string(), w)], 0));

    let dir = std::env::temp_dir().join(format!("ddc_group_cancel_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cancelled.ddc");
    a.ed.model.save_project_to(&path, &mut |_, _| Ok(())).unwrap();
    let back = Model::open(path.to_str().unwrap()).unwrap();
    assert_eq!(back.content_hash().unwrap(), hash, "saved and opened again");
    assert_eq!(back.check_integrity().unwrap(), []);
    drop(back);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn steps_of_a_cancelled_group_edit_come_back_by_redo() {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let (w, inst) = two(&mut a);
    assert!(a.run("mod.group_edit"));
    op(&mut a, move |m| m.split_wall_at(w, (2.0, 0.0)).map(|_| ()));
    op(&mut a, |m| m.add_level("Upper", 9.0).map(|_| ()));
    assert!(a.run("mod.group_cancel"));
    a.ed.redo();
    assert_eq!(a.ed.model.group_members(inst).unwrap().len(), 2, "{:?}", a.ed.status);
    a.ed.redo();
    let upper: i64 =
        a.ed.model.sql().query_row("SELECT count(*) FROM level WHERE name='Upper'", [], |r| r.get(0)).unwrap();
    assert_eq!((upper, a.ed.model.edited_group()), (1, None), "{:?}", a.ed.status);
}

/// The skirting also runs over a wall outside the group, so the copied wall has none.
#[test]
fn a_group_copied_as_loose_elements_is_named() {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let (w, _) = two(&mut a);
    let m = &mut a.ed.model;
    m.guard_groups(false);
    let sql = "SELECT level,wtype FROM wall WHERE id=?1";
    let (level, wall_type): (i64, i64) = m.sql().query_row(sql, [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let mut wall = |a: (f64, f64), b: (f64, f64)| {
        let spec =
            ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: Some(0.0) };
        m.add_wall(&spec).unwrap()
    };
    let (outside, inner) = (wall((5.0, 0.0), (5.0, 4.0)), wall((5.0, 4.0), (0.0, 4.0)));
    let skirting = m
        .add_sweep(&ddc_model::SweepSpec {
            kind: ddc_geom::sweep::SweepKind::WallSweep,
            profile: "base_100x20".into(),
            host: ddc_model::SweepHost::Walls(vec![outside, inner]),
            side: 1,
            z: 0.0,
            dx: 0.0,
            dy: 0.0,
            material: None,
        })
        .unwrap();
    m.group_create("Corner", &[("wall", inner), ("sweep", skirting)]).unwrap();
    m.copy_elements(&[Target::Wall(inner)], &[(20.0, 0.0)]).unwrap();
    a.ed.say_let_go();
    assert_eq!(a.ed.status, Some(crate::tr("modify_ops.loose_group", &[("name", "Corner")])));
}

#[test]
fn a_second_group_edit_does_not_replace_the_one_under_way() {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let (w, _) = two(&mut a);
    let hash = a.ed.model.content_hash().unwrap();
    assert!(a.run("mod.group_edit"));
    op(&mut a, move |m| m.split_wall_at(w, (2.0, 0.0)).map(|_| ()));
    assert!(a.run("mod.group_edit"));
    assert_eq!(a.ed.status, Some(t("clip.already_editing")));
    assert!(a.run("mod.group_cancel"));
    assert_eq!(a.ed.model.content_hash().unwrap(), hash);
}
