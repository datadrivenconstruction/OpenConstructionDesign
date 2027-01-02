// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The notes around a group and their buttons, as the shell shows and runs them.
use super::*;
use crate::editor::{OpFn, Sel};
use ddc_geom::v2;
use ddc_model::{Edit, LayerSpec, OpeningSpec, WallSpec};
use std::sync::Arc;

struct Two {
    a: EditorApp,
    other: i64,
    wall: i64,
    spec: WallSpec,
    insts: [i64; 2],
}

/// A 5 m wall as a group "Bay" that stands twice; the first wall is selected.
fn two() -> Two {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let level = a.ed.level;
    let m = &mut a.ed.model;
    let layer = |thickness| [LayerSpec { material: "Brick".into(), thickness }];
    let wall_type = m.add_wall_type("Bay 200", &layer(0.2)).unwrap();
    let other = m.add_wall_type("Bay 300", &layer(0.3)).unwrap();
    let spec = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: Some(0.0) };
    let wall = m.add_wall(&spec).unwrap();
    let (group, first) = m.group_create("Bay", &[("wall", wall)]).unwrap();
    let second = m.group_place(group, level, 2.5, 20.0).unwrap();
    m.guard_groups(true);
    a.ed.reload().unwrap();
    a.ed.selection = vec![Sel::Wall(wall)];
    after_change(&mut a, true);
    Two { a, other, wall, spec, insts: [first, second] }
}

fn op(a: &mut EditorApp, f: impl Fn(&mut Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
    a.ed.run_op(OpFn(Arc::new(f))).unwrap();
    after_change(a, true);
}

/// (type, height) of the wall of each instance.
fn walls(t: &Two) -> [(i64, f64); 2] {
    t.insts.map(|i| {
        let w = t.a.ed.model.group_members(i).unwrap().into_iter().find(|x| x.0 == "wall").unwrap().1;
        let sql = "SELECT wtype,height FROM wall WHERE id=?1";
        t.a.ed.model.sql().query_row(sql, [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    })
}

fn windows(t: &Two) -> [i64; 2] {
    t.insts.map(|i| {
        let sql = "SELECT count(*) FROM opening o JOIN group_member g ON g.kind='wall' AND g.ref=o.wall WHERE g.inst=?1";
        t.a.ed.model.sql().query_row(sql, [i], |r| r.get(0)).unwrap()
    })
}

fn window(m: &mut Model, wall: i64, along: f64) -> Result<(), ddc_model::Error> {
    m.add_opening(wall, &OpeningSpec { along, width: 0.9, sill: 0.9, height: 1.2, kind: "window".into() }).map(|_| ())
}

fn shown(a: &EditorApp, cmd: &str) -> Option<String> {
    a.sh.toasts.live.iter().find(|t| t.command.as_deref() == Some(cmd)).map(|t| t.text.clone())
}

#[test]
fn a_change_carried_to_all_is_named_and_the_button_makes_it_the_instances_own() {
    type Run = (&'static str, fn(&mut Two));
    let ways: [Run; 3] = [
        ("operation", |t| {
            let (w, other) = (t.wall, t.other);
            t.a.ed.run_op(OpFn(Arc::new(move |m| m.set_wall_type(w, other)))).unwrap();
        }),
        ("properties", |t| t.a.ed.edit_wall(t.wall, None, Some(t.other), None)),
        ("workbook", |t| {
            let spec = WallSpec { wall_type: t.other, ..t.spec.clone() };
            t.a.ed.apply_xlsx(vec![Edit::Wall { id: t.wall, spec, bulge: 0.0 }], "1").unwrap();
        }),
    ];
    for (name, change) in ways {
        let mut t = two();
        let (was, hash, steps) = (walls(&t), t.a.ed.model.content_hash().unwrap(), t.a.ed.undo_len());
        change(&mut t);
        after_change(&mut t.a, true);
        assert_eq!(walls(&t), [(t.other, 3.0); 2], "{name}: {:?}", t.a.ed.status);
        assert_eq!(shown(&t.a, OWN), Some(crate::tr("clip.instance_carried", &[("name", "Bay")])), "{name}");
        fire(&mut t.a, OWN);
        after_change(&mut t.a, true);
        assert_eq!(walls(&t), [(t.other, 3.0), was[1]], "{name}: {:?}", t.a.ed.status);
        assert_eq!(t.a.ed.status, Some(crate::tr("clip.instance_owned", &[("name", "Bay 2")])), "{name}");
        assert_eq!(t.a.ed.selection, vec![Sel::Wall(t.wall)], "{name}");
        assert_eq!((shown(&t.a, OWN), t.a.ed.undo_len()), (None, steps + 1), "{name}: one step");
        let own = t.a.ed.model.content_hash().unwrap();
        t.a.ed.undo();
        assert_eq!(t.a.ed.model.content_hash().unwrap(), hash, "{name}: undo");
        t.a.ed.redo();
        after_change(&mut t.a, true);
        assert_eq!(t.a.ed.model.content_hash().unwrap(), own, "{name}: redo");
        assert_eq!(shown(&t.a, OWN), None, "{name}: redo is no news");
    }
}

#[test]
fn the_button_goes_with_its_step() {
    for undo in [true, false] {
        let mut t = two();
        let (w, other) = (t.wall, t.other);
        op(&mut t.a, move |m| m.set_wall_type(w, other));
        assert!(shown(&t.a, OWN).is_some());
        if undo {
            t.a.ed.undo();
            after_change(&mut t.a, true);
        } else {
            op(&mut t.a, |m| m.add_level("Upper", 9.0).map(|_| ()));
        }
        assert_eq!(shown(&t.a, OWN), None, "undo {undo}");
        let hash = t.a.ed.model.content_hash().unwrap();
        fire(&mut t.a, OWN);
        assert_eq!(t.a.ed.model.content_hash().unwrap(), hash, "undo {undo}");
    }
}

#[test]
fn a_window_on_a_member_is_named_and_the_button_adds_it_to_all_instances() {
    let mut t = two();
    let w = t.wall;
    op(&mut t.a, move |m| window(m, w, 1.0));
    assert_eq!(shown(&t.a, TAKE_IN), Some(crate::tr("clip.beside_group", &[("n", "1")])));
    assert_eq!(windows(&t), [1, 0], "without the button it stays alone");
    // what was there before is not told again and is not taken in with the next one
    op(&mut t.a, move |m| window(m, w, 3.0));
    assert_eq!(shown(&t.a, TAKE_IN), Some(crate::tr("clip.beside_group", &[("n", "1")])));
    let hash = t.a.ed.model.content_hash().unwrap();
    fire(&mut t.a, TAKE_IN);
    after_change(&mut t.a, true);
    assert_eq!(t.a.ed.status, Some(crate::tr("clip.group_updated", &[])));
    assert_eq!((windows(&t), shown(&t.a, TAKE_IN)), ([2, 1], None));
    t.a.ed.undo();
    assert_eq!(t.a.ed.model.content_hash().unwrap(), hash);

    // a window taken back by undo takes its note along
    op(&mut t.a, move |m| window(m, w, 2.0));
    t.a.ed.undo();
    after_change(&mut t.a, true);
    assert_eq!(shown(&t.a, TAKE_IN), None);
}

#[test]
fn a_group_edit_takes_in_its_own_windows_and_names_what_was_drawn_beside() {
    let mut t = two();
    let w = t.wall;
    op(&mut t.a, move |m| window(m, w, 0.5));
    assert!(t.a.run("mod.group_edit"));
    op(&mut t.a, move |m| window(m, w, 2.0));
    t.a.ed.commit_walls(vec![(v2(0.0, 2.0), v2(5.0, 2.0))]);
    after_change(&mut t.a, true);
    assert!(t.a.run("mod.group_finish"));
    after_change(&mut t.a, true);
    assert_eq!(windows(&t), [2, 1], "the one from before stays alone: {:?}", t.a.ed.status);
    assert_eq!(shown(&t.a, TAKE_IN), Some(crate::tr("clip.drawn_beside", &[("n", "1")])));
    fire(&mut t.a, TAKE_IN);
    let count = |i: i64| t.a.ed.model.group_members(i).unwrap().iter().filter(|m| m.0 == "wall").count();
    assert_eq!(t.insts.map(count), [2, 2], "{:?}", t.a.ed.status);
    assert_eq!(windows(&t), [2, 1]);
}
