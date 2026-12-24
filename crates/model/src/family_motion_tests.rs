// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use std::io::Write as _;

use ddc_geom::component::joint::JointKind;

use crate::{CompHost, CompSpec, LayerSpec, Model, SwingFound, WallSpec, SWING_TEST};

const DOOR: &str = "ddcf 4
family Swing door
category door
host wall
param Width length type 900mm
extrude Leaf rect(0, 0, Width, 40mm) z(10mm, 2100mm)
extrude Cut void rect(0, -200mm, Width, 200mm) z(0, 2100mm)
joint Swing hinge moves(Leaf) at(0, 0, 0) dir(z) range(0deg, 90deg)
type \"Standard\"
";

const ROD: &str = "family Rod
extrude Rod circle(0, 0, 2mm) z(0, 2000mm)
type \"Standard\"
";

struct World {
    m: Model,
    level: i64,
    door: i64,
    rod: i64,
    wall_type: i64,
}

fn world() -> World {
    let mut m = Model::open(":memory:").unwrap();
    let level = m.add_level("L0", 0.0).unwrap();
    let wall_type = m
        .add_wall_type("W200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }])
        .unwrap();
    let door = m.load_family(DOOR).unwrap();
    let door = m.comp_types(door).unwrap()[0].0;
    let rod = m.load_family(ROD).unwrap();
    let rod = m.comp_types(rod).unwrap()[0].0;
    World { m, level, door, rod, wall_type }
}

impl World {
    fn wall(&mut self, y: f64, len: f64) -> i64 {
        let spec = WallSpec { a: (0.0, y), b: (len, y), level: self.level, base_offset: 0.0, height: 3.0, wall_type: self.wall_type, offset0: None };
        self.m.add_wall(&spec).unwrap()
    }

    /// A door `along` the wall, its hinge face 100 mm to the left of the axis (the wall face).
    fn door(&mut self, wall: i64, along: f64) -> i64 {
        let mut s = CompSpec::at(self.level, self.door, along, 0.1);
        s.host = CompHost::Wall(wall);
        self.m.add_component(&s).unwrap()
    }

    fn rod(&mut self, x: f64, y: f64) -> i64 {
        self.m.add_component(&CompSpec::at(self.level, self.rod, x, y)).unwrap()
    }
}

#[test]
fn swing_reports_the_angle_of_first_contact_and_the_clash_entry() {
    let mut w = world();
    let wall = w.wall(0.0, 6.0);
    let door = w.door(wall, 1.0);
    let free = w.m.swing_input(None).unwrap().run(&|_, _| true);
    assert_eq!(free.len(), 1, "{free:?}");
    assert!(!free[0].blocked(), "{free:?}");
    let width = free[0].clear_width.unwrap();
    assert!((0.85..=0.9).contains(&width), "{width}");
    // a 4 mm rod on the arc of radius 0.85 at 64 degrees from the wall
    let (s, c) = 64f64.to_radians().sin_cos();
    let rod = w.rod(1.0 + 0.85 * c, 0.1 + 0.85 * s);
    let found = w.m.swing_input(None).unwrap().run(&|_, _| true);
    let reached = found[0].reached.to_degrees();
    assert!((59.0..62.0).contains(&reached), "{reached}");
    assert_eq!(found[0].hits[0].0, ("comp".to_string(), rod));
    assert_eq!(w.m.swing_record(&found).unwrap(), 1);
    let items = w.m.clash_items().unwrap();
    let item = items.iter().find(|i| i.test == SWING_TEST).unwrap();
    assert!([item.a.1, item.b.1].contains(&door), "{item:?}");
    assert!(item.comment.starts_with("Swing ") && item.comment.ends_with("°/90°"), "{}", item.comment);
}

#[test]
fn swing_run_that_stopped_resolves_nothing_it_did_not_reach() {
    let mut w = world();
    let wall = w.wall(0.0, 6.0);
    w.door(wall, 1.0);
    let (s, c) = 64f64.to_radians().sin_cos();
    w.rod(1.0 + 0.85 * c, 0.1 + 0.85 * s);
    let found = w.m.swing_input(None).unwrap().run(&|_, _| true);
    w.m.swing_record(&found).unwrap();
    let none = w.m.swing_input(None).unwrap().run(&|_, _| false);
    assert!(none.is_empty());
    w.m.swing_record(&none).unwrap();
    let items = w.m.clash_items().unwrap();
    assert!(items.iter().any(|i| i.test == SWING_TEST && i.present), "{items:?}");
}

#[test]
fn swing_does_not_change_quantities_until_a_person_sets_the_position() {
    let mut w = world();
    let wall = w.wall(0.0, 6.0);
    let door = w.door(wall, 1.0);
    let shut = w.m.component_scene_of(ddc_geom::component::Lod::Fine, &[door].into_iter().collect()).unwrap();
    w.m.swing_input(None).unwrap().run(&|_, _| true);
    let after = w.m.component_scene_of(ddc_geom::component::Lod::Fine, &[door].into_iter().collect()).unwrap();
    assert_eq!(shut.meshes[0].positions, after.meshes[0].positions);
}

impl World {
    fn run_check(&mut self, only: Option<&[i64]>, go: &dyn Fn(usize, usize) -> bool) {
        let mark = self.m.swing_mark().unwrap();
        let found = self.m.swing_input(only).unwrap().run(go);
        self.m.swing_record(&found).unwrap();
        self.m.swing_checked(mark, &found);
    }

    fn left(&self) -> Vec<i64> {
        self.m.swing_unchecked().unwrap().iter().map(|u| u.comp).collect()
    }

    fn two_doors() -> (World, i64, i64, i64) {
        let mut w = world();
        let wall = w.wall(0.0, 6.0);
        let (a, b) = (w.door(wall, 1.0), w.door(wall, 3.0));
        (w, wall, a, b)
    }
}

#[test]
fn gathering_the_parts_names_its_steps_and_stops_in_each() {
    let (w, ..) = World::two_doors();
    let calls = std::cell::RefCell::new(vec![]);
    w.m.swing_input_with(None, &|stage, done, of| {
        calls.borrow_mut().push((stage, done, of));
        true
    })
    .unwrap();
    assert_eq!(
        *calls.borrow(),
        [
            ("job.stage.plan", 0, 2),
            ("job.stage.plan", 1, 2),
            ("job.stage.meshes", 0, 0),
            ("job.stage.kernel", 0, 0),
            ("job.stage.kernel", 0, 2),
            ("job.stage.kernel", 1, 2),
        ]
    );
    for stop in 0..6 {
        let n = std::cell::Cell::new(0);
        let r = w.m.swing_input_with(None, &|_, _, _| n.replace(n.get() + 1) < stop);
        assert!(matches!(r, Err(crate::Error::Cancelled)), "{stop}");
        assert_eq!(n.get(), stop + 1, "nothing runs after the cancel");
    }
}

#[test]
fn a_part_with_one_way_unfollowed_keeps_what_the_other_way_met() {
    let (w, _, a, b) = World::two_doors();
    let mark = w.m.swing_mark().unwrap();
    let way = |hits, unchecked| SwingFound { comp: a, joint: "Swing".into(), kind: JointKind::Hinge, level: None, rest: 0.0, end: 1.0, reached: 0.5, hits, clear_width: None, unchecked };
    w.m.swing_checked(mark, &[way(vec![(("comp".to_string(), b), 0.5, [0.0; 3])], false), way(vec![], true)]);
    assert_eq!(w.m.swing_blocked().unwrap().len(), 1);
    assert_eq!(w.left(), [a, b]);
}

#[test]
fn a_cancelled_path_check_leaves_every_part_not_checked() {
    let (mut w, _, a, b) = World::two_doors();
    w.run_check(None, &|_, _| false);
    assert_eq!(w.left(), [a, b]);
}

#[test]
fn a_path_check_stopped_half_way_leaves_the_rest_not_checked() {
    let (mut w, _, _, b) = World::two_doors();
    w.run_check(None, &|done, _| done < 1);
    assert_eq!(w.left(), [b]);
}

#[test]
fn a_part_left_out_of_a_path_check_stays_not_checked() {
    let (mut w, _, a, b) = World::two_doors();
    w.run_check(Some(&[b]), &|_, _| true);
    assert_eq!(w.left(), [a]);
}

#[test]
fn a_part_added_after_a_path_check_and_every_edit_are_not_checked() {
    let (mut w, wall, a, b) = World::two_doors();
    w.run_check(None, &|_, _| true);
    assert!(w.left().is_empty());
    let c = w.door(wall, 4.5);
    // what surrounds the old ones changed too
    assert_eq!(w.left(), [a, b, c]);
}

/// Time on a floor of doors; the figure goes to the log past the test capture.
#[test]
fn swing_of_four_hundred_doors() {
    let mut w = world();
    let mut doors = 0;
    for row in 0..20 {
        let y = row as f64 * 3.0;
        let wall = w.wall(y, 30.0);
        for k in 0..20 {
            w.door(wall, 0.2 + k as f64 * 1.4);
            doors += 1;
        }
        w.rod(0.6, y + 0.6);
    }
    let t = web_time::Instant::now();
    let input = w.m.swing_input(None).unwrap();
    let prepared = t.elapsed();
    let found = input.run(&|_, _| true);
    let all = t.elapsed();
    let blocked = found.iter().filter(|f| f.blocked()).count();
    let _ = writeln!(std::io::stderr(), "SWING-TIME doors={doors} blocked={blocked} prepare={prepared:?} total={all:?}");
    assert_eq!(found.len(), doors);
    assert_eq!(blocked, 20);
}

#[test]
fn a_position_set_on_a_part_is_one_step_and_leaves_its_twin_drawn() {
    let (mut w, _, a, b) = World::two_doors();
    let open = 90f64.to_radians();
    w.m.comp_set_joints(a, &[("Swing".into(), open)]).unwrap();
    let saved = |w: &World, id| w.m.comp_motion(id).unwrap().unwrap().saved;
    let s = saved(&w, a);
    assert!(s.len() == 1 && s[0].0 == "Swing" && (s[0].1 - open).abs() < 1e-9, "{s:?}");
    assert!(saved(&w, b).is_empty());
    // what a preview starts from is the drawn shape, not the saved one
    let (pa, pb) = (w.m.comp_motion(a).unwrap().unwrap(), w.m.comp_motion(b).unwrap().unwrap());
    assert_eq!(pa.drawn.mesh.positions, pb.drawn.mesh.positions);
    w.m.undo().unwrap();
    assert!(saved(&w, a).is_empty());
}

#[test]
fn contacts_of_a_part_are_known_only_until_the_model_changes() {
    let (mut w, _, a, _) = World::two_doors();
    assert_eq!(w.m.swing_contacts(a).unwrap(), None);
    let (s, c) = 64f64.to_radians().sin_cos();
    let rod = w.rod(1.0 + 0.85 * c, 0.1 + 0.85 * s);
    w.run_check(None, &|_, _| true);
    let found = w.m.swing_contacts(a).unwrap().unwrap();
    assert!(found.whole);
    let (joint, rest, key, at, end) = found.ways.first().unwrap();
    assert_eq!((joint.as_str(), *rest, key.1), ("Swing", 0.0, rod));
    assert!((end.to_degrees() - 90.0).abs() < 1e-6, "{}", end.to_degrees());
    assert!((55.0..=66.0).contains(&at.to_degrees()), "{}", at.to_degrees());
    w.rod(5.0, 5.0);
    assert_eq!(w.m.swing_contacts(a).unwrap(), None);
}
