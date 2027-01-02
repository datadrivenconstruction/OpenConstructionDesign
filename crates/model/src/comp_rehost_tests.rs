// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! "Change host" against places and volumes worked out by hand.

use rusqlite::types::Value;

use crate::modify::Target;
use crate::{
    CeilingSpec, CompHost, CompSpec, Error, FieldErr, LayerSpec, Model, RoofKind, RoofSpec, SlabSpec, Swing, TagHost, WallSpec,
};

/// Wall `a` 0.2 m thick runs along +x at y = 0, `b` 0.3 m thick along -x at y = 5, from x = 8 to
/// 0; `stub` is 0.8 m long. A floor 0.2 m thick (x to 4), a ceiling at 2.7 m, and at 6 m a roof
/// that rises along +y at 30 degrees.
struct House {
    m: Model,
    level: i64,
    a: i64,
    b: i64,
    stub: i64,
    floor: i64,
    ceiling: i64,
    roof: i64,
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a}, not {b}");
}

fn house(path: &str) -> House {
    let mut m = Model::open(path).unwrap();
    let level = m.add_level("L1", 0.0).unwrap();
    let top = m.add_level("Roof", 6.0).unwrap();
    let layer = |thickness| [LayerSpec { material: "Brick".into(), thickness }];
    let (thin, thick) = (m.add_wall_type("W200", &layer(0.2)).unwrap(), m.add_wall_type("W300", &layer(0.3)).unwrap());
    let wall = |a, b, wall_type| WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
    let mut put = |s: WallSpec| m.add_walls_bound(&[s], &[0.0]).unwrap()[0];
    let a = put(wall((0.0, 0.0), (8.0, 0.0), thin));
    let b = put(wall((8.0, 5.0), (0.0, 5.0), thick));
    let stub = put(wall((20.0, 0.0), (20.8, 0.0), thin));
    let slab_type = m.add_slab_type("Deck", &layer(0.2)).unwrap();
    let ring = |x: f64| vec![(0.0, 0.0), (x, 0.0), (x, 8.0), (0.0, 8.0)];
    let floor = m.add_slab(&SlabSpec { level, slab_type, offset: 0.0, outer: ring(4.0), holes: vec![] }).unwrap();
    let ceiling = m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.7, outer: ring(8.0), holes: vec![] }).unwrap();
    let kind = RoofKind::Footprint { ring: ring(10.0), slopes: vec![Some(30.0), None, None, None], mansard: None };
    let roof = m.add_roof(&RoofSpec { level: top, slab_type, offset: 0.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
    House { m, level, a, b, stub, floor, ceiling, roof }
}

fn family(m: &mut Model, json: &str) -> i64 {
    let p = crate::family_compose::prepare_text(json);
    assert!(p.ok(), "{}", p.problems_text());
    let f = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    m.comp_types(f).unwrap()[0].0
}

/// A box 0.4 x 0.2 x 0.3 m; with `void` a hole 1.0 x 0.8 m from 0.15 m under the surface.
fn boxed(m: &mut Model, name: &str, host: &str, void: bool) -> i64 {
    let hole = if void {
        r#"{"name":"Hole","extrude":{"rect":[-500,-400,500,400]},"z":[-150,50],"void":true,"cuts":["host"]},"#
    } else {
        ""
    };
    family(
        m,
        &format!(
            r#"{{"name":"{name}","category":"generic","host":"{host}","unit":"mm","params":[],
            "types":[{{"name":"Std","values":{{}}}}],"forms":[{hole}
            {{"name":"Body","extrude":{{"rect":[-200,-100,200,100]}},"z":[0,300],"material":"Steel"}}]}}"#
        ),
    )
}

/// A 1.0 x 1.5 m window on a sill of 0.9 m.
fn window(m: &mut Model) -> i64 {
    family(
        m,
        r#"{"name":"Window","category":"window","host":"wall","unit":"mm","params":[
        {"name":"Width","type":"length","default":1000},{"name":"Height","type":"length","default":1500},
        {"name":"Sill","type":"length","default":900}],"types":[{"name":"Std","values":{}}],"forms":[
        {"name":"Opening","extrude":{"rect":[-500,0,500,1500]},"z":[-100,100],"dir":"y","void":true},
        {"name":"Frame","extrude":{"rect":["-Width/2",-30,"Width/2",30]},"z":[0,60],"material":"Wood"}]}"#,
    )
}

impl House {
    fn put(&mut self, ctype: i64, at: (f64, f64, f64), host: CompHost) -> i64 {
        let mut s = CompSpec::at(self.level, ctype, at.0, at.1);
        (s.at, s.host) = (at, host);
        self.m.add_component(&s).unwrap()
    }

    fn matrix(&self, c: i64) -> [f64; 12] {
        self.m.component_quantities(c).unwrap().placement.matrix()
    }

    fn stands(&self, c: i64, at: (f64, f64, f64), what: &str) {
        let m = self.matrix(c);
        for (got, want) in [(m[3], at.0), (m[7], at.1), (m[11], at.2)] {
            near(got, want, 1e-6, what);
        }
    }

    fn wall(&self, w: i64) -> f64 {
        self.m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap()
    }

    fn slab(&self) -> f64 {
        self.m.sql().query_row("SELECT SUM(volume) FROM slab_qty WHERE slab=?1", [self.floor], |r| r.get(0)).unwrap()
    }

    fn roof_body(&self) -> f64 {
        self.m.roof_mesh_open(self.roof).unwrap().volume().abs()
    }

    fn wall_of(&self, o: i64) -> (i64, f64) {
        self.m.sql().query_row("SELECT wall, along FROM opening WHERE id=?1", [o], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    }

    fn reader(&self) -> i64 {
        self.m.sql().query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'", [], |r| r.get(0)).unwrap()
    }
}

#[test]
fn one_element_goes_through_every_kind_of_host_and_stays_the_same() {
    let mut s = house(":memory:");
    let t = boxed(&mut s.m, "Plug", "face", false);
    let c = s.put(t, (2.0, 0.1, 1.0), CompHost::Wall(s.a));
    s.m.set_prop("comp", c, "mark", Some((Value::Text("P7".into()), ""))).unwrap();
    s.stands(c, (2.0, 0.1, 1.0), "on the left face of a");
    let faces = |s: &House| (s.matrix(c)[1], s.matrix(c)[5]);
    let front = faces(&s);

    // b runs the other way: the face towards +y is its right one, 0.15 off the axis
    s.m.rehost_component(c, CompHost::Wall(s.b), None).unwrap();
    s.stands(c, (2.0, 5.15, 1.0), "on b");
    let spec = s.m.component(c).unwrap();
    near(spec.at.0, 6.0, 1e-9, "along b");
    near(spec.at.1, -0.15, 1e-9, "right face of b");
    let now = faces(&s);
    near(now.0, front.0, 1e-9, "faces the same way, x");
    near(now.1, front.1, 1e-9, "faces the same way, y");

    s.m.rehost_component(c, CompHost::Floor(s.floor), None).unwrap();
    s.stands(c, (2.0, 5.15, 0.0), "on the floor");
    s.m.rehost_component(c, CompHost::Ceiling(s.ceiling), None).unwrap();
    s.stands(c, (2.0, 5.15, 2.7), "under the ceiling");

    // the slope: 30 degrees, up along +y
    let z = s.m.roof_seat(s.roof, 2.0, 0.0).unwrap().z + 5.15 * 30f64.to_radians().tan();
    s.m.rehost_component(c, CompHost::roof(s.roof), None).unwrap();
    s.stands(c, (2.0, 5.15, z), "on the roof");
    let on_roof = s.matrix(c);
    near(on_roof[6], -0.5, 1e-6, "lies in the slope");

    // off every host it does not move at all
    s.m.rehost_component(c, CompHost::None, None).unwrap();
    for (a, b) in s.matrix(c).iter().zip(on_roof) {
        near(*a, b, 1e-6, "free");
    }

    assert_eq!(s.m.components(None).unwrap(), vec![c]);
    let end = s.m.component(c).unwrap();
    assert_eq!((end.ctype, end.values), (spec.ctype, spec.values));
    let mark = s.m.props("comp", c).unwrap().into_iter().find(|p| p.0 == "mark").map(|p| p.1);
    assert_eq!(mark, Some(Value::Text("P7".into())));
    assert!(s.m.check_integrity().unwrap().is_empty());
}

#[test]
fn a_ceiling_moved_to_another_level_takes_what_hangs_from_it() {
    let mut s = house(":memory:");
    let t = boxed(&mut s.m, "Plug", "face", false);
    // a hung element's z is its distance off the face
    let c = s.put(t, (2.0, 3.0, 0.0), CompHost::Ceiling(s.ceiling));
    let top: i64 = s.m.sql().query_row("SELECT id FROM level WHERE name='Roof'", [], |r| r.get(0)).unwrap();
    let slab_type = s.m.add_slab_type("Lid", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
    let outer = vec![(0.0, 0.0), (8.0, 0.0), (8.0, 8.0), (0.0, 8.0)];
    let moved = CeilingSpec { level: top, slab_type, height: 2.7, outer, holes: vec![] };
    s.m.update_ceiling(s.ceiling, &moved).unwrap();
    assert_eq!(s.m.component(c).unwrap().level, top);
    s.stands(c, (2.0, 3.0, 8.7), "under the moved ceiling");
    s.m.undo().unwrap();
    assert_eq!(s.m.component(c).unwrap().level, s.level);
}

#[test]
fn an_element_past_the_edge_goes_to_the_nearest_place_and_a_named_point_wins() {
    let mut s = house(":memory:");
    let t = boxed(&mut s.m, "Plug", "face", false);
    let c = s.put(t, (6.0, 3.0, 2.0), CompHost::None);
    s.m.rehost_component(c, CompHost::Floor(s.floor), None).unwrap();
    let at = s.m.component(c).unwrap().at;
    assert!(at.0 <= 4.0 + 1e-9 && (at.0 - 4.0).hypot(at.1 - 3.0) < 0.011, "{at:?}");
    // the same host with a point is a move
    s.m.rehost_component(c, CompHost::Floor(s.floor), Some((1.0, 2.0))).unwrap();
    s.stands(c, (1.0, 2.0, 0.0), "at the point");
    // beside a, on its right: that face, and the height it had
    let d = s.put(t, (3.0, -1.0, 1.2), CompHost::None);
    s.m.rehost_component(d, CompHost::Wall(s.a), None).unwrap();
    s.stands(d, (3.0, -0.1, 1.2), "right face of a");
}

#[test]
fn a_window_goes_to_another_wall_with_its_hole_and_one_undo_brings_it_back() {
    let mut s = house(":memory:");
    let t = window(&mut s.m);
    let (full_a, full_b) = (s.wall(s.a), s.wall(s.b));
    let swing = Swing { side: false, hinge: false };
    let (o, c) = s.m.add_opening_component(s.a, t, 3.0, swing).unwrap();
    s.m.set_mark(TagHost::Opening(o), "W7").unwrap();
    let front = (s.matrix(c)[1], s.matrix(c)[5]);
    near(full_a - s.wall(s.a), 1.0 * 1.5 * 0.2, 1e-6, "hole in a");
    let before = s.m.content_hash().unwrap();

    s.m.rehost_opening(o, s.b, None).unwrap();
    near(s.wall(s.a), full_a, 1e-9, "a is whole again");
    near(full_b - s.wall(s.b), 1.0 * 1.5 * 0.3, 1e-6, "hole in b");
    // x = 3 is 5 m along b; the hole starts half its width before
    assert_eq!(s.wall_of(o).0, s.b);
    near(s.wall_of(o).1, 4.5, 1e-6, "along b");
    assert_eq!(s.m.opening_component(o).unwrap(), Some(c));
    let spec = s.m.component(c).unwrap();
    assert_eq!((spec.host, spec.ctype), (CompHost::Wall(s.b), t));
    assert_eq!(s.m.mark(TagHost::Opening(o)).unwrap(), "W7");
    // b runs the other way, so it is turned in it and looks where it did
    assert_eq!(s.m.opening_swing(o).unwrap(), Swing { side: true, hinge: true });
    near(s.matrix(c)[1], front.0, 1e-9, "looks the same way, x");
    near(s.matrix(c)[5], front.1, 1e-9, "looks the same way, y");
    assert!(s.m.check_integrity().unwrap().is_empty());

    s.m.undo().unwrap();
    assert_eq!(s.m.content_hash().unwrap(), before);
    near(full_a - s.wall(s.a), 1.0 * 1.5 * 0.2, 1e-6, "hole in a, undone");
    near(s.wall(s.b), full_b, 1e-9, "b, undone");

    // the component of the opening is the same request
    s.m.rehost_component(c, CompHost::Wall(s.b), None).unwrap();
    assert_eq!(s.wall_of(o).0, s.b);
}

#[test]
fn a_void_leaves_the_old_host_and_cuts_the_new_one() {
    let mut s = house(":memory:");
    let t = boxed(&mut s.m, "Hatch", "floor", true);
    let (slab, roof) = (s.slab(), s.roof_body());
    let c = s.put(t, (2.0, 4.0, 0.0), CompHost::Floor(s.floor));
    assert!(s.slab() < slab - 0.01, "the floor is cut");
    let (before, cut) = (s.m.content_hash().unwrap(), s.slab());
    s.m.rehost_component(c, CompHost::roof(s.roof), None).unwrap();
    near(s.slab(), slab, 1e-9, "the floor is whole again");
    near(roof - s.roof_body(), 1.0 * 0.8 * 0.2, 1e-4, "hole in the roof");
    s.m.undo().unwrap();
    assert_eq!(s.m.content_hash().unwrap(), before);
    near(s.slab(), cut, 1e-9, "the floor, undone");
    near(s.roof_body(), roof, 1e-9, "the roof, undone");
}

#[test]
fn an_unsuitable_host_says_why_and_changes_nothing() {
    let mut s = house(":memory:");
    let (hatch, win) = (boxed(&mut s.m, "Hatch", "floor", false), window(&mut s.m));
    let c = s.put(hatch, (2.0, 4.0, 0.0), CompHost::Floor(s.floor));
    let (o, w) = s.m.add_opening_component(s.a, win, 3.0, Swing::default()).unwrap();
    let before = s.m.content_hash().unwrap();
    let kind = |e: Option<Error>| match e {
        Some(Error::Field(FieldErr::HostKind { family, takes })) => (family, takes),
        e => panic!("{e:?}"),
    };
    let same = |e: Option<Error>| matches!(e, Some(Error::Field(FieldErr::HostSame)));
    assert_eq!(kind(s.m.rehost_refusal(c, CompHost::Wall(s.a))), ("Hatch".to_string(), "floor"));
    assert_eq!(kind(s.m.rehost_component(c, CompHost::Wall(s.a), None).err()), ("Hatch".to_string(), "floor"));
    assert_eq!(kind(s.m.rehost_refusal(w, CompHost::roof(s.roof))), ("Window".to_string(), "wall"));
    assert_eq!(kind(s.m.rehost_component(w, CompHost::roof(s.roof), None).err()), ("Window".to_string(), "wall"));
    assert!(same(s.m.rehost_refusal(c, CompHost::Floor(s.floor))));
    assert!(same(s.m.rehost_opening_refusal(o, s.a)));
    // 0.8 m of wall for a window 1 m wide
    assert!(s.m.rehost_opening_refusal(o, s.stub).is_some());
    assert!(s.m.rehost_opening(o, s.stub, None).is_err());
    assert!(s.m.rehost_component(c, CompHost::roof(9999), None).is_err());
    assert_eq!(s.m.content_hash().unwrap(), before);
    assert!(s.m.rehost_refusal(c, CompHost::roof(s.roof)).is_none());
}

#[test]
fn a_window_does_not_land_on_another_one() {
    let mut s = house(":memory:");
    let t = window(&mut s.m);
    let (o, _) = s.m.add_opening_component(s.a, t, 3.0, Swing::default()).unwrap();
    s.m.add_opening_component(s.b, t, 5.2, Swing::default()).unwrap();
    let before = s.m.content_hash().unwrap();
    assert!(s.m.rehost_opening(o, s.b, None).is_err());
    assert_eq!(s.m.content_hash().unwrap(), before);
    s.m.rehost_opening(o, s.b, Some((6.0, 5.0))).unwrap();
    near(s.wall_of(o).1, 1.5, 1e-6, "at the point named");
}

#[test]
fn a_dimension_of_the_window_goes_along_with_it() {
    use crate::{DimKind, DimRef, DimSpec};
    let mut s = house(":memory:");
    let t = window(&mut s.m);
    let (o, _) = s.m.add_opening_component(s.a, t, 3.0, Swing::default()).unwrap();
    let edge = |edge| DimRef::OpeningEdge { opening: o, edge, face: 0 };
    let dim = DimSpec {
        level: s.level,
        kind: DimKind::Linear,
        refs: vec![edge(0), edge(1)],
        dir: (0.0, 0.0),
        side: 1.0,
        offset: 0.5,
        tier: -1,
        auto: false,
    };
    let d = s.m.add_dims(&[dim.clone()]).unwrap();
    s.m.rehost_opening(o, s.b, None).unwrap();
    // it still measures the same window: a second one like it can be drawn there
    s.m.add_dims(&[dim]).unwrap();
    let n: i64 = s.m.sql().query_row("SELECT COUNT(*) FROM dim WHERE id=?1", [d[0]], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn a_window_of_a_group_stays_with_the_walls_of_the_group() {
    let mut s = house(":memory:");
    let t = window(&mut s.m);
    let (o, c) = s.m.add_opening_component(s.a, t, 3.0, Swing::default()).unwrap();
    s.m.group_create("G", &[("wall", s.a), ("opening", o), ("comp", c)]).unwrap();
    let before = s.m.content_hash().unwrap();
    let why = s.m.rehost_opening_refusal(o, s.b);
    assert!(matches!(why, Some(Error::Field(FieldErr::HostGroup))), "{why:?}");
    assert!(s.m.rehost_opening(o, s.b, None).is_err());
    assert_eq!(s.m.content_hash().unwrap(), before);
}

#[test]
fn after_the_change_it_goes_with_the_new_host_only() {
    let mut s = house(":memory:");
    let (plug, win) = (boxed(&mut s.m, "Plug", "face", false), window(&mut s.m));
    let c = s.put(plug, (1.0, 0.1, 1.0), CompHost::Wall(s.a));
    let (o, w) = s.m.add_opening_component(s.a, win, 4.0, Swing::default()).unwrap();
    s.m.rehost_component(c, CompHost::Wall(s.b), None).unwrap();
    s.m.rehost_opening(o, s.b, None).unwrap();
    let (at, sash) = (s.matrix(c), s.matrix(w));

    s.m.move_elements(&[Target::Wall(s.a)], (0.0, -1.0)).unwrap();
    assert_eq!((s.matrix(c), s.matrix(w)), (at, sash), "the old wall moves alone");
    s.m.move_elements(&[Target::Wall(s.b)], (0.0, 1.0)).unwrap();
    near(s.matrix(c)[7], at[7] + 1.0, 1e-6, "with the new wall");
    near(s.matrix(w)[7], sash[7] + 1.0, 1e-6, "the window too");

    let made = s.m.copy_elements(&[Target::Wall(s.b)], &[(0.0, 10.0)]).unwrap();
    let copy = made.iter().find_map(|t| if let Target::Wall(w) = t { Some(*w) } else { None }).unwrap();
    let on = |s: &House, w: i64| {
        let all = s.m.components(None).unwrap();
        all.into_iter().filter(|c| s.m.component(*c).unwrap().host == CompHost::Wall(w)).count()
    };
    assert_eq!((on(&s, s.a), on(&s, s.b), on(&s, copy)), (0, 2, 2));

    s.m.delete_wall(s.a).unwrap();
    assert_eq!(on(&s, s.b), 2, "nothing goes with the old wall");
    s.m.delete_wall(s.b).unwrap();
    assert!(s.m.component(c).is_err() && s.m.component(w).is_err());
    s.m.undo().unwrap();
    assert_eq!(on(&s, s.b), 2);
    assert!(s.m.check_integrity().unwrap().is_empty());
}

#[test]
fn a_saved_project_opens_the_same_and_walls_and_floors_ask_for_no_newer_program() {
    let path = std::env::temp_dir().join(format!("ddc_rehost_{}.ddc", std::process::id()));
    let p = path.to_str().unwrap().to_string();
    let _ = std::fs::remove_file(&p);
    let mut s = house(&p);
    let (plug, win) = (boxed(&mut s.m, "Plug", "face", false), window(&mut s.m));
    let c = s.put(plug, (2.0, 0.1, 1.0), CompHost::Wall(s.a));
    let (o, w) = s.m.add_opening_component(s.a, win, 4.0, Swing::default()).unwrap();
    let reader = s.reader();
    s.m.rehost_component(c, CompHost::Floor(s.floor), None).unwrap();
    s.m.rehost_opening(o, s.b, None).unwrap();
    assert_eq!(s.reader(), reader);
    let read = |m: &Model| {
        let at = |c: i64| (m.component(c).unwrap(), m.component_quantities(c).unwrap().placement.matrix());
        (m.content_hash().unwrap(), at(c), at(w), m.opening_component(o).unwrap())
    };
    let was = read(&s.m);
    drop(s);
    let m = Model::open(&p).unwrap();
    assert_eq!(read(&m), was);
    drop(m);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn the_overlaps_of_a_window_stay_at_their_jambs_in_a_wall_that_runs_the_other_way() {
    let mut s = house(":memory:");
    let t = window(&mut s.m);
    let (o, _) = s.m.add_opening_component(s.a, t, 3.0, Swing { side: false, hinge: false }).unwrap();
    let laps = |start, end| crate::Laps { start, end, top: 0.05, bottom: 0.0 };
    let r = crate::OpeningReveal { from: Some(crate::DepthFrom::Axis), offset: 0.0, laps: laps(0.02, 0.06) };
    s.m.sql().execute("UPDATE opening SET reveal=?2 WHERE id=?1", rusqlite::params![o, r.text()]).unwrap();
    let before = s.m.content_hash().unwrap();
    s.m.rehost_opening(o, s.b, None).unwrap();
    assert_eq!(s.m.opening_reveal(o).unwrap().unwrap().laps, laps(0.06, 0.02));
    s.m.rehost_opening(o, s.a, None).unwrap();
    assert_eq!(s.m.opening_reveal(o).unwrap().unwrap().laps, laps(0.02, 0.06));
    s.m.undo().unwrap();
    s.m.undo().unwrap();
    assert_eq!(s.m.content_hash().unwrap(), before);
}
