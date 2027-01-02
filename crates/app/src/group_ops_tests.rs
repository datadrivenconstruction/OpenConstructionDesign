// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the commands and fields of the program do to a group of two walls placed twice: they change
//! it as a whole, or say why not.
use super::*;
use ddc_model::{Target, TypeScope};

struct Two {
    walls: [i64; 2],
    inst: i64,
    other: i64,
    top: i64,
}

/// Two 5 m walls in a group, the group placed once more; one wall is selected.
fn two(a: &mut EditorApp) -> Two {
    let layer = ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 };
    let level = a.ed.level;
    let m = &mut a.ed.model;
    let wall_type = m.add_wall_type("Group wall", &[layer]).unwrap();
    let walls = [0.0, 3.0].map(|y| {
        let (a, b) = ((0.0, y), (5.0, y));
        m.add_wall(&ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: Some(0.0) }).unwrap()
    });
    let top = m.add_level("Above the group", 30.0).unwrap();
    let (group, inst) = m.group_create("G", &[("wall", walls[0]), ("wall", walls[1])]).unwrap();
    let other = m.group_place(group, level, 2.5, 20.0).unwrap();
    m.guard_groups(true);
    a.ed.reload().unwrap();
    a.ed.selection = vec![Sel::Wall(walls[0])];
    Two { walls, inst, other, top }
}

/// (height, distance between the two walls) of an instance.
fn form(m: &Model, inst: i64) -> Vec<f64> {
    let rows: Vec<(f64, f64)> = m
        .group_members(inst)
        .unwrap()
        .iter()
        .map(|(_, w)| m.sql().query_row("SELECT height,ay FROM wall WHERE id=?1", [w], |r| Ok((r.get(0)?, r.get(1)?))).unwrap())
        .collect();
    let mut out: Vec<f64> = rows.iter().map(|r| r.0).collect();
    out.sort_by(f64::total_cmp);
    if let [a, b] = rows[..] {
        out.push(((a.1 - b.1).abs() * 1e6).round() / 1e6);
    }
    out
}

fn op(a: &mut EditorApp, f: impl Fn(&mut Model) -> Result<(), Error> + Send + Sync + 'static) -> Result<(), Error> {
    a.ed.run_op(OpFn(Arc::new(f)))
}

fn field(a: &mut EditorApp, wall: i64, name: &'static str, value: &'static str) -> Result<(), Error> {
    op(a, move |m| crate::elem::api::set(m, "wall", wall, name, value, &TypeScope::Auto))
}

type Run = fn(&mut EditorApp, &Two) -> Result<(), Error>;

/// (what, does it pass, the heights and the distance in both instances after it).
const TABLE: &[(&str, bool, &[f64], Run)] = &[
    ("height field of one wall", false, &[3.0, 3.0, 3.0], |a, t| field(a, t.walls[0], "height", "2.5")),
    ("one wall moved", false, &[3.0, 3.0, 3.0], |a, t| {
        let w = t.walls[0];
        op(a, move |m| m.move_elements(&[Target::Wall(w)], (0.0, -1.0)))
    }),
    ("the level above raised", true, &[3.0, 3.0, 3.0], |a, t| {
        let top = t.top;
        op(a, move |m| m.update_levels(&[(top, "Above the group".into(), 31.0)]))
    }),
    ("group edited and finished", true, &[2.5, 3.0, 4.0], |a, t| {
        assert!(a.run("mod.group_edit"));
        field(a, t.walls[0], "height", "2.5")?;
        let w = t.walls[0];
        op(a, move |m| m.move_elements(&[Target::Wall(w)], (0.0, -1.0)))?;
        assert!(a.run("mod.group_finish"));
        assert_eq!(a.ed.status, Some(crate::tr("clip.group_updated", &[])));
        Ok(())
    }),
];

#[test]
fn what_the_program_does_to_a_member_reaches_every_instance_or_is_refused() {
    for (name, passes, want, f) in TABLE {
        let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
        let t = two(&mut a);
        match f(&mut a, &t) {
            Ok(()) => assert!(passes, "{name}: passed"),
            Err(e) => assert!(!passes && e.to_string().contains(ddc_model::GROUP_MEMBER_MSG), "{name}: {e}"),
        }
        for i in [t.inst, t.other] {
            assert_eq!(form(&a.ed.model, i), *want, "{name}, instance {i}");
        }
    }
}

#[test]
fn a_group_is_ungrouped_with_one_wall_selected_and_then_free() {
    let mut a = crate::layout_contract::app_in(ddc_ui::Lang::En);
    let t = two(&mut a);
    assert!(a.run("mod.ungroup"));
    assert_eq!(a.ed.status, Some(crate::tr("clip.ungrouped", &[])));
    assert_eq!(a.ed.model.group_of("wall", t.walls[0]).unwrap(), None);
    field(&mut a, t.walls[0], "height", "2.5").unwrap();
    assert_eq!(form(&a.ed.model, t.other), [3.0, 3.0, 3.0]);
}

#[test]
fn what_stayed_because_of_a_group_is_named() {
    use ddc_model::Stayed;
    for (why, key) in [(Stayed::Grouped, "edit_status.corner.grouped"), (Stayed::GroupedBeam, "edit_status.corner.grouped_beam")] {
        let text = crate::status::left_open_text(&[(7, why)]).unwrap();
        assert_eq!(text, crate::tr(key, &[("id", "7")]));
        assert!(text.contains('7') && !text.contains("edit_status"), "{text}");
    }
    let text = crate::tr("boundary_link.follow.grouped", &[("items", "#7, #8")]);
    assert!(text.contains("#7, #8") && !text.contains("boundary_link"), "{text}");
}
