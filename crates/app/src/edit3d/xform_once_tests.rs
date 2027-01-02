// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A 3D edit moves every element of the selection once, to where the same edit puts it in the plan.

use ddc_model::{Model, SlabSpec, Target as MT};
use rusqlite::types::Value;

use super::pick::{Cat, Target};
use super::xform::tests::{base, beam, column, wall, T};
use super::xform::Xform;
use super::*;

const SPOTS: [&str; 5] = [
    "SELECT ax,ay,bx,by,base_offset FROM wall",
    "SELECT ax,ay,az,bx,by,bz FROM beam",
    "SELECT x,y,base_offset,top_offset FROM col",
    "SELECT offset FROM slab",
    "SELECT x,y FROM slab_vertex",
];

fn rows(m: &Model, sql: &str) -> Vec<Vec<f64>> {
    let mut st = m.sql().prepare(sql).unwrap();
    let n = st.column_count();
    let num = |v: Value| match v {
        Value::Real(x) => x,
        Value::Integer(x) => x as f64,
        other => panic!("{sql}: {other:?}"),
    };
    let mut v: Vec<Vec<f64>> = st
        .query_map([], |r| (0..n).map(|i| Ok(num(r.get(i)?))).collect())
        .unwrap()
        .map(Result::unwrap)
        .collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

fn same_spots(a: &Model, b: &Model, what: &str) {
    for sql in SPOTS {
        let (x, y) = (rows(a, sql), rows(b, sql));
        let near = x.len() == y.len()
            && x.iter().flatten().zip(y.iter().flatten()).all(|(p, q)| (p - q).abs() < 1e-5);
        assert!(near, "{what}: {sql}\n3D   {x:?}\nplan {y:?}");
    }
}

fn wall_and_beam_at_one_end(t: &mut T) -> Vec<Target> {
    let w = wall(t, (0.0, 0.0), (6.0, 0.0));
    let b = beam(t, (3.0, 0.0, 3.0), (3.0, 5.0, 3.0));
    vec![Target::new(Cat::Wall, w), Target::new(Cat::Beam, b)]
}

fn wall_and_beam_along_it(t: &mut T) -> Vec<Target> {
    let w = wall(t, (0.0, 0.0), (6.0, 0.0));
    let b = beam(t, (1.0, 0.0, 3.0), (5.0, 0.0, 3.0));
    vec![Target::new(Cat::Beam, b), Target::new(Cat::Wall, w)]
}

fn column_and_beam(t: &mut T) -> Vec<Target> {
    let c = column(t, (0.0, 0.0));
    let b = beam(t, (0.0, 0.0, 3.0), (5.0, 0.0, 3.0));
    vec![Target::new(Cat::Column, c), Target::new(Cat::Beam, b)]
}

fn storey(t: &mut T) -> Vec<Target> {
    let ring = [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)];
    let mut ts: Vec<Target> =
        (0..4).map(|k| Target::new(Cat::Wall, wall(t, ring[k], ring[(k + 1) % 4]))).collect();
    for at in [(4.0, 2.0), (4.0, 4.0)] {
        ts.push(Target::new(Cat::Column, column(t, at)));
    }
    // wall to wall, wall to column, column to column
    for (a, b) in [((2.0, 0.0), (2.0, 6.0)), ((4.0, 0.0), (4.0, 2.0)), ((4.0, 2.0), (4.0, 4.0))] {
        ts.push(Target::new(Cat::Beam, beam(t, (a.0, a.1, 3.0), (b.0, b.1, 3.0))));
    }
    let layer = [ddc_model::LayerSpec { material: "c".into(), thickness: 0.2 }];
    let slab_type = t.m.add_slab_type("S", &layer).unwrap();
    let floor = SlabSpec { level: t.lv, slab_type, offset: 0.0, outer: ring.to_vec(), holes: vec![] };
    ts.push(Target::new(Cat::Slab, t.m.add_slab(&floor).unwrap()));
    ts
}

fn plan(ts: &[Target]) -> Vec<MT> {
    ts.iter()
        .map(|t| match t.cat {
            Cat::Column => MT::Column(t.id),
            Cat::Beam => MT::Beam(t.id),
            _ => t.modify().unwrap(),
        })
        .collect()
}

/// The selection as the gizmo commits it.
fn act(m: Model, ts: &[Target], x: Xform, copy: bool) -> Editor {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = m;
    ed.reload().unwrap();
    let mut e = Edit3d::default();
    e.set_sel(&mut ed, ts.to_vec());
    e.commit_xform(&mut ed, x, copy);
    let refused = matches!(ed.status_sev, Some((crate::status::Severity::Error | crate::status::Severity::Refusal, _)));
    assert!(!refused, "{:?}", ed.status);
    ed
}

fn moved_as_in_the_plan(name: &str, build: fn(&mut T) -> Vec<Target>) {
    for d in [Vec3::new(1.0, 0.5, 0.0), Vec3::new(1.0, 0.5, 0.25), Vec3::new(0.0, 0.0, 0.25)] {
        for copy in [false, true] {
            let what = format!("{name}, {d}, copy {copy}");
            let (mut a, mut b) = (base(), base());
            let (sel, other) = (build(&mut a), build(&mut b));
            let h = a.m.content_hash().unwrap();
            let mut ed = act(a.m, &sel, Xform::Move(d), copy);
            let (ts, v) = (plan(&other), (f64::from(d.x), f64::from(d.y)));
            let up = if copy {
                b.m.copy_elements(&ts, &[v]).unwrap()
            } else {
                b.m.move_elements(&ts, v).unwrap();
                ts
            };
            if d.z != 0.0 {
                b.m.lift_elements(&up, f64::from(d.z)).unwrap();
            }
            same_spots(&ed.model, &b.m, &what);
            ed.undo();
            assert_eq!(ed.model.content_hash().unwrap(), h, "{what}: one undo step");
        }
    }
}

#[test]
fn a_wall_and_the_beam_resting_on_it_move_once() {
    moved_as_in_the_plan("one end", wall_and_beam_at_one_end);
}

#[test]
fn a_wall_and_the_beam_along_it_move_once() {
    moved_as_in_the_plan("both ends", wall_and_beam_along_it);
}

#[test]
fn a_column_and_its_beam_move_once() {
    moved_as_in_the_plan("column", column_and_beam);
}

#[test]
fn a_whole_storey_moves_once() {
    moved_as_in_the_plan("storey", storey);
}

#[test]
fn a_column_moved_in_3d_takes_its_beam_along_as_in_the_plan() {
    moved_as_in_the_plan("beam not selected", |t| column_and_beam(t)[..1].to_vec());
}

#[test]
fn a_group_of_a_wall_and_its_beam_moves_once() {
    let (mut a, mut b) = (base(), base());
    let mut both = vec![];
    for t in [&mut a, &mut b] {
        let ts = wall_and_beam_at_one_end(t);
        t.m.group_create("G", &[("wall", ts[0].id), ("beam", ts[1].id)]).unwrap();
        both.push(ts);
    }
    let h = a.m.content_hash().unwrap();
    let mut ed = act(a.m, &both[0], Xform::Move(Vec3::new(1.0, 0.5, 0.0)), false);
    b.m.move_elements(&plan(&both[1]), (1.0, 0.5)).unwrap();
    same_spots(&ed.model, &b.m, "group");
    ed.undo();
    assert_eq!(ed.model.content_hash().unwrap(), h, "one undo step");
}

#[test]
fn a_turn_in_3d_turns_each_element_once() {
    for (name, build) in [
        ("one end", wall_and_beam_at_one_end as fn(&mut T) -> Vec<Target>),
        ("column", column_and_beam),
        ("storey", storey),
    ] {
        for copy in [false, true] {
            let (mut a, mut b) = (base(), base());
            let (sel, other) = (build(&mut a), build(&mut b));
            let x = Xform::Rotate { pivot: Vec3::new(1.0, 1.0, 0.0), axis: Vec3::Z, angle: 0.5 };
            let ed = act(a.m, &sel, x, copy);
            b.m.rotate_elements(&plan(&other), (1.0, 1.0), 0.5, copy).unwrap();
            same_spots(&ed.model, &b.m, &format!("{name}, copy {copy}"));
        }
    }
}

/// The height of a fitting counts from the wall it hangs on.
#[test]
fn a_wall_lifted_with_its_lamp_lifts_the_lamp_once() {
    let lamp = "family Lamp\ncategory furniture\nhost wall\nparam H length type 200mm\n\
        extrude Body rect(0, 0, 100mm, 100mm) z(0, H)\ntype \"Small\" H=200mm\n";
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (6.0, 0.0));
    let family = t.m.load_family(lamp).unwrap();
    let ctype = t.m.comp_types(family).unwrap()[0].0;
    let mut s = ddc_model::CompSpec::at(t.lv, ctype, 2.0, 0.1);
    s.host = ddc_model::CompHost::Wall(w);
    s.at.2 = 1.5;
    let c = t.m.add_component(&s).unwrap();
    let ts = [Target::new(Cat::Wall, w), Target::new(Cat::Comp, c)];
    let ed = act(t.m, &ts, Xform::Move(Vec3::Z * 0.5), false);
    assert!((ed.model.component(c).unwrap().at.2 - 1.5).abs() < 1e-6, "1.5 above the wall foot, as before");
    let ed = act(ed.model, &ts[1..], Xform::Move(Vec3::Z * 0.5), false);
    assert!((ed.model.component(c).unwrap().at.2 - 2.0).abs() < 1e-6, "alone it goes up its wall");
}

/// Copied in 3D an element keeps the data written on it, as a copy in the plan does.
#[test]
fn a_column_and_a_beam_copied_in_3d_keep_their_properties() {
    let mut t = base();
    let ts = column_and_beam(&mut t);
    for (kind, id) in [("col", ts[0].id), ("beam", ts[1].id)] {
        t.m.set_prop(kind, id, "note", Some((Value::Text("keep".into()), ""))).unwrap();
    }
    let ed = act(t.m, &ts, Xform::Move(Vec3::new(0.0, 4.0, 0.5)), true);
    for kind in ["col", "beam"] {
        let sql = "SELECT count(*) FROM prop WHERE kind=?1 AND key='note'";
        let n: i64 = ed.model.sql().query_row(sql, [kind], |r| r.get(0)).unwrap();
        assert_eq!(n, 2, "{kind}: on the original and on the copy");
    }
}

#[test]
fn a_skylight_turns_and_is_copied_with_its_roof_in_3d() {
    use crate::geom_props::tests::fixture;
    let sky = "SELECT x,y FROM skylight";
    for copy in [false, true] {
        let (mut a, mut b) = (fixture(), fixture());
        let roofs = (a.ids["roof"], b.ids["roof"]);
        for (m, roof) in [(&mut a.ed.model, roofs.0), (&mut b.ed.model, roofs.1)] {
            m.add_skylight(&ddc_model::SkylightSpec { roof, center: (33.0, 3.0), width: 0.8, length: 1.0, curb: 0.15 })
                .unwrap();
        }
        let x = Xform::Rotate { pivot: Vec3::new(30.0, 0.0, 0.0), axis: Vec3::Z, angle: 0.5 };
        xform::apply(&mut a.ed.model, 0.0, &[Target::new(Cat::Roof, roofs.0)], &x, copy).unwrap();
        b.ed.model.rotate_elements(&[MT::Roof(roofs.1)], (30.0, 0.0), 0.5, copy).unwrap();
        let (p, q) = (rows(&a.ed.model, sky), rows(&b.ed.model, sky));
        assert_eq!(p.len(), 1 + usize::from(copy));
        assert_eq!(p, q, "copy {copy}");
        assert!(p.iter().any(|c| (c[1] - 3.0).abs() > 0.5), "the skylight turned: {p:?}");
    }
}

#[test]
fn a_device_copied_upwards_leaves_the_duct_of_the_original() {
    use ddc_model::{MepDomain, MepSection, MepShape, RunSpec, SystemKind};
    let mut t = base();
    let sa = t.m.add_mep_system("SA", SystemKind::SupplyAir).unwrap();
    let section = MepSection::new(MepDomain::Duct, MepShape::Round { d: 0.4 });
    t.m.add_mep_run(&RunSpec::new(sa, t.lv, section, vec![(0.0, 0.0, 2.9), (8.0, 0.0, 2.9)])).unwrap();
    let mut place = ddc_model::CompSpec::at(t.lv, 0, 3.0, 2.0);
    place.at.2 = 2.7;
    let spec = ddc_model::DeviceSpec {
        family: "Supply Diffuser".into(),
        ty: "600x600".into(),
        place,
        system: Some(sa),
        flow: None,
    };
    let placed = t.m.mep_place(&spec).unwrap();
    let devices = "SELECT id FROM comp";
    let device = rows(&t.m, devices)[0][0] as i64;
    let before = t.m.mep_run(placed.runs[0]).unwrap();
    let ed = act(t.m, &[Target::new(Cat::Comp, device)], Xform::Move(Vec3::Z * 0.5), true);
    assert_eq!(rows(&ed.model, devices).len(), 2, "copied");
    assert_eq!(ed.model.mep_run(placed.runs[0]).unwrap(), before);
}

/// Level, offsets and level bindings of every element, without ids of elements.
fn floors(m: &Model) -> Vec<Vec<Vec<f64>>> {
    [
        "SELECT ax,ay,bx,by,level,base_offset,height FROM wall",
        "SELECT x,y,level,top_level,base_offset,top_offset FROM col",
        "SELECT ax,ay,az,bx,by,bz,level FROM beam",
        "SELECT level,offset FROM slab",
        "SELECT px,py,level,height FROM room",
        "SELECT CAST(substr(walls, instr(walls,' ')+1) AS INTEGER),value FROM constraint_rule WHERE kind='top_level'",
    ]
    .iter()
    .map(|sql| rows(m, sql))
    .collect()
}

fn near_all(a: &[Vec<Vec<f64>>], b: &[Vec<Vec<f64>>], what: &str) {
    for (x, y) in a.iter().zip(b) {
        let same = x.len() == y.len() && x.iter().flatten().zip(y.iter().flatten()).all(|(p, q)| (p - q).abs() < 1e-5);
        assert!(same, "{what}\n3D   {x:?}\nplan {y:?}");
    }
}

fn storey_with_room(t: &mut T) -> Vec<Target> {
    t.m.add_level("L3", 6.0).unwrap();
    let mut ts = storey(t);
    let room = ddc_model::RoomSpec { level: t.lv, name: "r".into(), number: "1".into(), point: (1.0, 1.0), height: 2.7 };
    ts.push(Target::new(Cat::Room, t.m.add_room(&room).unwrap()));
    ts
}

fn items(ts: &[Target]) -> Vec<(String, i64)> {
    ts.iter().map(|t| crate::clip_tools::pick_item(*t).unwrap()).collect()
}

#[test]
fn a_copy_by_a_storey_is_the_copy_to_that_level() {
    let (mut a, mut b) = (base(), base());
    let (sel, other) = (storey_with_room(&mut a), storey_with_room(&mut b));
    let h = a.m.content_hash().unwrap();
    let mut ed = act(a.m, &sel, Xform::Move(Vec3::Z * 3.0), true);
    let list = items(&other);
    let list: Vec<(&str, i64)> = list.iter().map(|x| (x.0.as_str(), x.1)).collect();
    let clip = b.m.clip_copy(&list).unwrap();
    b.m.clip_paste_levels(&clip, &[b.top]).unwrap();
    near_all(&floors(&ed.model), &floors(&b.m), "copy");
    ed.undo();
    assert_eq!(ed.model.content_hash().unwrap(), h, "one undo step");
}

#[test]
fn a_move_by_a_storey_leaves_what_the_copy_to_that_level_makes() {
    let (mut a, mut b) = (base(), base());
    let (sel, other) = (storey_with_room(&mut a), storey_with_room(&mut b));
    let h = a.m.content_hash().unwrap();
    let mut ed = act(a.m, &sel, Xform::Move(Vec3::Z * 3.0), false);
    let list = items(&other);
    let list: Vec<(&str, i64)> = list.iter().map(|x| (x.0.as_str(), x.1)).collect();
    let clip = b.m.clip_copy(&list).unwrap();
    b.m.clip_paste_levels(&clip, &[b.top]).unwrap();
    b.m.delete_items("wall_cut", &list).unwrap();
    near_all(&floors(&ed.model), &floors(&b.m), "move");
    ed.undo();
    assert_eq!(ed.model.content_hash().unwrap(), h, "one undo step");
}

#[test]
fn a_whole_group_turns_in_3d_as_in_the_plan() {
    let x = Xform::Rotate { pivot: Vec3::new(1.0, 1.0, 0.0), axis: Vec3::Z, angle: 0.5 };
    let (mut a, mut b) = (base(), base());
    let mut both = vec![];
    for t in [&mut a, &mut b] {
        let ts = wall_and_beam_at_one_end(t);
        t.m.group_create("G", &[("wall", ts[0].id), ("beam", ts[1].id)]).unwrap();
        both.push(ts);
    }
    let h = a.m.content_hash().unwrap();
    // one member alone, or the group tilted, would no longer match its definition
    assert!(xform::apply(&mut a.m, 0.0, &both[0][..1], &x, false).is_err());
    let tilt = Xform::Rotate { pivot: Vec3::ZERO, axis: Vec3::X, angle: 0.5 };
    assert!(xform::apply(&mut a.m, 0.0, &both[0], &tilt, false).is_err());
    assert_eq!(a.m.content_hash().unwrap(), h);
    let mut ed = act(a.m, &both[0], x, false);
    b.m.rotate_elements(&plan(&both[1]), (1.0, 1.0), 0.5, false).unwrap();
    same_spots(&ed.model, &b.m, "group");
    let turn = "SELECT x,y,rot,mirror FROM group_inst";
    let (p, q) = (rows(&ed.model, turn), rows(&b.m, turn));
    assert!(p[0].iter().zip(&q[0]).all(|(p, q)| (p - q).abs() < 1e-5), "{p:?} {q:?}");
    ed.undo();
    assert_eq!(ed.model.content_hash().unwrap(), h, "one undo step");
}

#[test]
fn a_drag_shows_the_beam_that_goes_with_its_column() {
    let mut t = base();
    let ts = column_and_beam(&mut t);
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let mut f = along::Followers::default();
    f.sync(&ed, &ts[..1], Vec3::new(1.0, 0.0, 0.0));
    let [(beam, a)] = &f.list[..] else { panic!("{:?}", f.list) };
    assert_eq!(*beam, ts[1]);
    let o = ed.scene_origin();
    let at = |x: f32| along::place(a, o, 0.0, Vec3::new(x, 0.0, 3.0)).x;
    assert!((at(0.0) - 1.0).abs() < 1e-5 && (at(5.0) - 5.0).abs() < 1e-5, "one end goes, the other stays");
    f.sync(&ed, &ts, Vec3::new(1.0, 0.0, 0.0));
    assert!(f.list.is_empty(), "both are dragged");
}

#[test]
fn ten_steps_of_a_drag_ask_the_model_once() {
    let mut t = base();
    let ts = column_and_beam(&mut t);
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let mut f = along::Followers::default();
    for k in 1..=10 {
        let x = k as f32 * 0.25;
        f.sync(&ed, &ts[..1], Vec3::new(x, 0.0, 0.0));
        let [(_, a)] = &f.list[..] else { panic!("{:?}", f.list) };
        let p = along::place(a, ed.scene_origin(), 0.0, Vec3::new(0.0, 0.0, 3.0));
        assert!((p.x - x).abs() < 1e-5, "step {k}: {p}");
    }
    assert_eq!((f.asked, f.left()), (1, 0));
}

#[test]
fn a_button_released_on_a_mistyped_distance_moves_nothing() {
    let mut t = base();
    let w = Target::new(Cat::Wall, wall(&mut t, (0.0, 0.0), (6.0, 0.0)));
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let mut e = Edit3d::default();
    e.set_sel(&mut ed, vec![w]);
    let h = ed.model.content_hash().unwrap();
    let down = Ray { origin: Vec3::new(0.0, 0.0, 10.0), dir: Vec3::NEG_Z };
    let d = gizmo::Drag::begin(gizmo::Handle::Plane(2), Vec3::ZERO, &down).unwrap();
    let mut release = |typed: &str| {
        e.drag = Some(Drag3::Gizmo { d, x: Some(Xform::Move(Vec3::X)) });
        e.typing = Some(typed.into());
        e.finish_gizmo(&mut ed, false);
        assert!(e.typing.is_none());
        (ed.model.content_hash().unwrap() != h, ed.status.clone())
    };
    assert_eq!(release("3..5"), (false, Some(crate::tr("e3d.err.value", &[]))));
    assert!(release("").0, "no value typed: the drag counts");
}

/// The same copy again would lie on the first one; taken back, its place is free.
#[test]
fn the_same_copy_is_not_made_twice_on_one_place() {
    let mut m = base();
    let ts = wall_and_beam_at_one_end(&mut m);
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = m.m;
    ed.reload().unwrap();
    let mut e = Edit3d::default();
    e.set_sel(&mut ed, ts);
    let x = Xform::Move(Vec3::new(0.0, 8.0, 0.0));
    let (n, steps) = (ed.walls.len(), ed.undo_len());
    for _ in 0..2 {
        e.commit_xform(&mut ed, x, true);
        assert_eq!((ed.walls.len(), ed.undo_len()), (n + 1, steps + 1), "{:?}", ed.status);
    }
    // nor after the section box was changed
    ed.push_section_box(Default::default(), Default::default());
    e.commit_xform(&mut ed, x, true);
    assert_eq!((ed.walls.len(), ed.undo_len()), (n + 1, steps + 2), "{:?}", ed.status);
    ed.undo();
    e.commit_xform(&mut ed, x, true);
    assert_eq!(ed.walls.len(), n + 1);
    assert!(matches!(ed.status_sev, Some((crate::status::Severity::Refusal, _))));
    assert_eq!(ed.status, Some(crate::tr("clip.why.taken", &[])));
    e.commit_xform(&mut ed, Xform::Move(Vec3::new(0.0, 16.0, 0.0)), true);
    assert_eq!(ed.walls.len(), n + 2);
    ed.undo();
    ed.undo();
    e.commit_xform(&mut ed, x, true);
    assert_eq!((ed.walls.len(), ed.undo_len()), (n + 1, steps + 1), "{:?}", ed.status);
    // another edit in the place of the undone copy does not make the copy a second one
    ed.undo();
    ed.run_op(crate::editor::OpFn(std::sync::Arc::new(|m: &mut ddc_model::Model| m.add_level("U", 9.0).map(|_| ())))).unwrap();
    e.commit_xform(&mut ed, x, true);
    assert_eq!((ed.walls.len(), ed.undo_len()), (n + 1, steps + 2), "{:?}", ed.status);
}

/// 200 walls copied 17 m up onto a level: the copy waits for the worker and is not refused; after
/// a cancel the same copy can be made again.
#[test]
fn a_queued_copy_to_a_storey_is_not_refused() {
    use crate::ai::apply_job;
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    let row = |k: i32| (ddc_geom::v2(0.0, f64::from(k)), ddc_geom::v2(3.0, f64::from(k)));
    a.ed.commit_walls((0..200).map(row).collect());
    let floor: f64 =
        a.ed.model.sql().query_row("SELECT elevation FROM level WHERE id=?1", [a.ed.level], |r| r.get(0)).unwrap();
    a.ed.model.add_level("Up", floor + 17.0).unwrap();
    a.ed.reload().unwrap();
    let ts: Vec<Target> = a.ed.walls.iter().map(|w| Target::new(Cat::Wall, w.id)).collect();
    assert_eq!(ts.len(), 200);
    a.ed.bg = true;
    let by = Xform::Move(Vec3::Z * 17.0);
    let count = |a: &crate::shell::EditorApp| -> i64 {
        a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap()
    };
    for (round, want) in [200, 200, 400, 400].into_iter().enumerate() {
        let cancel = round < 2;
        let (go, wait) = std::sync::mpsc::channel();
        apply_job::HOLD.with(|h| *h.borrow_mut() = Some(wait));
        a.view.e3.set_sel(&mut a.ed, ts.clone());
        if round == 0 {
            assert!(commit_sel(&mut a.ed, &ts, by, true), "{:?}", a.ed.status);
        } else {
            a.view.e3.commit_xform(&mut a.ed, by, true);
        }
        assert!(apply_job::busy(), "{:?}", a.ed.status);
        assert!(apply_job::step(&mut a).is_some());
        if cancel {
            apply_job::cancel();
        }
        go.send(()).unwrap();
        let t = std::time::Instant::now();
        while apply_job::step(&mut a).is_some() {
            assert!(t.elapsed().as_secs() < 60, "the copy did not come back");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(count(&a), want, "{:?}", a.ed.status);
        let taken = a.ed.status == Some(crate::tr("clip.why.taken", &[]));
        assert_eq!(taken, round == 3, "{round}: {:?}", a.ed.status);
    }
}

/// The view that made the copy may be closed since: what stands there is read from the model.
#[test]
fn a_copy_from_another_view_is_not_laid_on_the_first_one() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (6.0, 0.0));
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let ts = [Target::new(Cat::Wall, w)];
    let (n, steps) = (ed.walls.len(), ed.undo_len());
    let quarter = Xform::Rotate { pivot: Vec3::new(6.0, 0.0, 0.0), axis: Vec3::Z, angle: std::f32::consts::FRAC_PI_2 };
    for (k, x) in [Xform::Move(Vec3::new(0.0, 8.0, 0.0)), Xform::Move(Vec3::new(0.0, 8.0, 0.5)), quarter].into_iter().enumerate() {
        assert!(commit_sel(&mut ed, &ts, x, true), "{:?}", ed.status);
        assert!(!commit_sel(&mut ed, &ts, x, true));
        assert_eq!(ed.status, Some(crate::tr("clip.why.taken", &[])));
        assert_eq!((rows(&ed.model, "SELECT id FROM wall").len(), ed.undo_len()), (n + k + 1, steps + k + 1));
    }
}

/// The same copy once more, after the worker has written the first: it stands there already.
#[test]
fn a_long_copy_to_a_storey_is_not_made_twice() {
    use crate::ai::apply_job;
    let mut a = crate::layout_contract::app_in(ddc_ui::i18n::Lang::En);
    let row = |k: i32| (ddc_geom::v2(0.0, f64::from(k)), ddc_geom::v2(3.0, f64::from(k)));
    a.ed.commit_walls((0..200).map(row).collect());
    let floor: f64 =
        a.ed.model.sql().query_row("SELECT elevation FROM level WHERE id=?1", [a.ed.level], |r| r.get(0)).unwrap();
    a.ed.model.add_level("Up", floor + 17.0).unwrap();
    a.ed.reload().unwrap();
    let ts: Vec<Target> = a.ed.walls.iter().map(|w| Target::new(Cat::Wall, w.id)).collect();
    a.ed.bg = true;
    let steps = a.ed.undo_len();
    for _ in 0..2 {
        a.view.e3.set_sel(&mut a.ed, ts.clone());
        a.view.e3.commit_xform(&mut a.ed, Xform::Move(Vec3::Z * 17.0), true);
        apply_job::settle(&mut a);
        let n: i64 = a.ed.model.sql().query_row("SELECT count(*) FROM wall", [], |r| r.get(0)).unwrap();
        assert_eq!((n, a.ed.undo_len()), (400, steps + 1), "{:?}", a.ed.status);
    }
    assert_eq!(a.ed.status, Some(crate::modify_tools::already_there()));
}

/// A copy made in the plan is known in 3D, and the other way round.
#[test]
fn a_copy_of_the_plan_is_not_repeated_in_3d() {
    use crate::modify_tools::{ModTool, Op, Out};
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (6.0, 0.0));
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let n = ed.walls.len();
    let plan = |ed: &mut Editor, y: f64| {
        let mut t = ModTool::new(Op::Copy, &[crate::editor::Sel::Wall(w)]);
        t.click(ed, ddc_geom::v2(0.0, 0.0));
        t.click(ed, ddc_geom::v2(0.0, y))
    };
    assert!(matches!(plan(&mut ed, 4.0), Out::Done | Out::Exit));
    let mut e = Edit3d::default();
    e.set_sel(&mut ed, vec![Target::new(Cat::Wall, w)]);
    e.commit_xform(&mut ed, Xform::Move(Vec3::Y * 4.0), true);
    assert_eq!((ed.walls.len(), ed.status.clone()), (n + 1, Some(crate::modify_tools::already_there())));
    e.commit_xform(&mut ed, Xform::Move(Vec3::Y * 8.0), true);
    assert_eq!(ed.walls.len(), n + 2, "{:?}", ed.status);
    assert!(matches!(plan(&mut ed, 8.0), Out::Refused(_)));
}

/// A copy the level above refuses names its own reason each time, and is not counted as laid.
#[test]
fn a_refused_copy_to_another_level_says_why_each_time() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (6.0, 0.0));
    let spec = ddc_model::OpeningSpec { along: 2.0, width: 1.2, sill: 0.9, height: 1.4, kind: "window".into() };
    let o = t.m.add_opening(w, &spec).unwrap();
    let mut ed = Editor::new_in_memory().unwrap();
    ed.model = t.m;
    ed.reload().unwrap();
    let mut e = Edit3d::default();
    e.set_sel(&mut ed, vec![Target::new(Cat::Opening, o)]);
    let (h, steps) = (ed.model.content_hash().unwrap(), ed.undo_len());
    let up = Xform::Move(Vec3::Z * 3.0);
    for _ in 0..2 {
        ed.status = None;
        // there is no wall for it on that level
        e.commit_xform(&mut ed, up, true);
        let said = ed.status.clone().unwrap_or_default();
        assert!(said.contains(&crate::tr("clip.why.opening", &[])), "{said}");
        assert_eq!((ed.model.content_hash().unwrap(), ed.undo_len()), (h, steps));
    }
    // with its wall it goes
    e.set_sel(&mut ed, vec![Target::new(Cat::Wall, w)]);
    e.commit_xform(&mut ed, up, true);
    assert_eq!(rows(&ed.model, "SELECT along FROM opening").len(), 2, "{:?}", ed.status);
}

/// The 3D view counts in short numbers; what is written is the number that was meant.
#[test]
fn a_copy_to_another_level_is_written_with_the_numbers_typed() {
    let mut t = base();
    let w = wall(&mut t, (0.0, 0.0), (6.0, 0.0));
    let top = t.top;
    let ed = act(t.m, &[Target::new(Cat::Wall, w)], Xform::Move(Vec3::new(1.234, 0.1, 3.0)), true);
    let at = rows(&ed.model, &format!("SELECT ax,ay,bx,by FROM wall WHERE level={top}"));
    let want = [1.234, 0.1, 7.234, 0.1];
    assert_eq!(at.len(), 1, "{:?}", ed.status);
    assert!(at[0].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12), "{at:?}");
}
