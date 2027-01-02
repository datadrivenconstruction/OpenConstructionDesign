// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Components on a roof, against values worked out by hand: a slope of 30 degrees that rises along
//! +y, its boards 0.2 m thick, so a surface `y * tan 30` over its eave.

use crate::modify::Target;
use crate::{CompHost, CompSpec, LayerSpec, Model, RoofKind, RoofSpec};

const T: f64 = 0.2;

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a}, not {b}");
}

/// (cos, sin, tan) of the slope.
fn slope() -> (f64, f64, f64) {
    let a = 30f64.to_radians();
    (a.cos(), a.sin(), a.tan())
}

fn spec(level: i64, slab_type: i64, slope: f64) -> RoofSpec {
    RoofSpec {
        level,
        slab_type,
        offset: 0.0,
        overhang: 0.0,
        fascia: 0.0,
        kind: RoofKind::Footprint {
            ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)],
            slopes: vec![Some(slope), None, None, None],
            mansard: None,
        },
    }
}

struct Shed {
    m: Model,
    level: i64,
    stype: i64,
    roof: i64,
}

fn shed(path: &str) -> Shed {
    let mut m = Model::open(path).unwrap();
    let level = m.add_level("Roof", 6.0).unwrap();
    let stype = m.add_slab_type("Boards", &[LayerSpec { material: "Wood".into(), thickness: T }]).unwrap();
    let roof = m.add_roof(&spec(level, stype, 30.0)).unwrap();
    Shed { m, level, stype, roof }
}

/// A box 1 m along the eaves, 0.8 m up the slope and 0.3 m high; its void, if any, from `void`
/// below the surface to 0.05 m above it.
fn family(m: &mut Model, name: &str, host: &str, plumb: bool, void: Option<f64>) -> i64 {
    let hole = void.map_or(String::new(), |d| {
        format!(r#"{{"name":"Hole","extrude":{{"rect":[-500,-400,500,400]}},"z":[{},50],"void":true,"cuts":["host"]}},"#, -d * 1000.0)
    });
    let def = format!(
        r#"{{"name":"{name}","category":"generic","host":"{host}","plumb":{plumb},"unit":"mm","params":[],
        "types":[{{"name":"Std","values":{{}}}}],"forms":[{hole}
        {{"name":"Body","extrude":{{"rect":[-500,-400,500,400]}},"z":[0,300],"material":"Steel"}}]}}"#
    );
    let p = crate::family_compose::prepare_text(&def);
    assert!(p.ok(), "{}", p.problems_text());
    let f = m.define_family_json(&p.def.to_string()).unwrap().unwrap().0;
    m.comp_types(f).unwrap()[0].0
}

impl Shed {
    fn put(&mut self, ctype: i64, x: f64, y: f64) -> i64 {
        let mut s = CompSpec::at(self.level, ctype, x, y);
        s.host = CompHost::roof(self.roof);
        self.m.add_component(&s).unwrap()
    }

    fn matrix(&self, c: i64) -> [f64; 12] {
        self.m.component_quantities(c).unwrap().placement.matrix()
    }

    fn body(&self) -> f64 {
        self.m.roof_mesh_open(self.roof).unwrap().volume().abs()
    }
}

/// The element's z axis is the normal of the slope and its foot is on the surface over (x, y).
fn lies(s: &Shed, c: i64, (x, y): (f64, f64), z: f64, normal: (f64, f64, f64), what: &str) {
    let m = s.matrix(c);
    for (got, want) in [(m[3], x), (m[7], y), (m[11], z), (m[2], normal.0), (m[6], normal.1), (m[10], normal.2)] {
        near(got, want, 1e-6, what);
    }
}

#[test]
fn an_element_lies_in_the_slope_and_follows_the_roof() {
    let (cos, sin, tan) = slope();
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Panel", "none", false, None);
    let eave = s.m.roof_seat(s.roof, 5.0, 0.0).unwrap().z;
    let c = s.put(t, 5.0, 4.0);
    let up = (0.0, -sin, cos);
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, up, "placed");
    // x stays level along the eaves, y climbs the slope
    let m = s.matrix(c);
    near(m[0], 1.0, 1e-9, "x along the eaves");
    near(m[5], cos, 1e-9, "y in plan");
    near(m[9], sin, 1e-9, "y climbs");
    // the box: 0.8 m up the slope and 0.3 m off it, 0.4 * 2 * sin + 0.3 * cos high
    let b = s.m.component_quantities(c).unwrap().bbox;
    near(b[1].2 - b[0].2, 0.8 * sin + 0.3 * cos, 1e-4, "height of the box");

    // a steeper roof
    let steep = 45f64.to_radians();
    s.m.update_roof(s.roof, &spec(s.level, s.stype, 45.0)).unwrap();
    let e45 = s.m.roof_seat(s.roof, 5.0, 0.0).unwrap().z;
    lies(&s, c, (5.0, 4.0), e45 + 4.0, (0.0, -steep.sin(), steep.cos()), "steeper");
    s.m.undo().unwrap();
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, up, "steeper, undone");

    // the level goes up
    s.m.update_level(s.level, "Roof", 7.5).unwrap();
    lies(&s, c, (5.0, 4.0), eave + 1.5 + 4.0 * tan, up, "level raised");
    s.m.undo().unwrap();
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, up, "level raised, undone");
}

#[test]
fn an_element_goes_with_its_roof_when_the_roof_moves_turns_and_is_copied() {
    let (cos, sin, tan) = slope();
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Panel", "floor", false, None);
    let eave = s.m.roof_seat(s.roof, 5.0, 0.0).unwrap().z;
    let c = s.put(t, 5.0, 4.0);
    s.m.move_elements(&[Target::Roof(s.roof)], (2.0, -1.0)).unwrap();
    lies(&s, c, (7.0, 3.0), eave + 4.0 * tan, (0.0, -sin, cos), "moved");
    s.m.undo().unwrap();
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, (0.0, -sin, cos), "moved, undone");
    // a quarter turn about the origin: (x, y) goes to (-y, x), and so does the normal
    s.m.rotate_elements(&[Target::Roof(s.roof)], (0.0, 0.0), std::f64::consts::FRAC_PI_2, false).unwrap();
    lies(&s, c, (-4.0, 5.0), eave + 4.0 * tan, (sin, 0.0, cos), "turned");
    s.m.undo().unwrap();
    let made = s.m.copy_elements(&[Target::Roof(s.roof)], &[(20.0, 0.0)]).unwrap();
    let copy = made.iter().find_map(|t| if let Target::Roof(r) = t { Some(*r) } else { None }).unwrap();
    let on: Vec<i64> = s.m.components(None).unwrap().into_iter().filter(|k| *k != c).collect();
    assert_eq!(on.len(), 1, "one copy of the element");
    assert_eq!(s.m.component(on[0]).unwrap().host, CompHost::roof(copy));
    lies(&s, on[0], (25.0, 4.0), eave + 4.0 * tan, (0.0, -sin, cos), "copied");
}

/// Slopes of 30 degrees from y = 0 and y = 8 meet at y = 4. A lift by 0.5 m moves the foot of what
/// lies in the slope 0.5 sin 30 cos 30 = 0.2165 m uphill.
#[test]
fn a_lift_or_a_copy_up_stays_on_its_slope() {
    let mut s = shed(":memory:");
    let mut gable = spec(s.level, s.stype, 30.0);
    if let RoofKind::Footprint { slopes, .. } = &mut gable.kind {
        slopes[2] = Some(30.0);
    }
    s.m.update_roof(s.roof, &gable).unwrap();
    let t = family(&mut s.m, "Panel", "none", false, None);
    let [low, high, eave] = [3.0, 3.9, 0.1].map(|y| s.put(t, 5.0, y));
    let y = |m: &Model, c: i64| m.component(c).unwrap().at.1;
    s.m.lift_elements(&[Target::Component(low)], 0.5).unwrap();
    near(y(&s.m, low), 3.216506, 1e-6, "uphill");
    for (c, at, dz) in [(high, 3.9, 0.5), (eave, 0.1, -0.5)] {
        let e = s.m.lift_elements(&[Target::Component(c)], dz).unwrap_err();
        assert!(e.to_string().contains("e3d.err.off_slope"), "from y = {at}: {e}");
        near(y(&s.m, c), at, 1e-9, "it stays");
        let e = s.m.copy_elements_z(&[Target::Component(c)], &[(0.0, 0.0, dz)]).unwrap_err();
        assert!(e.to_string().contains("e3d.err.off_slope"), "copy from y = {at}: {e}");
    }
    assert_eq!(s.m.components(None).unwrap().len(), 3, "no copy was made");
}

#[test]
fn an_upright_element_stands_plumb_and_the_instance_overrules_its_family() {
    let (cos, sin, tan) = slope();
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Stack", "none", true, None);
    let eave = s.m.roof_seat(s.roof, 5.0, 0.0).unwrap().z;
    let c = s.put(t, 5.0, 4.0);
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, (0.0, 0.0, 1.0), "upright by its family");
    let mut spec = s.m.component(c).unwrap();
    spec.host = CompHost::Roof { id: s.roof, plumb: Some(false) };
    s.m.update_component(c, &spec).unwrap();
    lies(&s, c, (5.0, 4.0), eave + 4.0 * tan, (0.0, -sin, cos), "laid by its own word");
}

#[test]
fn a_void_cuts_the_roof_through_its_whole_thickness() {
    let (cos, ..) = slope();
    // 1.0 x 0.8 m: across the slab 0.8 * T, plumb through a slab T / cos high
    for (plumb, y, want) in [(false, 4.0, 0.8 * T), (true, 4.0, 0.8 * T / cos), (true, 0.6, 0.8 * T / cos)] {
        let mut s = shed(":memory:");
        // drawn 0.15 m deep: past the middle of the boards, short of their underside
        let t = family(&mut s.m, "Hatch", "floor", plumb, Some(0.15));
        let full = s.body();
        s.put(t, 5.0, y);
        near(full - s.body(), want, 1e-4, &format!("hole, plumb {plumb}, y {y}"));
        s.m.undo().unwrap();
        near(s.body(), full, 1e-9, "undone");
    }
    // a shallow recess stays one: 0.8 * 0.05
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Tray", "floor", false, Some(0.05));
    let full = s.body();
    s.put(t, 5.0, 4.0);
    near(full - s.body(), 0.8 * 0.05, 1e-4, "recess");
}

#[test]
fn deleting_the_roof_takes_its_elements_and_one_undo_brings_all_back() {
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Hatch", "floor", false, Some(0.15));
    let (a, b) = (s.put(t, 3.0, 4.0), s.put(t, 7.0, 4.0));
    let (at, body) = (s.matrix(a), s.body());
    let tag = s.m.tag_element(s.level, crate::TagHost::Comp(a), false).unwrap();
    let lost = s.m.annotations_of_deleted(&[("roof", s.roof)]).unwrap();
    assert_eq!(lost.iter().map(|l| (l.id, l.owner.1)).collect::<Vec<_>>(), vec![(tag, s.roof)]);
    s.m.delete_roof(s.roof).unwrap();
    assert!(s.m.components(None).unwrap().is_empty());
    s.m.undo().unwrap();
    assert_eq!(s.m.components(None).unwrap(), vec![a, b]);
    assert_eq!(s.matrix(a), at);
    near(s.body(), body, 1e-9, "holes are back");
    assert!(s.m.check_integrity().unwrap().is_empty());
}

#[test]
fn an_element_left_outside_by_an_edit_stays_and_is_named() {
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Panel", "none", false, None);
    let c = s.put(t, 8.0, 4.0);
    let named = |s: &Shed| s.m.cut_warnings().unwrap().iter().any(|w| w.table == "comp" && w.id == c);
    assert!(!named(&s));
    let mut half = spec(s.level, s.stype, 30.0);
    half.kind = RoofKind::Footprint {
        ring: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 8.0), (0.0, 8.0)],
        slopes: vec![Some(30.0), None, None, None],
        mansard: None,
    };
    s.m.update_roof(s.roof, &half).unwrap();
    assert_eq!(s.m.components(None).unwrap(), vec![c]);
    assert!(named(&s));
    s.m.undo().unwrap();
    assert!(!named(&s));
    // a new one is not placed past the edge
    let mut off = CompSpec::at(s.level, t, 12.0, 4.0);
    off.host = CompHost::roof(s.roof);
    assert!(s.m.add_component(&off).is_err());
}

#[test]
fn a_saved_project_opens_the_same_and_only_then_asks_for_a_newer_program() {
    let path = std::env::temp_dir().join(format!("ddc_roof_host_{}.ddc", std::process::id()));
    let p = path.to_str().unwrap().to_string();
    let _ = std::fs::remove_file(&p);
    let reader = |m: &Model| -> i64 {
        m.sql().query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'", [], |r| r.get(0)).unwrap()
    };
    let mut s = shed(&p);
    let t = family(&mut s.m, "Panel", "none", false, None);
    s.m.add_component(&CompSpec::at(s.level, t, 1.0, 1.0)).unwrap();
    assert!(reader(&s.m) < super::READER, "nothing on a roof yet");
    let c = s.put(t, 5.0, 4.0);
    assert_eq!(reader(&s.m), super::READER);
    let (at, host) = (s.matrix(c), s.m.component(c).unwrap());
    drop(s);
    let m = Model::open(&p).unwrap();
    assert_eq!(m.component(c).unwrap(), host);
    assert_eq!(m.component_quantities(c).unwrap().placement.matrix(), at);
    drop(m);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_file_written_before_opens_unchanged() {
    let path = std::env::temp_dir().join(format!("ddc_roof_old_{}.ddc", std::process::id()));
    let p = path.to_str().unwrap().to_string();
    let _ = std::fs::remove_file(&p);
    let mut s = shed(&p);
    let t = family(&mut s.m, "Hatch", "floor", false, Some(0.15));
    let c = s.m.add_component(&CompSpec::at(s.level, t, 5.0, 4.0)).unwrap();
    let (at, body) = (s.matrix(c), s.body());
    s.m.sql()
        .execute_batch(
            "DROP TRIGGER comp_roof_new; DROP TRIGGER comp_roof_set; DROP INDEX comp_host_roof; DROP TABLE comp_lean;
             ALTER TABLE comp DROP COLUMN host_roof; ALTER TABLE comp DROP COLUMN host_plumb;
             UPDATE meta SET value=66 WHERE key='schema_version';",
        )
        .unwrap();
    let roof = s.roof;
    drop(s);
    let m = Model::open(&p).unwrap();
    assert_eq!(m.component(c).unwrap().host, CompHost::None);
    assert_eq!(m.component_quantities(c).unwrap().placement.matrix(), at);
    near(m.roof_mesh_open(roof).unwrap().volume().abs(), body, 1e-9, "roof");
    assert!(m.check_integrity().unwrap().is_empty());
    drop(m);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn a_full_pass_and_an_edit_give_the_same_place() {
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Panel", "none", false, None);
    let c = s.put(t, 5.0, 4.0);
    let at = s.matrix(c);
    crate::regenerate(&s.m.db).unwrap();
    assert_eq!(s.matrix(c), at);
    // the plan and the 3D scene draw it there
    assert!(!s.m.components_plan(s.level, ddc_geom::component::Lod::Medium).unwrap().is_empty());
    let scene = s.m.component_scene(ddc_geom::component::Lod::Medium, None).unwrap();
    assert_eq!(scene.instances.iter().find(|i| i.id == c).unwrap().placement.matrix(), at);
}

#[test]
fn a_copied_group_of_a_roof_and_its_panel_is_an_instance() {
    let mut s = shed(":memory:");
    let t = family(&mut s.m, "Panel", "none", false, None);
    let c = s.put(t, 5.0, 4.0);
    let (group, _) = s.m.group_create("Roof", &[("roof", s.roof), ("comp", c)]).unwrap();
    s.m.copy_elements(&[Target::Roof(s.roof), Target::Component(c)], &[(20.0, 0.0)]).unwrap();
    let copies = s.m.group_instances(group).unwrap();
    assert_eq!(copies.len(), 2, "the copy belongs to the group");
    for i in copies {
        assert_eq!(s.m.group_members(i.id).unwrap().len(), 2);
    }
    s.m.undo().unwrap();
    assert_eq!(s.m.group_instances(group).unwrap().len(), 1);
}
