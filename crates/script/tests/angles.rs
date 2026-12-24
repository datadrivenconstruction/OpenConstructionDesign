// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Angles of scripts and agents arrive in the model as they were given: the script is run, its
//! envelope applied, and the built geometry measured.

use std::f64::consts::{FRAC_PI_2, PI};

use ddc_model::{LayerSpec, Lod, MemberShape, Model, RoofKind, WallSpec};
use ddc_ops::{Actor, Angle, Cat, Dir3, Envelope, Group, Len, NewEl, Op, Pattern, PatternOut, Place, Ref, Targets, Xform, P3};
use ddc_script::{GeoScript, RunOpts, Sandbox};
use serde_json::json;

fn project() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    m.add_slab_type("Roof 200", &[LayerSpec { material: "Timber".into(), thickness: 0.2 }]).unwrap();
    m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.1 }, "Concrete").unwrap();
    (m, l)
}

fn built(src: &str) -> Model {
    let (mut m, l) = project();
    let r = Sandbox.run(src, &RunOpts::new(Ref::id(Cat::Level, l), json!({}))).unwrap_or_else(|e| panic!("{src}: {e}"));
    m.apply_envelope(&r.env).unwrap_or_else(|e| panic!("{src}: {e:?}"));
    m
}

fn only(m: &Model, table: &str) -> i64 {
    m.sql().query_row(&format!("SELECT id FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn by_agent(ops: Vec<Op>) -> Envelope {
    let mut e = Envelope::new(Actor::Agent { name: "mcp:test".into() }, "angles");
    e.groups.push(Group { id: 1, title: "t".into(), ops, depends_on: vec![], why: String::new() });
    e
}

fn column(rotation: Angle) -> Envelope {
    let el = NewEl::Column {
        level: Ref::name(Cat::Level, "L1"),
        at: Place::At { p: P3::m(1.0, 2.0, 0.0) },
        top: None,
        height: Len::m(3.0),
        rotation,
        ty: None,
        fields: vec![],
    };
    by_agent(vec![Op::Create { slot: 0, el }])
}

fn assert_column(m: &Model, deg: f64, what: &str) {
    let r = m.column(only(m, "col")).unwrap().rotation;
    let (s, c) = deg.to_radians().sin_cos();
    assert!((r.cos() - c).abs() < 1e-6 && (r.sin() - s).abs() < 1e-6, "{what}: turned {} degrees, want {deg}", r.to_degrees());
}

#[test]
fn a_roof_rises_at_the_slope_the_script_names() {
    for (slope, want) in [
        ("", 30.0),
        (", slope = '35 deg'", 35.0),
        (", slope = deg(30)", 30.0),
        (", slope = '1 deg'", 1.0),
        (", slope = 0.5", 0.5f64.to_degrees()),
    ] {
        let m = built(&format!("roof{{outline = {{vec3(0, 0, 0), vec3(10, 0, 0), vec3(10, 4, 0), vec3(0, 4, 0)}}{slope}}}"));
        let id = only(&m, "roof");
        let RoofKind::Footprint { slopes, .. } = m.roof(id).unwrap().kind else { panic!("not a footprint roof") };
        assert!(slopes.len() == 4 && slopes.iter().all(|s| (s.unwrap() - want).abs() < 1e-6), "slope `{slope}`: {slopes:?}");
        // the sloped faces cover the 10 x 4 m plan
        let (area, faces) = (m.roof_quantities(id).unwrap().geom.area, 40.0 / want.to_radians().cos());
        assert!((area - faces).abs() < 1e-3, "slope `{slope}`: {area} m2 of roof, want {faces}");
    }
}

/// The rotation of a family as the model gets it.
#[test]
fn a_family_keeps_the_rotation_the_script_names() {
    for (text, want) in [("'90 deg'", 90.0), ("deg(90)", 90.0), ("'-45 deg'", -45.0), ("'12.5 deg'", 12.5), ("0.5", 0.5f64.to_degrees())] {
        let src = format!("place_family{{family = 'Table', at = vec3(1, 2, 0), rotation = {text}}}");
        let r = Sandbox.run(&src, &RunOpts::new(Ref::name(Cat::Level, "L1"), json!({}))).unwrap_or_else(|e| panic!("{src}: {e}"));
        let env = r.env.quantized();
        let Op::Create { el: NewEl::Component { rotation, .. }, .. } = &env.groups[0].ops[0] else { panic!("{env:?}") };
        assert!((rotation.to_rad().to_degrees() - want).abs() < 1e-6, "{text}: {rotation:?}");
    }
}

/// The built body of a placed family points where the script names: a bar 1 m long and 0.1 m
/// wide from the insertion point along its own x.
#[test]
fn a_placed_family_points_in_the_direction_the_script_names() {
    for (text, deg) in [("'90 deg'", 90.0), ("deg(90)", 90.0), ("'-45 deg'", -45.0), ("'12.5 deg'", 12.5), ("0.5", 0.5f64.to_degrees())] {
        let (mut m, l) = project();
        m.load_family("family Bar\ncategory generic\nhost none\nextrude Body rect(0, 0, 1m, 100mm) z(0, 200mm)\ntype \"A\"\n").unwrap();
        let src = format!("place_family{{family = 'Bar', at = vec3(1, 2, 0), rotation = {text}}}");
        let r = Sandbox.run(&src, &RunOpts::new(Ref::id(Cat::Level, l), json!({}))).unwrap_or_else(|e| panic!("{src}: {e}"));
        m.apply_envelope(&r.env).unwrap_or_else(|e| panic!("{src}: {e:?}"));
        let scene = m.component_scene(Lod::Medium, None).unwrap();
        assert_eq!(scene.instances.len(), 1, "{text}");
        let i = &scene.instances[0];
        let (s, c) = f64::to_radians(deg).sin_cos();
        let (mut along, mut across) = ((f64::MAX, f64::MIN), (f64::MAX, f64::MIN));
        for p in &scene.meshes[i.mesh].positions {
            let q = i.apply((p.x, p.y, p.z));
            let (x, y) = (q.0 - 1.0, q.1 - 2.0);
            let (u, v) = (x * c + y * s, y * c - x * s);
            along = (along.0.min(u), along.1.max(u));
            across = (across.0.min(v), across.1.max(v));
        }
        let near = |a: f64, b: f64| (a - b).abs() < 1e-4;
        assert!(near(along.0, 0.0) && near(along.1, 1.0), "{text}: along {along:?}");
        assert!(near(across.0, 0.0) && near(across.1, 0.1), "{text}: across {across:?}");
    }
}

#[test]
fn a_sweep_turns_by_its_twist() {
    for (text, deg) in [("'90 deg'", 90.0), ("deg(10)", 10.0)] {
        let m = built(&format!("part('s', sweep({{vec3(0, 0, 0), vec3(2, 0, 0)}}, profile.rect(0.4, 0.2), {{twist = {text}}}))"));
        let mesh = m.solid_mesh(only(&m, "solid")).unwrap();
        let ext = |x: f64| {
            let at: Vec<_> = mesh.positions.iter().filter(|p| (p.x - x).abs() < 1e-6).collect();
            assert!(at.len() >= 4, "{text}: no end face at x = {x}");
            let span = |v: Vec<f64>| v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min);
            (span(at.iter().map(|p| p.y).collect()), span(at.iter().map(|p| p.z).collect()))
        };
        let ((y0, z0), (y1, z1)) = (ext(0.0), ext(2.0));
        assert!((y0 * z0 - 0.08).abs() < 1e-6, "{text}: start {y0} x {z0}");
        let (s, c) = f64::to_radians(deg).sin_cos();
        let want = (y0 * c + z0 * s, y0 * s + z0 * c);
        assert!((y1 - want.0).abs() < 1e-3 && (z1 - want.1).abs() < 1e-3, "{text}: end {y1} x {z1}, want {want:?}");
    }
}

#[test]
fn a_surface_of_revolution_turns_by_its_angle() {
    // a line at radius 1, 2 m high: the area is angle * 1 * 2
    for (text, turn) in [("", 2.0 * PI), (", angle = '90 deg'", FRAC_PI_2), (", angle = '2 deg'", 2f64.to_radians())] {
        let m = built(&format!("freeform{{by = 'revolve', profile = {{vec3(1, 0, 0), vec3(1, 0, 2)}}{text}}}"));
        let area = m.freeform_quantities(only(&m, "freeform")).unwrap().area;
        assert!((area - 2.0 * turn).abs() < 1e-3, "`{text}`: area {area}, want {}", 2.0 * turn);
    }
}

#[test]
fn an_agents_angle_is_the_same_in_radians_and_degrees() {
    for (a, want) in [
        (Angle::rad(FRAC_PI_2), 90.0),
        (Angle::rad(0.5), 0.5f64.to_degrees()),
        (Angle::deg(90.0), 90.0),
        (Angle::deg(22.5), 22.5),
    ] {
        let (mut m, _) = project();
        m.apply_envelope(&column(a)).unwrap();
        assert_column(&m, want, &format!("{a:?}"));

        // a wall along x turned about the origin, and the second wall of a fan of two
        let (center, axis) = (P3::m(0.0, 0.0, 0.0), Dir3::Z);
        let turn = |t: Targets| Op::Transform { target: t, xf: Xform::Rotate { center, axis, angle: a }, copy: false };
        let fan = |t: Targets| Op::Pattern { source: t, pattern: Pattern::Radial { center, axis, count: 2, angle: a }, out: PatternOut::Copies };
        for (what, op) in [("rotate", &turn as &dyn Fn(Targets) -> Op), ("radial", &fan)] {
            let (mut m, level) = project();
            let wall_type = m.add_wall_type("W", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
            let spec = WallSpec { a: (5.0, 0.0), b: (9.0, 0.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None };
            let w = m.add_wall(&spec).unwrap();
            m.apply_envelope(&by_agent(vec![op(Targets::one(Ref::id(Cat::Wall, w)))])).unwrap();
            let at: [f64; 4] = m
                .sql()
                .query_row("SELECT ax, ay, bx, by FROM wall ORDER BY id DESC LIMIT 1", [], |r| {
                    Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
                })
                .unwrap();
            let (s, c) = want.to_radians().sin_cos();
            let there = [5.0 * c, 5.0 * s, 9.0 * c, 9.0 * s];
            assert!(at.iter().zip(there).all(|(x, y)| (x - y).abs() < 1e-6), "{what} by {a:?}: wall at {at:?}, want {there:?}");
        }
    }
}

/// Files hold the angle an earlier version applied. Opening, undoing the next step and replaying
/// the stored operation leave such an element where it was shown.
#[test]
fn an_angle_already_stored_is_not_turned() {
    let stored = Angle::rad(90.0);
    let dir = std::env::temp_dir().join(format!("ddc-angles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("old.db");
    let _ = std::fs::remove_file(&file);
    let path = file.to_str().unwrap();
    {
        let mut m = Model::open(path).unwrap();
        m.add_level("L1", 0.0).unwrap();
        m.add_member_type("C", &MemberShape::Rect { b: 0.3, h: 0.1 }, "Concrete").unwrap();
        m.apply_envelope(&column(stored)).unwrap();
    }
    let mut m = Model::open(path).unwrap();
    let shown = 90f64.to_degrees();
    assert_column(&m, shown, "opened");
    let seq = m.op_top().unwrap();
    let src = m.journal_src(seq).unwrap().expect("the column's envelope");
    m.add_level("L2", 3.0).unwrap();
    m.undo().unwrap();
    assert_column(&m, shown, "after undo");
    let (mut other, _) = project();
    other.apply_envelope(&src).unwrap();
    assert_column(&other, shown, "replayed");
    drop(m);
    let _ = std::fs::remove_dir_all(&dir);
}
