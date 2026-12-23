// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::look::tri_cap;
use super::validate::{validate, Limits};
use super::*;
use crate::csg::BoolOp;
use crate::math::V3;
use crate::mesh::Mesh;
use std::f64::consts::PI;

const LODS: [Lod; 3] = [Lod::Coarse, Lod::Medium, Lod::Fine];

/// Root and crest radius 4 and 5 mm, pitch 2 mm, ridge 1.75 mm wide at the root, 0.25 mm at the crest.
const PARAMS: &str = "family Turned
param D length type 10mm
param Root length type 4mm
param P length type 2mm
param L length type 60mm
";
const ROD: &str = "sweep Rod poly(Root, P/16, D/2, P*7/16, D/2, P*9/16, Root, P*15/16) helix(P) z(0, L) core(Root)";

fn at(text: &str, lod: Lod) -> Result<Built, FamilyError> {
    let f = Family::parse(text)?;
    f.build_shown(&f.resolve(&[], &[])?, lod)
}

fn made(solids: &str) -> Built {
    let t = format!("{PARAMS}{solids}\n");
    at(&t, Lod::Fine).unwrap_or_else(|e| panic!("{e}\n{t}"))
}

fn refused(solids: &str) -> String {
    match at(&format!("{PARAMS}{solids}\n"), Lod::Fine) {
        Ok(_) => panic!("built: {solids}"),
        Err(e) => e.to_string(),
    }
}

/// Closed without any weld worth the name, facing out, and no face through another.
fn sound(m: &Mesh, what: &str) {
    let body = meshbody::MeshBody::new(m.positions.clone(), m.triangles.clone()).unwrap().welded_within(1e-8);
    assert!(body.closed(), "{what}: open");
    assert!(m.volume() > 0.0, "{what}: turned inside out");
    let far = at("family Far\nextrude A rect(9m, 9m, 10m, 10m) z(0, 1m)", Lod::Fine).unwrap().mesh;
    let r = crate::csg2::mesh_boolean(m, &far, BoolOp::Union, crate::Tol::default());
    assert!(r.is_ok(), "{what}: {:?}", r.err());
}

/// Rod of radius `r` and length `l` with a ridge of area `a`, its centroid at radius `c`, every `p`.
fn turned(r: f64, l: f64, a: f64, c: f64, p: f64) -> f64 {
    PI * r * r * l + 2.0 * PI * c * a * l / p
}

/// Area and centroid radius of a ridge `w0` wide at radius `r0` and `w1` at `r1`.
fn ridge(r0: f64, r1: f64, w0: f64, w1: f64) -> (f64, f64) {
    let h = r1 - r0;
    ((w0 + w1) / 2.0 * h, r0 + h / 3.0 * (w0 + 2.0 * w1) / (w0 + w1))
}

fn rod_volume(l: f64) -> f64 {
    let (a, c) = ridge(0.004, 0.005, 0.00175, 0.00025);
    turned(0.004, l, a, c, 0.002)
}

fn close(a: f64, b: f64, part: f64, what: &str) {
    assert!((a / b - 1.0).abs() < part, "{what}: {a} vs {b}");
}

#[test]
fn an_outer_thread_of_thirty_turns_is_one_sound_body() {
    let b = made(ROD);
    assert_eq!(b.parts.len(), 1);
    close(b.volume, rod_volume(0.06), 1e-9, "volume");
    close(b.mesh.volume(), b.volume, 0.01, "mesh");
    sound(&b.mesh, "rod");
    assert!((b.bbox[0].z).abs() < 1e-12 && (b.bbox[1].z - 0.06).abs() < 1e-12, "{:?}", b.bbox);
    assert!((b.bbox[1].x - 0.005).abs() < 1e-9, "{:?}", b.bbox);
    let n = b.mesh.triangles.len();
    assert!(n > 30 * 32 && n < tri_cap(Lod::Fine) / 4, "{n} triangles");
    // the outline keeps its shape in the axial plane: crest and root radius at the column of angle 0
    let on: Vec<&V3> = b.mesh.positions.iter().filter(|p| p.y.abs() < 1e-12 && p.x > 0.0 && p.z > 0.01 && p.z < 0.0119).collect();
    assert!(on.iter().any(|p| (p.x - 0.005).abs() < 1e-9 && (p.z - 0.010875).abs() < 1e-9), "{on:?}");
    assert!(on.iter().any(|p| (p.x - 0.004).abs() < 1e-9 && (p.z - 0.010125).abs() < 1e-9), "{on:?}");
}

#[test]
fn any_outline_turns_also_one_that_fills_the_pitch() {
    let (tri, sq) = (ridge(0.004, 0.005, 0.002, 0.0), ridge(0.004, 0.005, 0.001, 0.001));
    let full = ridge(0.004, 0.005, 0.002, 0.0005);
    let half = (PI * 0.0008f64.powi(2) / 2.0, 0.004 + 4.0 * 0.0008 / (3.0 * PI));
    for (what, outline, (a, c)) in [
        ("triangle, feet touching", "poly(Root, 0, D/2, P/2, Root, P)", tri),
        ("crest flat, feet touching", "poly(Root, 0, D/2, P*3/8, D/2, P*5/8, Root, P)", full),
        ("square", "poly(Root, P/4, D/2, P/4, D/2, P*3/4, Root, P*3/4)", sq),
        ("square from inside the core", "rect(1mm, P/4, D/2, P*3/4)", sq),
        ("round", "circle(Root, P/2, 0.8mm)", half),
    ] {
        let b = made(&format!("sweep Rod {outline} helix(P) z(0, L) core(Root)"));
        close(b.volume, turned(0.004, 0.06, a, c, 0.002), 2e-3, what);
        close(b.mesh.volume(), b.volume, 0.015, what);
        sound(&b.mesh, what);
    }
    // a ridge wider at its crest than at its foot
    let b = made("sweep Rod poly(Root, 0.8mm, D/2, 0.5mm, D/2, 1.5mm, Root, 1.2mm) helix(P) z(0, L) core(Root)");
    let (a, c) = ridge(0.004, 0.005, 0.0004, 0.001);
    close(b.volume, turned(0.004, 0.06, a, c, 0.002), 1e-6, "undercut");
    sound(&b.mesh, "undercut");
}

/// Where the crest stands a quarter turn on, as a part of the pitch.
fn quarter(b: &Built, along: impl Fn(&V3) -> (f64, f64, f64)) -> f64 {
    let z = b.mesh.positions.iter().map(along).find(|(x, y, z)| x.abs() < 1e-9 && (y - 0.005).abs() < 1e-9 && *z > 0.02 && *z < 0.03);
    (z.expect("a crest a quarter turn on").2 / 0.002).fract()
}

#[test]
fn hand_starts_and_axis_are_free() {
    let sharp = "sweep Rod poly(Root, 0, D/2, P/2, Root, P) helix(P) z(0, L) core(Root)";
    let up = |p: &V3| (p.x, p.y, p.z);
    let right = made(sharp);
    let left = made(&format!("{sharp} left"));
    let two = made(&format!("{sharp} starts(2)"));
    let three = made(&format!("{sharp} starts(3) left"));
    for (what, b, want) in [("right", &right, 0.75), ("left", &left, 0.25), ("two starts", &two, 1.0), ("three, left", &three, 0.75)] {
        let q = quarter(b, up);
        assert!((q - want).abs() < 1e-6 || (q + 1.0 - want).abs() < 1e-6, "{what}: {q}");
        close(b.volume, right.volume, 1e-12, what);
        sound(&b.mesh, what);
    }
    // the same right-hand turn about x and y: x grows from y to z, y from z to x
    let x = made(&format!("{sharp} dir(x) axis(30mm, 40mm)"));
    assert!((quarter(&x, |p| (p.y - 0.03, p.z - 0.04, p.x)) - 0.75).abs() < 1e-6);
    let y = made(&format!("{sharp} dir(y) axis(30mm, 40mm)"));
    assert!((quarter(&y, |p| (p.x - 0.03, p.z - 0.04, p.y)) - 0.25).abs() < 1e-6);
    sound(&x.mesh, "x");
    sound(&y.mesh, "y");
    let yl = made(&format!("{sharp} dir(y) axis(30mm, 40mm) left"));
    assert!((quarter(&yl, |p| (p.x - 0.03, p.z - 0.04, p.y)) - 0.75).abs() < 1e-6);
    sound(&yl.mesh, "y, left");
}

#[test]
fn a_taper_narrows_the_rod_and_keeps_the_ridge() {
    let b = made(&format!("{ROD} taper(1/16)"));
    let far = |z: f64| b.mesh.positions.iter().filter(|p| (p.z - z).abs() < 0.002).map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
    assert!((far(0.0) - 0.005).abs() < 1e-4, "{}", far(0.0));
    assert!((far(0.06) - (0.005 - 0.06 / 32.0)).abs() < 1e-4, "{}", far(0.06));
    // the mean over the length of the rod with its radius r0 - z / 32
    let (a, c) = ridge(0.0, 0.001, 0.00175, 0.00025);
    let want: f64 = (0..6000).map(|k| (k as f64 + 0.5) * 1e-5).map(|z| turned(0.004 - z / 32.0, 1e-5, a, 0.004 - z / 32.0 + c, 0.002)).sum();
    close(b.volume, want, 1e-6, "volume");
    sound(&b.mesh, "taper");
}

#[test]
fn a_thread_runs_out_at_both_ends() {
    let b = made(&format!("{ROD} runout(2 * P, P)"));
    let far = |lo: f64, hi: f64| b.mesh.positions.iter().filter(|p| p.z >= lo && p.z <= hi).map(|p| p.x.hypot(p.y)).fold(0.0, f64::max);
    assert!(far(0.0, 1e-9) < 0.00405 && far(0.06 - 1e-9, 0.061) < 0.00405, "{} {}", far(0.0, 1e-9), far(0.06 - 1e-9, 0.061));
    assert!((far(0.005, 0.055) - 0.005).abs() < 1e-9);
    // about half of the ridge is gone over the 6 mm of the run-outs
    let ridge = rod_volume(0.06) - PI * 0.004f64.powi(2) * 0.06;
    close(rod_volume(0.06) - b.volume, ridge * 0.1 * 0.5, 0.05, "lost");
    close(b.mesh.volume(), b.volume, 0.01, "mesh");
    sound(&b.mesh, "run-outs");
}

#[test]
fn a_thread_goes_round_a_pipe() {
    let b = made(&format!("{ROD}\nextrude Bore circle(0, 0, 3mm) z(0, L) void"));
    close(b.volume, rod_volume(0.06) - PI * 0.003f64.powi(2) * 0.06, 1e-6, "volume");
    close(b.mesh.volume(), b.volume, 0.02, "the bore is cut");
    sound(&b.mesh, "pipe");
}

/// Least radius of the points at the corners of the 32 facets of a turn, and of all of them: an end
/// cut adds points along a facet, which lies inside its corners.
fn near(m: &Mesh) -> (f64, f64) {
    let r = |p: &V3| p.x.hypot(p.y);
    let corner = |p: &&V3| {
        let k = p.y.atan2(p.x) * 16.0 / PI;
        (k - k.round()).abs() < 1e-3
    };
    (m.positions.iter().filter(corner).map(r).fold(1.0, f64::min), m.positions.iter().map(r).fold(1.0, f64::min))
}

const NUT: &str = "extrude Nut ngon(0, 0, 17mm, 6) z(10mm, 18mm)";

fn tap(more: &str) -> String {
    format!("{} void{more}", ROD.replace("Rod", "Tap").replace("z(0, L)", "z(10mm, 18mm)"))
}

#[test]
fn the_same_helix_cuts_an_inner_thread() {
    let b = made(&format!("{NUT}\n{}", tap("")));
    let hex = 0.017f64.powi(2) * 3f64.sqrt() / 2.0 * 0.008;
    close(b.volume, hex - rod_volume(0.008), 1e-6, "volume");
    close(b.mesh.volume(), b.volume, 0.01, "the thread is cut");
    sound(&b.mesh, "nut");
    // the ridges of the nut stand in the grooves of the void: material down to the root radius
    let (corner, any) = near(&b.mesh);
    assert!((corner - 0.004).abs() < 1e-6 && any > 0.004 * (PI / 32.0).cos() - 1e-6, "{corner} {any}");
}

#[test]
fn mates_of_one_set_of_parameters_turn_free() {
    let bolt = made(ROD).mesh;
    let shared = |nut: &Mesh| crate::csg2::mesh_boolean(&bolt, nut, BoolOp::Intersect, crate::Tol::default()).unwrap().mesh.volume().abs();
    let nut = |more: &str| made(&format!("{NUT}\n{}", tap(more)));
    let (free, tight) = (nut(" clear(0.1mm)"), nut(""));
    assert!(shared(&free.mesh) < 1e-15, "{}", shared(&free.mesh));
    assert!(free.volume < tight.volume);
    // half a facet on, the corners of the bolt face the middles of the nut's facets
    let mut turned = free.mesh.clone();
    let (s, c) = (PI / 32.0).sin_cos();
    turned.positions.iter_mut().for_each(|p| (p.x, p.y) = (c * p.x - s * p.y, s * p.x + c * p.y));
    assert!(shared(&turned) < 1e-15, "{}", shared(&turned));
    // without the play a nut moved along by a quarter of the pitch bites
    let mut off = tight.mesh.clone();
    off.positions.iter_mut().for_each(|p| p.z += 0.0005);
    assert!(shared(&off) > 1e-10, "{}", shared(&off));
    // the play is the same across the flanks and at the root
    let (corner, any) = near(&free.mesh);
    assert!((corner - 0.0041).abs() < 1e-6 && any > 0.0041 * (PI / 32.0).cos() - 1e-6, "{corner} {any}");
    // the flattest point of a facet of the nut still clears the corners of the bolt's core
    assert!(any > 0.004, "{any}");
}

#[test]
fn an_outline_without_a_core_is_a_coil() {
    let b = made("sweep Coil circle(20mm, 0, 2mm) helix(8mm) z(0, 40mm)");
    let want = PI * 0.002f64.powi(2) * 2.0 * PI * 0.02 * 5.0;
    close(b.volume, want, 1e-9, "volume");
    close(b.mesh.volume(), want, 0.02, "mesh");
    sound(&b.mesh, "coil");
    let two = made("sweep Coil circle(20mm, 0, 2mm) helix(8mm) z(0, 40mm) starts(2) left runout(10mm)");
    assert!(two.volume < want && two.volume > want * 0.5, "{}", two.volume);
    sound(&two.mesh, "two coils");
}

#[test]
fn parameters_move_the_thread() {
    let f = Family::parse(&format!("{PARAMS}{ROD}\n")).unwrap();
    let set = |v: &[(&str, f64)]| {
        let v: Vec<(String, Value)> = v.iter().map(|(n, x)| (n.to_string(), Value::Num(*x))).collect();
        f.build(&f.resolve(&v, &[]).unwrap(), Lod::Fine).unwrap()
    };
    close(set(&[("L", 0.031)]).volume, rod_volume(0.031), 1e-9, "length");
    let (a, c) = ridge(0.004, 0.006, 0.00175, 0.00025);
    close(set(&[("D", 0.012)]).volume, turned(0.004, 0.06, a, c, 0.002), 1e-9, "diameter");
    let (a, c) = ridge(0.004, 0.005, 0.002625, 0.000375);
    let coarse = set(&[("P", 0.003)]);
    close(coarse.volume, turned(0.004, 0.06, a, c, 0.003), 1e-9, "pitch");
    sound(&coarse.mesh, "pitch of 3 mm");
    // turns instead of a length
    let b = made(&ROD.replace("z(0, L)", "z(0, 12 * P)"));
    close(b.volume, rod_volume(0.024), 1e-9, "turns");
}

#[test]
fn a_refusal_names_a_value_that_works() {
    let m = refused(&ROD.replace("helix(P)", "helix(1.5mm)"));
    assert!(m.contains("the outline is 1.75 mm") && m.contains("pitch 1.5 mm") && m.contains("a pitch of 1.838 mm"), "{m}");
    made(&ROD.replace("helix(P)", "helix(1.838mm)"));
    let m = refused(&ROD.replace("core(Root)", "core(3mm)"));
    assert!(m.contains("core(4 mm) works"), "{m}");
    made(&ROD.replace("core(Root)", "core(4mm)"));
    let m = refused(&ROD.replace("core(Root)", "core(6mm)"));
    assert!(m.contains("inside the core of 6 mm"), "{m}");
    let m = refused(&format!("{ROD} runout(40mm, 30mm)"));
    assert!(m.contains("runout(40 mm, 30 mm)") && m.contains("30 mm at each end"), "{m}");
    let m = refused(&format!("{ROD} starts(1.5)"));
    assert!(m.contains("starts(2) works"), "{m}");
    let m = refused(&format!("{ROD} taper(1/4)"));
    assert!(m.contains("a taper of 0.12 works"), "{m}");
    sound(&made(&format!("{ROD} taper(0.12)")).mesh, "the taper it names");
    let m = refused(&format!("{NUT}\n{}", tap(" clear(1mm)")));
    assert!(m.contains("closes the groove"), "{m}");
    let m = refused("sweep Coil circle(20mm, 0, 5mm) helix(8mm) z(0, 40mm)");
    assert!(m.contains("the outline is 10 mm") && m.contains("run into one another"), "{m}");
    // a coil has no rod to stand for it
    let m = refused("sweep Coil circle(20mm, 0, 2mm) helix(8mm) z(0, 90m)");
    assert!(m.contains("too many to draw") && m.contains("a pitch of"), "{m}");
    let m = refused(&ROD.replace(" z(0, L)", ""));
    assert!(m.contains("z(from, to)"), "{m}");
    let m = refused("sweep Rod circle(0, 0, 1mm) path(0, 0, 0, 0, 0, L) core(3mm)");
    assert!(m.contains("core() belongs to a helix"), "{m}");
    // a square ridge as wide as the pitch leaves no groove
    let m = refused("sweep Rod rect(Root, 0, D/2, P) helix(P) z(0, L) core(Root)");
    assert!(m.contains("run into one another"), "{m}");
}

#[test]
fn every_level_weighs_the_same_and_only_fine_shows_the_ridges() {
    let bolt = format!("{ROD} runout(P, P)\nextrude Head ngon(0, 0, 17mm, 6) z(-6mm, 1mm)\ngroup Bolt parts(Rod, Head) union");
    for (what, solids) in [("rod", ROD.to_string()), ("bolt", bolt), ("nut", format!("{NUT}\n{}", tap(" clear(0.1mm)")))] {
        let all = LODS.map(|l| at(&format!("{PARAMS}{solids}\n"), l).unwrap_or_else(|e| panic!("{what}: {e}")));
        let n = all.each_ref().map(|b| b.mesh.triangles.len());
        assert!(n[0] <= 300 && n[1] <= 600 && n[2] > 2 * n[1], "{what}: {n:?}");
        for b in &all[..2] {
            close(b.volume, all[2].volume, 1e-9, what);
            assert_eq!(b.parts.len(), all[2].parts.len());
            if what != "nut" {
                close(b.surface, all[2].surface, 1e-9, what);
            }
            assert!((b.bbox[1] - all[2].bbox[1]).len() < 1e-4 && (b.bbox[0] - all[2].bbox[0]).len() < 4e-4, "{what}: {:?} {:?}", b.bbox, all[2].bbox);
        }
        sound(&all[1].mesh, what);
        sound(&all[2].mesh, what);
    }
}

fn area(m: &Mesh) -> f64 {
    let p = |i: u32| m.positions[i as usize];
    m.triangles.iter().map(|t| (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).len() / 2.0).sum()
}

#[test]
fn the_area_is_that_of_the_ridges() {
    for (what, solids) in [
        ("rod", ROD.to_string()),
        ("taper, run-outs", format!("{ROD} taper(1/16) runout(2 * P, P)")),
        ("starts", "sweep Rod poly(Root, 0, D/2, P/2, Root, P) helix(P) z(0, L) core(Root) starts(2) left".into()),
        ("coil", "sweep Coil circle(20mm, 0, 2mm) helix(8mm) z(0, 40mm) runout(10mm, 0)".into()),
    ] {
        let b = made(&solids);
        close(area(&b.mesh), b.surface, 0.015, what);
    }
    // the screw has a good deal more of it than the plain rod
    assert!(made(ROD).surface > 1.3 * 2.0 * PI * 0.0045 * 0.06);
}

#[test]
fn a_rod_too_long_to_draw_is_plain_and_measures_as_its_thread() {
    let long = |l: &str| ROD.replace("z(0, L)", &format!("z(0, {l})"));
    let (one, two, b) = (made(ROD), made(&long("120mm")), made(&long("90m")));
    close(b.volume, rod_volume(90.0), 1e-9, "volume");
    close(b.surface, (two.surface - one.surface) * 1500.0, 1e-4, "area");
    assert!(b.mesh.triangles.len() < 1000 && b.mesh.is_watertight(), "{}", b.mesh.triangles.len());
    assert!((b.bbox[1].x - 0.005).abs() < 1e-9 && (b.bbox[1].z - 90.0).abs() < 1e-9, "{:?}", b.bbox);
    // with a head in one body too, at every level
    let bolt = format!("{PARAMS}{}\nextrude Head ngon(0, 0, 17mm, 6) z(-6mm, 1mm)\ngroup Bolt parts(Rod, Head) union\n", long("5m"));
    let all = LODS.map(|l| at(&bolt, l).unwrap_or_else(|e| panic!("{l:?}: {e}")));
    let head = 0.017f64.powi(2) * 3f64.sqrt() / 2.0 * 0.007;
    for b in &all {
        close(b.volume, rod_volume(5.0) + head, 2e-3, "bolt");
        close(b.volume, all[2].volume, 1e-9, "level");
    }
}

#[test]
fn a_long_threaded_rod_leaves_the_rest_of_its_family_at_the_fine_level() {
    let plate = "extrude Plate circle(0, 0, 80mm) z(-10mm, -5mm)";
    let view = |solids: &str| {
        let f = Family::parse(&format!("{PARAMS}{solids}\n")).unwrap();
        f.build_view(&f.resolve(&[], &[]).unwrap(), Lod::Fine).unwrap()
    };
    let of = |b: &Built, k: u32| b.mesh.face_of.iter().filter(|f| **f == k).count();
    let (b, cut) = view(&format!("{}\n{plate}", ROD.replace("z(0, L)", "z(0, 1.5m)")));
    assert!(cut && b.mesh.triangles.len() < tri_cap(Lod::Fine));
    assert!(of(&b, 0) < 1000, "a plain rod: {}", of(&b, 0));
    assert_eq!(of(&b, 1), made(plate).mesh.triangles.len(), "the plate keeps the fine level");
    close(b.parts[0].volume, rod_volume(1.5), 1e-9, "volume");
    let (b, cut) = view(&format!("{ROD}\n{plate}"));
    assert!(!cut && of(&b, 0) > 2000, "a short one keeps its ridges: {}", of(&b, 0));
}

#[test]
fn forty_tapped_holes_are_all_there() {
    let plate = "family Tapped
param P length type 1.5mm
extrude Plate rect(-20mm, -20mm, 300mm, 180mm) z(0, 24mm)
sweep Tap poly(4mm, 0, 5mm, P*3/8, 5mm, P*5/8, 4mm, P) helix(P) z(0, 24mm) core(4mm) void grid(NX, NY, 30mm, 30mm)
";
    let with = |nx: usize, ny: usize| plate.replace("NX", &nx.to_string()).replace("NY", &ny.to_string());
    let (a, c) = ridge(0.004, 0.005, 0.0015, 0.000375);
    let hole = turned(0.004, 0.024, a, c, 0.0015);
    let whole = 0.32 * 0.2 * 0.024;
    for lod in LODS {
        let b = at(&with(10, 4), lod).unwrap_or_else(|e| panic!("{lod:?}: {e}"));
        close(whole - b.volume, 40.0 * hole, 1e-6, "volume");
        // coarse leaves the voids of every family undrawn
        if lod == Lod::Coarse {
            continue;
        }
        let m = meshbody::MeshBody::new(b.mesh.positions.clone(), b.mesh.triangles.clone()).unwrap().welded_within(1e-8);
        assert!(m.closed(), "{lod:?}");
        let euler = m.pos.len() as i64 - m.tris.len() as i64 / 2;
        assert_eq!(euler, 2 - 2 * 40, "{lod:?}: forty holes go through");
    }
    // a few keep their ridges
    let few = at(&with(2, 2), Lod::Fine).unwrap();
    assert!(few.mesh.triangles.len() > 8000, "{}", few.mesh.triangles.len());
}

#[test]
fn an_outline_that_leans_back_runs_out() {
    let back = "sweep Rod poly(Root, 0.8mm, D/2, 0.5mm, D/2, 1.5mm, Root, 1.2mm) helix(P) z(0, L) core(Root)";
    let whole = made(back);
    for more in ["runout(P, 2 * P)", "runout(2 * P) starts(2) left", "runout(P) taper(1/16)", "runout(P) clear(0.05mm)"] {
        let b = made(&format!("{back} {more}"));
        assert!(b.mesh.triangles.len() * 5 > whole.mesh.triangles.len() * 4, "{more}: the ridges are drawn");
        close(b.mesh.volume(), b.volume, 0.01, more);
        close(area(&b.mesh), b.surface, 0.015, more);
        sound(&b.mesh, more);
    }
    let m = refused(&format!("{back} runout(0.3mm)"));
    assert!(m.contains("leans back by 0.3 mm") && m.contains("a run-out of 0.6 mm works"), "{m}");
    made(&format!("{back} runout(0.6mm)"));
    // the outline is its own again past the run-out
    let b = made(&format!("{back} runout(P)"));
    let far = |p: &&V3| (p.x.hypot(p.y) - 0.005).abs() < 1e-9 && p.y.abs() < 1e-12 && p.x > 0.0 && p.z > 0.01 && p.z < 0.012;
    let mut z: Vec<f64> = b.mesh.positions.iter().filter(far).map(|p| p.z).collect();
    z.sort_by(f64::total_cmp);
    assert!(z.windows(2).any(|w| (w[1] - w[0] - 0.001).abs() < 1e-9), "{z:?}");
}

#[test]
fn tall_ridges_show_at_medium_too() {
    let worm = "sweep Worm poly(12mm, 2mm, 20mm, 5mm, 20mm, 7mm, 12mm, 10mm) helix(12mm) z(0, 90mm) core(12mm) runout(6mm)";
    let auger = "sweep Flight poly(20mm, 0, 100mm, 0, 100mm, 5mm, 20mm, 5mm) helix(60mm) z(0, 600mm) core(20mm)";
    for (what, solids) in [("worm", worm), ("flight", auger)] {
        let all = LODS.map(|l| at(&format!("{PARAMS}{solids}\n"), l).unwrap());
        let n = all.each_ref().map(|b| b.mesh.triangles.len());
        assert!(n[1] > 5 * n[0] && n[1] < n[2] && n[1] <= tri_cap(Lod::Medium) / 3, "{what}: {n:?}");
        close(all[1].mesh.volume(), all[1].volume, 0.03, what);
        close(all[1].volume, all[2].volume, 1e-12, what);
        sound(&all[1].mesh, what);
    }
}

#[test]
fn a_picture_of_a_thread_shows_it() {
    let f = Family::parse(&format!("{PARAMS}{ROD}\n")).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    let paint = |l| super::thumb::render(&f.build_shown(&r, l).unwrap().mesh, 64, [176, 160, 140]);
    let img = super::thumb::thumbnail(&f, 64).unwrap();
    assert!(img == paint(Lod::Fine) && img != paint(Lod::Medium));
}

#[test]
fn the_pictured_families_show_their_threads() {
    let shown = |text: &str, lod| {
        let f = Family::parse(text).unwrap();
        f.build_view(&f.resolve(&f.types[0].values, &[]).unwrap(), lod).unwrap_or_else(|e| panic!("{lod:?}: {e}")).0
    };
    let count = |b: &Built, part: &str| b.mesh.face_of.iter().filter(|f| b.parts[**f as usize].name == part).count();
    let of = |b: &Built, part: &str| {
        let triangles: Vec<[u32; 3]> = b.mesh.triangles.iter().zip(&b.mesh.face_of).filter(|(_, f)| b.parts[**f as usize].name == part).map(|(t, _)| *t).collect();
        let mut used: Vec<u32> = triangles.iter().flatten().copied().collect();
        used.sort_unstable();
        used.dedup();
        let at = |i: u32| used.binary_search(&i).unwrap() as u32;
        Mesh {
            positions: used.iter().map(|i| b.mesh.positions[*i as usize]).collect(),
            face_of: vec![0; triangles.len()],
            triangles: triangles.iter().map(|t| t.map(at)).collect(),
        }
    };
    let mates = shown(include_str!("../../../../tests/shots/threads/fam/mates.ddcf"), Lod::Fine);
    for part in ["Bolt", "Nut", "Loose"] {
        assert!(count(&mates, part) > 500, "{part}: {}", count(&mates, part));
        sound(&of(&mates, part), part);
    }
    let both = crate::csg2::mesh_boolean(&of(&mates, "Bolt"), &of(&mates, "Nut"), BoolOp::Intersect, crate::Tol::default()).unwrap();
    assert!(both.mesh.volume().abs() < 1e-15, "the nut runs free on the bolt");
    let forms = shown(include_str!("../../../../tests/shots/threads/fam/forms.ddcf"), Lod::Fine);
    for part in ["Worm", "PipeEnd", "Spring"] {
        assert!(count(&forms, part) > 1000, "{part}: {}", count(&forms, part));
        sound(&of(&forms, part), part);
    }
    let plate = include_str!("../../../../tests/shots/threads/fam/tapped.ddcf");
    for lod in [Lod::Medium, Lod::Fine] {
        assert!(count(&shown(plate, lod), "Plate") > 40 * 24, "{lod:?}");
    }
}

#[test]
fn a_threaded_family_is_valid() {
    let t = format!("{PARAMS}category generic\n{ROD} runout(P, P)\nextrude Head ngon(0, 0, 17mm, 6) z(-6mm, 1mm)\ngroup Bolt parts(Rod, Head) union\n");
    let r = validate(&t, &Limits::default());
    assert!(r.ok, "{:?}", r.findings);
}

#[test]
fn a_small_thread_joins_and_cuts_without_folding() {
    // steps of the helix far under a tenth of a millimetre
    let t = "family Small
sweep Rod poly(1.2mm, 0, 1.5mm, 0.22mm, 1.5mm, 0.28mm, 1.2mm, 0.5mm) helix(0.5mm) z(0, 16mm) core(1.2mm) runout(0.5mm)
extrude Head circle(0, 0, 3mm) z(-2mm, 0.6mm)
extrude Slot rect(-0.4mm, -2mm, 0.4mm, 2mm) z(-2mm, -1mm) void
group Screw parts(Rod, Head) union
";
    let b = at(t, Lod::Fine).unwrap();
    sound(&b.mesh, "small screw");
    assert!(b.mesh.triangles.len() < tri_cap(Lod::Fine), "{}", b.mesh.triangles.len());
}

#[test]
fn repeated_threads_are_equal_bodies_and_build_fast() {
    let start = web_time::Instant::now();
    let one = made(ROD);
    let b = made(&format!("{ROD} grid(3, 3, 30mm, 30mm)"));
    let s = start.elapsed().as_secs_f64();
    assert_eq!(b.parts.len(), 9);
    assert_eq!(b.mesh.triangles.len(), 9 * one.mesh.triangles.len());
    close(b.volume, 9.0 * one.volume, 1e-12, "volume");
    let budget = if cfg!(debug_assertions) { 10.0 } else { 1.0 };
    assert!(s < budget, "{s} s");
}

#[test]
fn a_picture_below_the_fine_level_needs_no_fine_boolean() {
    let text = format!("{PARAMS}{ROD}\nextrude Head ngon(0, 0, 17mm, 6) z(-6mm, 1mm)\ngroup Bolt parts(Rod, Head) union\n");
    let f = Family::parse(&text).unwrap();
    let r = f.resolve(&[], &[]).unwrap();
    for lod in LODS {
        let (shown, screen) = (f.build_shown(&r, lod).unwrap(), f.build_screen(&r, lod).unwrap());
        // the same picture either way
        assert_eq!(screen.mesh.triangles.len(), shown.mesh.triangles.len(), "{lod:?}");
        if lod == Lod::Fine {
            close(screen.volume, shown.volume, 1e-12, "volume");
        } else {
            // measured as drawn: the plain rod, not the ridges
            close(screen.volume, screen.mesh.volume(), 1e-6, "volume");
            assert!((screen.volume / shown.volume - 1.0).abs() > 1e-7, "{lod:?}: {}", screen.volume);
        }
    }
}

/// Middles of the crests met along the axis in the half plane y = 0, between `lo` and `hi`.
fn crests(m: &Mesh, lo: f64, hi: f64) -> Vec<f64> {
    let half = || m.positions.iter().filter(|p| p.y.abs() < 1e-7 && p.x > 0.0 && p.x < 0.008 && p.z > lo && p.z < hi);
    let far = half().map(|p| p.x).fold(0.0, f64::max);
    let mut z: Vec<f64> = half().filter(|p| far - p.x < 1e-5).map(|p| p.z).collect();
    z.sort_by(f64::total_cmp);
    // a crest is a flat strip a quarter of a mm wide: its points come together
    z.chunk_by(|a, b| b - a < 0.0005).map(|c| (c[0] + c[c.len() - 1]) / 2.0).collect()
}

#[test]
fn neighbouring_crests_stand_one_pitch_apart() {
    let bolt = made(ROD).mesh;
    let nut = made(&format!("{NUT}\n{}", tap(""))).mesh;
    for (what, m, lo, hi) in [("bolt", &bolt, 0.004, 0.056), ("nut", &nut, 0.0105, 0.0175)] {
        let at = crests(m, lo, hi);
        assert!(at.len() >= 2, "{what}: {at:?}");
        for w in at.windows(2) {
            assert!((w[1] - w[0] - 0.002).abs() < 1e-6, "{what}: {at:?}");
        }
    }
}
