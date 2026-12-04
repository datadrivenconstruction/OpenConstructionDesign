// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The label of a room put by hand stays where it was put: through edits of the room, in the
//! plan view of the sheets, and an undo takes it back.

use ddc_model::{LayerSpec, Model, PlanViewSpec, RoomSpec, ViewPrim, WallSpec};

fn walled_room() -> (Model, i64, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let t = m.add_wall_type("W", &[LayerSpec { material: "c".into(), thickness: 0.2 }]).unwrap();
    let pts = [(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
    for i in 0..4 {
        m.add_wall(&WallSpec {
            a: pts[i],
            b: pts[(i + 1) % 4],
            level: l,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        })
        .unwrap();
    }
    let spec = RoomSpec { level: l, name: "Hall".into(), number: "1".into(), point: (3.0, 2.0), height: 2.7 };
    let r = m.add_room(&spec).unwrap();
    (m, l, r)
}

fn tag_pos(m: &Model, level: i64) -> (f64, f64) {
    let v = m.plan_view(&PlanViewSpec { level, cut_height: 1.2, grids: vec![] }).unwrap();
    v.prims
        .iter()
        .find_map(|p| match p {
            ViewPrim::RoomTag { pos, .. } => Some(*pos),
            _ => None,
        })
        .expect("a room tag")
}

#[test]
fn a_label_put_by_hand_survives_edits_and_shows_on_the_sheet() {
    let (mut m, l, r) = walled_room();
    assert_eq!(m.room_label(r).unwrap(), None);
    assert_eq!(tag_pos(&m, l), (3.0, 2.0), "without a label the tag sits at the room point");
    m.set_room_label(r, Some((1.0, 3.5))).unwrap();
    assert_eq!(tag_pos(&m, l), (1.0, 3.5));
    // renaming and moving the room point leave the label where it is
    let mut spec = RoomSpec { level: l, name: "Hall".into(), number: "1".into(), point: (3.0, 2.0), height: 2.7 };
    spec.name = "Lobby".into();
    spec.point = (4.0, 1.0);
    m.update_room(r, &spec).unwrap();
    assert_eq!(m.room_label(r).unwrap(), Some((1.0, 3.5)));
    assert_eq!(tag_pos(&m, l), (1.0, 3.5));
    m.undo().unwrap();
    m.undo().unwrap();
    assert_eq!(m.room_label(r).unwrap(), None, "undo takes the label back");
    assert!(m.set_room_label(r, Some((f64::NAN, 0.0))).is_err());
    assert!(m.set_room_label(r + 99, Some((0.0, 0.0))).is_err());
}
