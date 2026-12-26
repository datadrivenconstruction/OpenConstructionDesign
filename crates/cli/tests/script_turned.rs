// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A body made in a script can be moved, turned in any direction and used as a cutting body:
//! the same volume, area and (turned) box, in the model, in a reopened file and through IFC.

use ddc_io::ifc::{export_ifc_with, import_ifc, IfcOptions};
use ddc_model::{Model, SolidQty};
use ddc_ops::{Cat, Ref};
use ddc_script::{GeoScript, RunOpts, Sandbox};
use serde_json::json;

/// The input grid moves points by up to 0.1 mm.
const GRID: f64 = 2e-4;

fn build(src: &str) -> Model {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    apply(&mut m, l, src);
    m
}

fn apply(m: &mut Model, level: i64, src: &str) {
    let r = Sandbox
        .run(src, &RunOpts::new(Ref::id(Cat::Level, level), json!({})))
        .unwrap_or_else(|e| panic!("{src}: {e}"));
    m.apply_envelope(&r.env).unwrap_or_else(|e| panic!("{src}: {e:?}"));
}

fn solids(m: &Model) -> Vec<SolidQty> {
    m.solids(None)
        .unwrap()
        .iter()
        .map(|(id, _)| m.solid_quantities(*id).unwrap().expect("quantities"))
        .collect()
}

fn one(src: &str) -> SolidQty {
    let q = solids(&build(src));
    assert_eq!(q.len(), 1, "{src}");
    q[0].clone()
}

fn near(a: f64, b: f64, rel: f64, what: &str) {
    assert!((a - b).abs() <= rel * b.abs().max(1e-9), "{what}: {a} against {b}");
}

/// The box of `b` turned by `f`, which maps axes onto axes.
fn turned_box(b: [f64; 6], f: impl Fn([f64; 3]) -> [f64; 3]) -> [f64; 6] {
    let (p, q) = (f([b[0], b[1], b[2]]), f([b[3], b[4], b[5]]));
    [
        p[0].min(q[0]),
        p[1].min(q[1]),
        p[2].min(q[2]),
        p[0].max(q[0]),
        p[1].max(q[1]),
        p[2].max(q[2]),
    ]
}

fn same_body(a: &SolidQty, b: &SolidQty, at: impl Fn([f64; 3]) -> [f64; 3], what: &str) {
    near(a.volume, b.volume, 1e-4, what);
    near(a.area, b.area, 1e-4, what);
    let want = turned_box(b.bbox, at);
    for i in 0..6 {
        assert!((a.bbox[i] - want[i]).abs() <= GRID, "{what}: box {:?} against {want:?}", a.bbox);
    }
}

fn rot_x90(p: [f64; 3]) -> [f64; 3] {
    [p[0], -p[2], p[1]]
}

const ARCH: &str = "sweep(arc(vec3(0,0,0),1.65,0,deg(180)), \
    profile.polygon({{0,0},{0.35,0},{0.35,0.2},{0,0.3}}))";
const LOFT: &str = "loft({{profile.rect(1, 0.6), vec3(0, 0, 0)}, {profile.rect(0.4, 0.2), vec3(0.2, 0, 2)}})";

#[test]
fn a_revolve_about_an_axis_off_the_grid_builds() {
    let q = one("part('t', revolve_axis({{0,0},{0.2,0},{0.2,0.6},{0,0.6}}, \
        vec3(7.3123456,-2.4567891,0.8123456), vec3(7.3987654,-2.3123456,1.4712345)), 'stone')");
    near(q.volume, std::f64::consts::PI * 0.2 * 0.2 * 0.6, 1e-3, "cylinder");
    // a negative turn, and a part turn
    for angle in ["-90", "90"] {
        let q = one(&format!(
            "part('t', revolve_axis({{{{0,0}},{{0.2,0}},{{0.2,0.6}},{{0,0.6}}}}, \
             vec3(7.3123456,-2.4567891,0.8123456), vec3(7.3987654,-2.3123456,1.4712345), deg({angle})), 'stone')"
        ));
        near(q.volume, std::f64::consts::PI * 0.2 * 0.2 * 0.6 / 4.0, 1e-3, angle);
    }
}

#[test]
fn a_sweep_along_an_arc_stands_upright() {
    let flat = one(&format!("part('a', {ARCH}, 'stone')"));
    let up = one(&format!("part('a', transform({ARCH}, rot_x(deg(90))), 'stone')"));
    same_body(&up, &flat, rot_x90, "arch");
    // turns compose: stood up, then turned in plan and moved
    let gone = one(&format!(
        "part('a', transform(transform({ARCH}, rot_x(deg(90))), translate(vec3(3, 4, 5)) * rot_z(deg(90))), 'stone')"
    ));
    same_body(&gone, &up, |p| [3.0 - p[1], 4.0 + p[0], 5.0 + p[2]], "moved arch");
}

#[test]
fn a_loft_turns() {
    let flat = one(&format!("part('a', {LOFT}, 'stone')"));
    let yaw = one(&format!("part('a', transform({LOFT}, rot_z(deg(90))), 'stone')"));
    same_body(&yaw, &flat, |p| [-p[1], p[0], p[2]], "yawed loft");
    let down = one(&format!("part('a', transform({LOFT}, rot_x(deg(90))), 'stone')"));
    same_body(&down, &flat, rot_x90, "tilted loft");
}

/// Volume of the newest form that is not one of the two operands.
fn result_volume(m: &Model) -> f64 {
    let all = m.mass_measures().unwrap();
    all.iter().max_by_key(|x| x.mass).expect("a form").volume
}

const WALL: &str = "local w = part('wall', extrude(profile.rect(8,1.2), vec3(0,0,0), vec3(0,0,9)), 'stone')\n";
const HOLE: &str = "transform(extrude(profile.rect(2,3), vec3(0,0,-1), vec3(0,0,1)), \
    translate(vec3(0,0,3)) * rot_x(deg(90)))";

#[test]
fn a_turned_extrusion_cuts_a_window() {
    let m = build(&format!("{WALL}boolean('cut', w, {HOLE})"));
    near(result_volume(&m), 8.0 * 1.2 * 9.0 - 2.0 * 3.0 * 1.2, 1e-4, "window");
    // the wall turned in plan with its window, and a turned wall itself
    let turned = build(&format!(
        "local r = translate(vec3(5, 2, 0)) * rot_z(deg(30))\n\
         local w = part('wall', transform(extrude(profile.rect(8,1.2), vec3(0,0,0), vec3(0,0,9)), r), 'stone')\n\
         boolean('cut', w, transform({HOLE}, r))"
    ));
    near(result_volume(&turned), 8.0 * 1.2 * 9.0 - 2.0 * 3.0 * 1.2, 1e-3, "turned wall");
    let lying = build(&format!(
        "local r = rot_x(deg(90))\n\
         local w = part('wall', transform(extrude(profile.rect(8,1.2), vec3(0,0,0), vec3(0,0,9)), r), 'stone')\n\
         boolean('cut', w, transform({HOLE}, r))"
    ));
    near(result_volume(&lying), 8.0 * 1.2 * 9.0 - 2.0 * 3.0 * 1.2, 1e-3, "lying wall");
}

/// Volume, area and box of the only form.
fn form(m: &Model) -> (f64, f64, [f64; 6]) {
    let all = m.mass_measures().unwrap();
    assert_eq!(all.len(), 1);
    let (lo, hi) = m.mass(all[0].mass).unwrap().form.eval().unwrap().bbox().unwrap();
    (all[0].volume, all[0].surface, [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z])
}

const LOFT3: &str = "loft({{profile.rect(1, 0.6), vec3(0, 0, 0)}, {profile.rect(0.4, 0.2), vec3(0.2, 0, 1)}, \
    {profile.rect(0.8, 0.5), vec3(0, 0, 2)}})";

fn min_reader(m: &Model) -> i64 {
    m.sql().query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='min_reader'", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_loft_of_three_sections_turns_and_says_so_to_older_releases() {
    let flat = build(&format!("part('a', {LOFT3}, 'stone')"));
    let turned = build(&format!("part('a', transform({LOFT3}, rot_x(deg(90))), 'stone')"));
    let ((v0, a0, b0), (v1, a1, b1)) = (form(&flat), form(&turned));
    near(v1, v0, 1e-4, "volume");
    near(a1, a0, 1e-4, "area");
    let want = turned_box(b0, rot_x90);
    assert!((0..6).all(|i| (b1[i] - want[i]).abs() <= GRID), "{b1:?} against {want:?}");
    assert!(min_reader(&turned) > min_reader(&flat), "an older build cannot read a turned form");

    let dir = std::env::temp_dir().join(format!("ddc_script_loft3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("old.ddc");
    let report = turned.save_for_release(&copy, "1.7").unwrap();
    assert!(
        report.dropped.iter().any(|d| d.table == "mass" && d.rows == 1),
        "the copy names what it left out: {:?}",
        report.dropped
    );
    let back = Model::open(copy.to_str().unwrap()).unwrap();
    assert!(back.masses().unwrap().is_empty());
    drop(back);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn turned_bodies_survive_a_reopened_file_and_ifc() {
    let dir = std::env::temp_dir().join(format!("ddc_script_turned_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("turned.ddc");
    let src = format!(
        "part('a', transform({ARCH}, rot_x(deg(90))), 'stone')\n\
         part('b', transform({LOFT}, rot_y(deg(40))), 'stone')\n\
         {WALL}boolean('cut', w, {HOLE})"
    );
    let (want, cut) = {
        let mut m = Model::open(path.to_str().unwrap()).unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        apply(&mut m, l, &src);
        (solids(&m), result_volume(&m))
    };
    let m = Model::open(path.to_str().unwrap()).unwrap();
    assert_eq!(solids(&m), want, "reopened");
    near(result_volume(&m), cut, 1e-9, "reopened cut");

    let (text, _) = export_ifc_with(&m, &IfcOptions::default()).unwrap();
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    let got = solids(&back);
    assert_eq!(got.len(), want.len(), "solids through IFC");
    for w in &want {
        assert!(
            got.iter().any(|g| (g.volume - w.volume).abs() <= 1e-3 * w.volume
                && (0..6).all(|i| (g.bbox[i] - w.bbox[i]).abs() <= 1e-3)),
            "no body like {w:?} in {got:?}"
        );
    }
    drop((m, back));
    let _ = std::fs::remove_dir_all(&dir);
}

const POST: &str = "sweep({vec3(0,0,0), vec3(0,0,2)}, profile.rect(0.6, 0.2))";

#[test]
fn a_yawed_upright_sweep_turns_its_section() {
    let flat = one(&format!("part('a', {POST}, 'stone')"));
    let yaw = one(&format!("part('a', transform({POST}, rot_z(deg(90))), 'stone')"));
    same_body(&yaw, &flat, |p| [-p[1], p[0], p[2]], "yawed post");
    // yaw then tilt, in two calls and in one
    let two = one(&format!("part('a', transform(transform({POST}, rot_z(deg(90))), rot_x(deg(90))), 'stone')"));
    let once = one(&format!("part('a', transform({POST}, rot_x(deg(90)) * rot_z(deg(90))), 'stone')"));
    same_body(&two, &yaw, rot_x90, "yaw then tilt");
    same_body(&once, &yaw, rot_x90, "composed");
}

/// Stored bodies are read as they are: opening writes nothing and re-runs no script, and a sweep
/// stored without a frame (as every earlier build stored it) keeps its section standing by "up".
#[test]
fn a_saved_project_does_not_change_on_opening() {
    let dir = std::env::temp_dir().join(format!("ddc_script_saved_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("saved.ddc");
    // a run sloping in the y-z plane: by "up" the 0.6 side lies level, along x
    let src = "part('a', sweep({vec3(0,0,0), vec3(0,2,2)}, profile.rect(0.6, 0.2)), 'stone')";
    let rows = |m: &Model| -> (i64, i64) {
        let n = |t: &str| m.sql().query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0)).unwrap();
        (n("op"), n("solid"))
    };
    let (want, was) = {
        let mut m = Model::open(path.to_str().unwrap()).unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        apply(&mut m, l, src);
        (solids(&m), rows(&m))
    };
    assert!((want[0].bbox[3] - want[0].bbox[0] - 0.6).abs() <= GRID, "{:?}", want[0].bbox);
    for _ in 0..2 {
        let m = Model::open(path.to_str().unwrap()).unwrap();
        assert_eq!((solids(&m), rows(&m)), (want.clone(), was));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn turned_bodies_undo_and_export_to_step() {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    apply(&mut m, l, &format!("part('a', transform({ARCH}, rot_x(deg(90))), 'stone')"));
    let before = (solids(&m), m.mass_measures().unwrap().len());
    apply(
        &mut m,
        l,
        &format!("part('b', transform({LOFT}, rot_y(deg(40))), 'stone')\n{WALL}boolean('cut', w, {HOLE})"),
    );
    let (set, _) = ddc_io::meshx::MeshSet::from_model(&m).unwrap();
    let file = std::env::temp_dir().join(format!("ddc_script_turned_{}.stp", std::process::id()));
    let w = ddc_io::step::write::WriteOptions {
        schema: Default::default(),
        units: Default::default(),
        stamp: String::new(),
    };
    let o = ddc_io::exact::build::Opts::default();
    let rep = ddc_io::exact::model::write_step(&m, &set, true, "turned", &w, &o, &file).unwrap();
    assert!(rep.exact + rep.faceted >= solids(&m).len(), "{rep:?}");
    ddc_io::ifc::check_step_file(&file, None).unwrap();
    let _ = std::fs::remove_file(&file);
    m.undo().unwrap();
    assert_eq!((solids(&m), m.mass_measures().unwrap().len()), before, "undo");
}

#[test]
fn a_yawed_loft_stays_readable_by_earlier_releases() {
    let flat = build(&format!("part('a', {LOFT3}, 'stone')"));
    let yaw = build(&format!("part('a', transform({LOFT3}, rot_z(deg(90))), 'stone')"));
    let ((v0, _, b0), (v1, _, b1)) = (form(&flat), form(&yaw));
    near(v1, v0, 1e-4, "volume");
    let want = turned_box(b0, |p| [-p[1], p[0], p[2]]);
    assert!((0..6).all(|i| (b1[i] - want[i]).abs() <= GRID), "{b1:?} against {want:?}");
    assert_eq!(min_reader(&yaw), min_reader(&flat));
}

const PI: f64 = std::f64::consts::PI;

/// A cylinder of radius 0.2 along y through a 1 x 1 x 1 box.
const DRILL: &str = "local b = part('b', extrude(profile.rect(1, 1), vec3(0,0,0), vec3(0,0,1)), 'stone')\n\
    boolean('cut', b, transform(revolve_axis({{0,0},{0.2,0},{0.2,2},{0,2}}, vec3(0,0,0), vec3(0,0,2)), \
    translate(vec3(0,1,0.5)) * rot_x(deg(90))))";

#[test]
fn a_revolve_cuts_a_box() {
    let m = build(DRILL);
    near(result_volume(&m), 1.0 - PI * 0.04, 2e-3, "drilled box");
    for x in m.mass_measures().unwrap() {
        for f in m.mass_faces(x.mass).unwrap() {
            assert!([f.normal.0, f.normal.1, f.normal.2].iter().all(|v| v.is_finite()), "{f:?}");
        }
    }
}

/// A tube (0.5 outer, 0.4 inner, 2 long) lying along x, with a 0.3 x 2 slot box cut down
/// through its whole height at one place: the box takes 0.3 of the ring.
#[test]
fn a_box_cuts_a_turned_tube() {
    let m = build(
        "local t = part('t', transform(extrude(profile.ring(0.5, 0.4), vec3(0,0,0), vec3(0,0,2)), rot_y(deg(90))), 'stone')\n\
         boolean('cut', t, extrude(profile.rect(0.3, 2), vec3(1,0,-1), vec3(1,0,1)))",
    );
    near(result_volume(&m), PI * (0.25 - 0.16) * (2.0 - 0.3), 3e-3, "slotted tube");
}

/// A half circle of radius 2 swept with a 0.2 x 0.4 section (Pappus: area times arc length),
/// stood upright, then the half beyond x = 0 cut away.
#[test]
fn a_sweep_along_an_arc_is_cut() {
    let m = build(
        "local a = part('a', transform(sweep(arc(vec3(0,0,0),2,0,deg(180)), profile.rect(0.2, 0.4)), rot_x(deg(90))), 'stone')\n\
         boolean('cut', a, extrude(profile.rect(5, 5), vec3(-2.5,-2,0), vec3(-2.5,2,0)))",
    );
    near(result_volume(&m), 0.2 * 0.4 * PI * 2.0 / 2.0, 3e-3, "half arch");
}

/// The line of the script that the model refused.
fn refused_line(src: &str) -> u32 {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let r = Sandbox.run(src, &RunOpts::new(Ref::id(Cat::Level, l), json!({}))).unwrap_or_else(|e| panic!("{src}: {e}"));
    let why = m.apply_envelope(&r.env).expect_err(src);
    assert!(solids(&m).is_empty() && m.mass_measures().unwrap().is_empty(), "nothing is left behind");
    r.line_of_op(why.op.expect("op") as usize).expect("line")
}

#[test]
fn cuts_that_cannot_work_are_refused_at_their_line() {
    const BOX: &str = "local b = part('b', extrude(profile.rect(1, 1), vec3(0,0,0), vec3(0,0,1)), 'stone')\n";
    let away = "boolean('cut', b, sweep({vec3(5,0,0), vec3(5,0,1)}, profile.rect(0.2, 0.2)))";
    assert_eq!(refused_line(&format!("{BOX}{away}")), 2, "no overlap");
    let all = "boolean('cut', b, sweep({vec3(0,0,-1), vec3(0,0,2)}, profile.rect(2, 2)))";
    assert_eq!(refused_line(&format!("{BOX}{all}")), 2, "empty result");
    let crossed = "boolean('cut', b, sweep({vec3(0,0,0), vec3(0,0,1)}, profile.polygon({{0,0},{0.2,0.2},{0.2,0},{0,0.2}})))";
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 0.0).unwrap();
    let src = format!("{BOX}{crossed}");
    let line = match Sandbox.run(&src, &RunOpts::new(Ref::id(Cat::Level, l), json!({}))) {
        Err(e) => e.line,
        Ok(r) => r.line_of_op(m.apply_envelope(&r.env).expect_err("crossed").op.expect("op") as usize).expect("line"),
    };
    assert_eq!(line, 2, "self-crossing profile");
}

#[test]
fn cut_bodies_reopen_undo_and_export() {
    let dir = std::env::temp_dir().join(format!("ddc_script_cut_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cut.ddc");
    let (cut, old) = {
        let mut m = Model::open(path.to_str().unwrap()).unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        apply(&mut m, l, DRILL);
        (result_volume(&m), min_reader(&m))
    };
    let mut m = Model::open(path.to_str().unwrap()).unwrap();
    near(result_volume(&m), cut, 1e-9, "reopened");
    assert!(old >= 65, "an older build cannot read a solid mass");

    // position of the cut body as drawn here
    let result = m.mass_measures().unwrap().iter().map(|x| x.mass).max().unwrap();
    let (lo, hi) = m.mass(result).unwrap().form.eval().unwrap().bbox().unwrap();
    let drawn = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
    // the result stands for its parts: one form of the volume of the cut body, and no mesh
    let forms = m.mass_measures().unwrap().len();
    assert_eq!(forms, 1, "the parts of a cut are no forms of their own");
    let total: f64 = m.mass_measures().unwrap().iter().map(|x| x.volume).sum();
    near(total, cut, 1e-9, "volume of all forms");
    // the result has the volume and the place of the original
    let same = |b: &Model, what: &str| {
        let all = b.mass_measures().unwrap();
        assert_eq!(all.len(), forms, "{what}: forms");
        near(all.iter().map(|x| x.volume).sum(), cut, 2e-3, what);
        near(result_volume(b), cut, 2e-3, what);
        let result = all.iter().map(|x| x.mass).max().unwrap();
        let (lo, hi) = b.mass(result).unwrap().form.eval().unwrap().bbox().unwrap();
        let at = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
        assert!((0..6).all(|i| (at[i] - drawn[i]).abs() <= 2e-3), "{what}: {at:?} against {drawn:?}");
        assert!(b.imported_meshes(None).unwrap().is_empty(), "{what}: a mesh besides the form");
    };

    let (text, _) = export_ifc_with(&m, &IfcOptions::default()).unwrap();
    assert_eq!(text.matches("'DDC_MassForm'").count(), 1, "one element in the file");
    let path = dir.join("back.ddc");
    let mut back = Model::open(path.to_str().unwrap()).unwrap();
    import_ifc(&mut back, text.as_bytes()).unwrap();
    same(&back, "imported");
    // the body in the file itself, as another program reads it (without the mark)
    let foreign = text.replace("'DDC_MassForm'", "'Foreign_Mass'");
    assert_ne!(foreign, text);
    let mut other = Model::open(":memory:").unwrap();
    import_ifc(&mut other, foreign.as_bytes()).unwrap();
    assert!(other.mass_measures().unwrap().is_empty());
    // signed volume of each imported body
    let volumes: Vec<f64> = other
        .imported_meshes(None)
        .unwrap()
        .iter()
        .map(|b| {
            let p = |i: u32| b.mesh.positions[i as usize];
            b.mesh.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
        })
        .collect();
    assert!(volumes.iter().any(|v| (v - cut).abs() <= 2e-3), "no body of {cut} in {volumes:?}");
    drop(back);
    let mut back = Model::open(path.to_str().unwrap()).unwrap();
    same(&back, "imported and reopened");
    back.add_level("L9", 9.0).unwrap();
    back.undo().unwrap();
    same(&back, "after an undo");

    let (again, _) = export_ifc_with(&back, &IfcOptions::default()).unwrap();
    assert_eq!(again.matches("'DDC_MassForm'").count(), 1, "one element exported again");
    let mut third = Model::open(":memory:").unwrap();
    import_ifc(&mut third, again.as_bytes()).unwrap();
    same(&third, "exported again");

    let (set, _) = ddc_io::meshx::MeshSet::from_model(&m).unwrap();
    assert_eq!(set.parts.iter().map(|p| p.key.clone()).collect::<Vec<_>>(), [format!("mass:{result}")], "mesh export");
    let file = dir.join("cut.stp");
    let w = ddc_io::step::write::WriteOptions { schema: Default::default(), units: Default::default(), stamp: String::new() };
    ddc_io::exact::model::write_step(&m, &set, true, "cut", &w, &ddc_io::exact::build::Opts::default(), &file).unwrap();
    ddc_io::ifc::check_step_file(&file, None).unwrap();

    m.undo().unwrap();
    assert!(m.mass_measures().unwrap().is_empty(), "undo");
    drop((m, back));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second boolean on a part works on the result of the first, and every closed body keeps the
/// part's material through it.
#[test]
fn two_cuts_of_one_part_both_stay() {
    const CUTS: &str = "boolean('cut', a, extrude(profile.rect(0.2, 0.6), vec3(1,0,-1), vec3(1,0,3)))\n\
        boolean('cut', a, extrude(profile.rect(0.2, 0.6), vec3(2,0,-1), vec3(2,0,3)))";
    let bar = "extrude(profile.rect(3, 1), vec3(0,0,0), vec3(0,0,1))";
    let m = build(&format!("local a = part('a', transform({bar}, translate(vec3(1.5,0,0))), 'stone')\n{CUTS}"));
    // 3 x 1 x 1 less two 0.2 x 0.6 holes through
    near(result_volume(&m), 3.0 - 2.0 * 0.2 * 0.6, 1e-6, "both holes");
    let result = m.mass_measures().unwrap().iter().map(|x| x.mass).max().unwrap();
    let faces = m.mass_faces(result).unwrap();
    assert!(faces.iter().all(|f| f.material.as_deref() == Some("stone")), "{faces:?}");
}
